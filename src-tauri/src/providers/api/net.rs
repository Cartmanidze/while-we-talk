//! The way to the services: who goes through the proxy, whose certificates are trusted and how long to wait.

use super::*;
use crate::system_network;
use futures_util::StreamExt;
use reqwest::header::HeaderValue;
use std::future::Future;

/// The servers of GigaChat have certificates that no system knows but a Russian one. For all others this root is worth nothing.
const RUSSIAN_ROOT: &[u8] = include_bytes!("../../../certs/russian_trusted_root_ca.crt");
const GIGACHAT_HOSTS: [&str; 2] = ["api.giga.chat", "ngw.devices.sberbank.ru"];
/// Where GigaChat gives its pass.
const GIGACHAT_DOOR: &str = "https://ngw.devices.sberbank.ru:9443/api/v2/oauth";
/// OpenRouter has five hundred models and a megabyte about them.
pub(super) const LONGEST_LIST: usize = 16_000_000;
const LONGEST_REFUSAL: usize = 128_000;

/// How long to wait. In the pairs the first is for a service in the network, the second for a computer at home: a model there
/// may have to be loaded first.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    /// Without a word from the service.
    pub silence: [Duration; 2],
    /// For the whole answer.
    pub whole: [Duration; 2],
    /// For a free question.
    pub check: Duration,
    /// For the count of tokens after the last word.
    pub count: Duration,
}
const USUAL: Times = Times {
    silence: [Duration::from_secs(90), Duration::from_secs(300)],
    whole: [Duration::from_secs(300), Duration::from_secs(900)],
    check: Duration::from_secs(30),
    count: Duration::from_secs(2),
};

/// Nobody is followed to another address: the key would go there too.
#[derive(Clone)]
pub struct Net {
    /// Through the proxy, if there is one.
    far: reqwest::Client,
    /// Straight to this computer and to the network at home.
    near: reqwest::Client,
    gigachat: reqwest::Client,
    pub(super) times: Times,
    pub(super) door: String,
}
impl Net {
    pub fn new() -> Result<Self, String> {
        Self::build(USUAL, GIGACHAT_DOOR).map_err(|_| "Не удалось подготовить защищённое соединение".into())
    }
    #[cfg(test)]
    pub fn of(times: Times, door: &str) -> Self {
        Self::build(times, door).unwrap()
    }
    fn build(times: Times, door: &str) -> reqwest::Result<Self> {
        let usual = || {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(15))
                .user_agent(concat!("WhileWeTalk/", env!("CARGO_PKG_VERSION")))
        };
        let root = reqwest::Certificate::from_pem(RUSSIAN_ROOT)?;
        Ok(Self {
            far: system_network::proxied(usual()).build()?,
            near: usual().no_proxy().build()?,
            gigachat: system_network::proxied(usual()).add_root_certificate(root).build()?,
            times,
            door: door.into(),
        })
    }
    pub(super) fn client(&self, url: &Url) -> &reqwest::Client {
        match url.host_str() {
            Some(host) if GIGACHAT_HOSTS.contains(&host) => &self.gigachat,
            _ if address::near(url) => &self.near,
            _ => &self.far,
        }
    }
    /// The code and the body of the answer to a question that costs nothing.
    pub(super) async fn read(&self, near: bool, sent: impl Future<Output = Result<reqwest::Response, Failure>>) -> Result<(u16, Vec<u8>), Failure> {
        let read = async {
            let response = sent.await?;
            let status = response.status().as_u16();
            Ok((status, body(response, LONGEST_LIST, near).await?))
        };
        tokio::time::timeout(self.times.check, read).await.unwrap_or_else(|_| Err(silent(near)))
    }
    /// What the service says about its refusal. It has less to say than a list.
    pub(super) async fn refusal(&self, response: reqwest::Response, near: bool) -> Vec<u8> {
        tokio::time::timeout(self.times.check, body(response, LONGEST_REFUSAL, near)).await.ok().and_then(Result::ok).unwrap_or_default()
    }
}

async fn body(response: reqwest::Response, limit: usize, near: bool) -> Result<Vec<u8>, Failure> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk.map_err(|error| lost(&error, near))?);
        if bytes.len() > limit {
            return Err(Failure::unavailable("Ответ сервиса слишком большой"));
        }
    }
    Ok(bytes)
}

/// A value that the library does not show in its own words.
pub(super) fn secret(value: &str) -> Result<HeaderValue, Failure> {
    let mut value = HeaderValue::from_str(value).map_err(|_| Failure::signed_out(refusal::KEY_REFUSED))?;
    value.set_sensitive(true);
    Ok(value)
}

/// No words of the library: they have the address in them, and it may be that of the person.
pub(super) fn lost(error: &reqwest::Error, near: bool) -> Failure {
    if system_network::bad_certificate(error) {
        let text = "Сервер не доказал, что он тот самый: его сертификат не подошёл. Проверь дату на компьютере и адрес";
        return Failure::unavailable(text).with_code("certificate");
    }
    let text = if near { "Сервер модели не отвечает. Проверь, запущена ли её программа" } else { "Нет связи с сервисом" };
    Failure::unavailable(text).with_code(if error.is_timeout() { "timeout" } else { "no_connection" })
}
pub(super) fn silent(near: bool) -> Failure {
    let text = if near { "Модель долго молчит. Возможно, ей не хватает памяти компьютера" } else { "Сервис долго молчит" };
    Failure::unavailable(text).with_code("silence")
}
pub(super) fn too_slow(whole: Duration) -> Failure {
    Failure::unavailable(format!("Модель не закончила ответ за {} минут", whole.as_secs() / 60)).with_code("too_slow")
}

#[cfg(test)]
mod tests {
    use super::fake_api::{FakeApi, Reply};
    use super::*;

    #[tokio::test]
    async fn each_address_has_its_own_way() {
        let net = Net::new().unwrap();
        let way = |address: &str| {
            let client = net.client(&Url::parse(address).unwrap());
            [&net.far, &net.near, &net.gigachat].iter().position(|known| std::ptr::eq(*known, client)).unwrap()
        };
        assert_eq!(["https://api.deepseek.com", "http://127.0.0.1:11434", "https://192.168.1.5/v1", "http://nas.local:8080"].map(way), [0, 1, 1, 1]);
        // The Russian root is worth something for two servers and for nobody who is called like them.
        assert_eq!(["https://api.giga.chat/v1", "https://ngw.devices.sberbank.ru:9443/api/v2/oauth"].map(way), [2, 2]);
        assert_eq!(["https://api.giga.chat.example.com", "https://giga.chat", "https://sberbank.ru"].map(way), [0, 0, 0]);
    }
    #[tokio::test]
    async fn what_a_service_says_has_a_limit_and_a_key_is_never_shown() {
        let fake = FakeApi::start(|_| Reply::new(200, "text/plain", "x".repeat(100))).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (limit, whole) in [(100, true), (99, false)] {
            let response = client.get(&fake.address).send().await.unwrap();
            assert_eq!(body(response, limit, true).await.is_ok(), whole);
        }
        assert!(!format!("{:?}", secret("key-1").unwrap()).contains("key-1"));
        assert!(secret("key\n1").is_err());
        let error = client.get("http://127.0.0.1:9").send().await.unwrap_err();
        assert!(lost(&error, true).text.starts_with("Сервер модели") && lost(&error, false).text == "Нет связи с сервисом");
    }
}
