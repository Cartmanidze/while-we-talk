//! A server that stands in for any service by API in the tests: it remembers what it was asked and answers as the test says.

use super::*;
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone, Debug)]
pub struct Asked {
    pub method: String,
    /// The path and what stands after `?`.
    pub target: String,
    /// By their names in small letters.
    pub headers: HashMap<String, String>,
    /// `Null` when it was no JSON.
    pub body: Value,
    pub form: HashMap<String, String>,
}
impl Asked {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }
}

#[derive(Clone)]
pub struct Reply {
    status: u16,
    head: String,
    /// Each goes after its own pause in milliseconds.
    pieces: Vec<(u64, String)>,
    /// After them the connection stays open without a word.
    silent: bool,
}
impl Reply {
    pub fn new(status: u16, kind: &str, body: impl Into<String>) -> Self {
        Self { status, head: format!("Content-Type: {kind}\r\n"), pieces: vec![(0, body.into())], silent: false }
    }
    pub fn json(status: u16, body: Value) -> Self {
        Self::new(status, "application/json", body.to_string())
    }
    pub fn stream(body: impl Into<String>) -> Self {
        Self::new(200, "text/event-stream", body)
    }
    pub fn moved(to: &str) -> Self {
        Self { status: 307, head: format!("Location: {to}\r\n"), pieces: vec![], silent: false }
    }
    /// The body comes in these pieces, with a pause of `pause` milliseconds before each.
    pub fn slowly(pause: u64, pieces: impl IntoIterator<Item = String>) -> Self {
        Self { pieces: pieces.into_iter().map(|piece| (pause, piece)).collect(), ..Self::stream("") }
    }
    pub fn then_silent(self) -> Self {
        Self { silent: true, ..self }
    }
}

type Answers = Arc<dyn Fn(&Asked) -> Reply + Send + Sync>;
#[derive(Default)]
struct Desk {
    asked: std::sync::Mutex<Vec<Asked>>,
    hung_up: std::sync::atomic::AtomicUsize,
}
pub struct FakeApi {
    pub address: String,
    desk: Arc<Desk>,
}
impl FakeApi {
    pub async fn start(answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (answers, desk): (Answers, _) = (Arc::new(answer), Arc::new(Desk::default()));
        let shared = desk.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, answers.clone(), shared.clone()));
            }
        });
        Self { address, desk }
    }
    pub fn asked(&self) -> Vec<Asked> {
        self.desk.asked.lock().unwrap().clone()
    }
    /// The requests that cost money in a real service.
    pub fn questions(&self) -> Vec<Asked> {
        self.asked().into_iter().filter(|asked| asked.method == "POST").collect()
    }
    /// How many requests were dropped while the server was silent.
    pub fn hung_up(&self) -> usize {
        self.desk.hung_up.load(Ordering::SeqCst)
    }
}

async fn serve(mut stream: TcpStream, answers: Answers, desk: Arc<Desk>) -> std::io::Result<()> {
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
    let headers: HashMap<_, _> = head.lines().filter_map(|line| line.split_once(": ")).map(|(name, value)| (name.to_lowercase(), value.to_owned())).collect();
    let length: usize = headers.get("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
    while bytes.len() < body_at + length {
        match stream.read(&mut chunk).await? {
            0 => return Ok(()),
            count => bytes.extend_from_slice(&chunk[..count]),
        }
    }
    let body = &bytes[body_at..];
    let is_form = headers.get("content-type").is_some_and(|kind| kind.starts_with("application/x-www-form-urlencoded"));
    let mut words = head.split_whitespace().map(str::to_owned);
    let asked = Asked {
        method: words.next().unwrap_or_default(),
        target: words.next().unwrap_or_default(),
        headers,
        body: serde_json::from_slice(body).unwrap_or(Value::Null),
        form: if is_form { url::form_urlencoded::parse(body).into_owned().collect() } else { HashMap::new() },
    };
    let reply = answers(&asked);
    desk.asked.lock().unwrap().push(asked);
    stream.write_all(format!("HTTP/1.1 {} Test\r\n{}Connection: close\r\n\r\n", reply.status, reply.head).as_bytes()).await?;
    for (pause, piece) in reply.pieces {
        tokio::time::sleep(Duration::from_millis(pause)).await;
        stream.write_all(piece.as_bytes()).await?;
    }
    if reply.silent && matches!(stream.read(&mut chunk).await, Ok(0) | Err(_)) {
        desk.hung_up.fetch_add(1, Ordering::SeqCst);
    }
    stream.shutdown().await
}
