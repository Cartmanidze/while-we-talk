//! A server that stands in for OpenAI in the tests: it remembers what it was asked and gives the answers put in line.

use super::chatgpt_login::{Endpoints, LoginStore, Record, SCOPE};
use super::*;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const TOKEN: &str = "/api/accounts/oauth/token";
/// The time of the tests, in seconds since 1970.
pub const NOW: i64 = 1_790_000_000;

#[derive(Clone)]
pub struct Asked {
    pub form: HashMap<String, String>,
    pub bearer: Option<String>,
}

enum Reply {
    Answer { status: u16, body: String, delay: Duration },
    /// The connection breaks off without an answer.
    Drop,
}

#[derive(Default)]
struct Desk {
    asked: Vec<(String, Asked)>,
    replies: HashMap<String, VecDeque<Reply>>,
}

pub struct FakeOpenAi {
    pub endpoints: Endpoints,
    desk: Arc<std::sync::Mutex<Desk>>,
    folders: std::sync::Mutex<Vec<PathBuf>>,
}

impl FakeOpenAi {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let desk = Arc::new(std::sync::Mutex::new(Desk::default()));
        let shared = desk.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        Self {
            endpoints: Endpoints { resource: format!("{address}/v1"), issuer: address },
            desk,
            folders: Default::default(),
        }
    }
    /// The next answer to a request for `path`. With none left the answer is 500.
    pub fn answer(&self, path: &str, status: u16, body: String, delay: Duration) {
        self.put(path, Reply::Answer { status, body, delay });
    }
    /// The next request for `path` gets no answer: its connection breaks off.
    pub fn drop_next(&self, path: &str) {
        self.put(path, Reply::Drop);
    }
    fn put(&self, path: &str, reply: Reply) {
        self.desk.lock().unwrap().replies.entry(path.into()).or_default().push_back(reply);
    }
    pub fn asked(&self, path: &str) -> Vec<Asked> {
        self.desk.lock().unwrap().asked.iter().filter(|(at, _)| at == path).map(|(_, asked)| asked.clone()).collect()
    }
    /// A folder for the files of one test. It goes away together with the server.
    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("wwt-openai-{name}-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&folder).unwrap();
        self.folders.lock().unwrap().push(folder.clone());
        folder
    }
}

impl Drop for FakeOpenAi {
    fn drop(&mut self) {
        for folder in self.folders.lock().unwrap().drain(..) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

async fn serve(mut stream: TcpStream, desk: Arc<std::sync::Mutex<Desk>>) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let body_at = loop {
        if let Some(at) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut chunk).await? {
            0 => return Ok(()),
            count => bytes.extend_from_slice(&chunk[..count]),
        }
    };
    let head = String::from_utf8_lossy(&bytes[..body_at]).into_owned();
    let header = |name: &str| {
        head.lines().filter_map(|line| line.split_once(':')).find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim())
    };
    let length = header("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
    while bytes.len() < body_at + length {
        match stream.read(&mut chunk).await? {
            0 => return Ok(()),
            count => bytes.extend_from_slice(&chunk[..count]),
        }
    }
    let target = head.split_whitespace().nth(1).unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default().to_owned();
    let is_form = header("content-type").is_some_and(|kind| kind.starts_with("application/x-www-form-urlencoded"));
    let asked = Asked {
        form: if is_form { url::form_urlencoded::parse(&bytes[body_at..]).into_owned().collect() } else { HashMap::new() },
        bearer: header("authorization").and_then(|value| value.strip_prefix("Bearer ")).map(str::to_owned),
    };
    let reply = {
        let mut desk = desk.lock().unwrap();
        desk.asked.push((path.clone(), asked));
        desk.replies.get_mut(&path).and_then(VecDeque::pop_front)
    };
    let (status, body, delay) = match reply {
        Some(Reply::Answer { status, body, delay }) => (status, body, delay),
        Some(Reply::Drop) => return Ok(()),
        None => (500, "{}".to_owned(), Duration::ZERO),
    };
    tokio::time::sleep(delay).await;
    let answer = format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    stream.write_all(answer.as_bytes()).await?;
    stream.shutdown().await
}

/// A login given for an hour, with `left` seconds of it to go: its folder, its OpenAI and the login itself.
pub async fn store(name: &str, left: i64) -> (PathBuf, FakeOpenAi, LoginStore) {
    store_at(name, left, NOW, None).await
}
/// The same login under a clock that shows `clock`, with the time before which OpenAI does not renew it.
pub async fn store_at(name: &str, left: i64, clock: i64, earliest_refresh_at: Option<i64>) -> (PathBuf, FakeOpenAi, LoginStore) {
    let openai = FakeOpenAi::start().await;
    let folder = openai.folder(name);
    let login = LoginStore::new(folder.clone(), reqwest::Client::new(), openai.endpoints.clone(), Arc::new(move || clock), Events::default());
    login.replace(Record { earliest_refresh_at, ..record(left) });
    (folder, openai, login)
}
pub fn record(left: i64) -> Record {
    Record {
        client_id: "oaiapp_test".into(),
        host_id: "urn:uuid:00000000-0000-4000-8000-000000000000".into(),
        subject: "subject-1".into(),
        email: Some("person@example.invalid".into()),
        id_token: Some("id-1".into()),
        access_token: Some("access-1".into()),
        refresh_token: Some("refresh-1".into()),
        scope: SCOPE.into(),
        issued_at: NOW + left - 3600,
        expires_at: NOW + left,
        earliest_refresh_at: None,
        budget_confirmed: true,
    }
}
/// The login as it lies in the file.
pub fn saved(folder: &Path) -> Record {
    serde_json::from_slice(&secret_file::read(&folder.join("login.dat")).unwrap().unwrap()).unwrap()
}
/// The body of a renewal that went well. `None`: without a new key.
pub fn renewed(access: &str, refresh: Option<&str>) -> String {
    let mut body = json!({"access_token": access, "token_type": "Bearer", "expires_in": 3600, "scope": SCOPE});
    if let Some(refresh) = refresh {
        body["refresh_token"] = json!(refresh);
    }
    body.to_string()
}
