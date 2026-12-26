//! What a person pastes: the address of a server, the key to it and the part of the address that is theirs.

use super::Format;
use url::{Host, Url};

/// An address of one's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    /// Without a slash at the end.
    pub base: String,
    /// The format its tail tells.
    pub hint: Option<Format>,
}

/// How the addresses of requests end, in the instructions of the services. The longer comes first.
const TAILS: [(&str, Option<Format>); 12] = [
    ("/chat/completions", Some(Format::OpenaiChat)),
    ("/completions", Some(Format::OpenaiChat)),
    ("/responses", Some(Format::OpenaiResponses)),
    ("/v1/messages", Some(Format::Anthropic)),
    ("/messages", Some(Format::Anthropic)),
    ("/interactions", Some(Format::GoogleInteractions)),
    ("/v2/chat", Some(Format::Cohere)),
    ("/api/chat", Some(Format::Ollama)),
    ("/api/generate", Some(Format::Ollama)),
    ("/api/tags", Some(Format::Ollama)),
    ("/api/show", Some(Format::Ollama)),
    ("/models", None),
];

pub fn own(pasted: &str) -> Result<Own, String> {
    let mut url = read(pasted)?;
    let path = url.path().trim_end_matches('/').to_owned();
    let (path, hint) = match path.split_once("/models/") {
        Some((path, call)) if call.contains(':') => (path, Some(Format::GoogleGenerate)),
        _ => TAILS.iter().find_map(|(tail, hint)| Some((path.strip_suffix(tail)?, *hint))).unwrap_or((&path, None)),
    };
    url.set_path(path);
    Ok(Own { base: base(&url), hint })
}
/// An address that has been found already: its end belongs to it, whatever it looks like.
pub fn whole(address: &str) -> Result<String, String> {
    read(address).map(|url| base(&url))
}
fn base(url: &Url) -> String {
    url.as_str().trim_end_matches('/').to_owned()
}

/// The address as it is written, if a key may go there.
fn read(pasted: &str) -> Result<Url, String> {
    let text = visible(pasted);
    let text = text.trim();
    if text.is_empty() {
        return Err("Впиши адрес сервера".into());
    }
    let wrong = || "Адрес написан с ошибкой. Он выглядит так: https://api.example.com/v1".to_owned();
    let mut url = if text.contains("://") {
        Url::parse(text).map_err(|_| wrong())?
    } else {
        let url = Url::parse(&format!("http://{text}")).map_err(|_| wrong())?;
        if near(&url) || is_everywhere(&url) { url } else { Url::parse(&format!("https://{text}")).map_err(|_| wrong())? }
    };
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(wrong());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Убери из адреса имя и пароль. Ключ вписывается в своё поле".into());
    }
    // This is how a server names every address of its own computer. One cannot call it so.
    if is_everywhere(&url) {
        url.set_host(Some("127.0.0.1")).map_err(|_| wrong())?;
    }
    if url.scheme() == "http" && !near(&url) {
        return Err("Без шифрования ключ и разговор может прочитать кто угодно по дороге. Нужен адрес, который начинается с https://".into());
    }
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn is_everywhere(url: &Url) -> bool {
    matches!(url.host(), Some(Host::Ipv4(ip)) if ip.is_unspecified())
}

/// This computer or the network at home: what is sent there does not go through the internet.
pub fn near(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.') || [".localhost", ".local", ".lan", ".home.arpa", ".internal"].iter().any(|end| name.ends_with(end))
        }
        Some(Host::Ipv4(ip)) => near_ip(ip),
        Some(Host::Ipv6(ip)) => match ip.to_ipv4_mapped() {
            Some(ip) => near_ip(ip),
            None => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00 || ip.segments()[0] & 0xffc0 == 0xfe80,
        },
        None => false,
    }
}
fn near_ip(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

/// The text without the signs that nobody sees and without breaks of the line: a long key breaks in a letter or in a PDF.
fn visible(pasted: &str) -> String {
    pasted.chars().filter(|c| !matches!(c, '\r' | '\n' | '\u{feff}' | '\u{200b}'..='\u{200d}' | '\u{2060}')).collect()
}

/// The key itself out of what was pasted: with quotes, with a header of a request or with the name of a variable.
pub fn key(pasted: &str) -> Result<String, String> {
    const HEADERS: [&str; 4] = ["authorization", "x-api-key", "x-goog-api-key", "api-key"];
    const SCHEMES: [&str; 3] = ["bearer", "basic", "api-key"];
    fn bare(text: &str) -> &str {
        const AROUND: &str = "\"'`,;\u{201c}\u{201d}\u{201e}\u{2018}\u{2019}\u{ab}\u{bb}";
        let around = |c: char| c.is_whitespace() || AROUND.contains(c);
        text.trim_start_matches(around).trim_end_matches(|c| around(c) || c == '.')
    }
    let text = visible(pasted);
    let mut key = bare(&text);
    if let Some((name, value)) = key.split_once('=') {
        let name = name.trim_start_matches("export ").trim_start_matches("set ").trim_start_matches("$env:").trim();
        // A key may have the sign too, but not after a name in capital letters.
        if name.contains('_') && name.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
            key = bare(value);
        }
    }
    if let Some((name, value)) = key.split_once(':') {
        if HEADERS.contains(&name.trim().to_ascii_lowercase().as_str()) {
            key = bare(value);
        }
    }
    let scheme = key.split_whitespace().next().unwrap_or_default();
    if SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
        key = bare(&key[scheme.len()..]);
    }
    if key.is_empty() {
        return Err("Вставь ключ".into());
    }
    if key.len() > 8192 || !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("Это не похоже на ключ: в нём пробел или чужие знаки. Скопируй его ещё раз, целиком".into());
    }
    Ok(key.to_owned())
}

/// The part of the address that the person has of their own: the name of a resource, a region, the number of an account.
/// The whole address of the resource will do as well.
pub fn part(pasted: &str) -> Option<String> {
    let text = visible(pasted);
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let part = text.split(['/', '.']).next()?.trim();
    ((1..=64).contains(&part.len()) && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')).then(|| part.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_from_somebody_elses_instructions_is_cut_to_its_base() {
        use Format::*;
        for (pasted, base, hint) in [
            ("https://api.x.com/v1/chat/completions", "https://api.x.com/v1", Some(OpenaiChat)),
            (" https://api.x.com/v1/ \n", "https://api.x.com/v1", None),
            ("https://api.x.com/v1/responses", "https://api.x.com/v1", Some(OpenaiResponses)),
            ("https://p.ru/anthropic/v1/messages", "https://p.ru/anthropic", Some(Anthropic)),
            ("http://localhost:11434/api/chat", "http://localhost:11434", Some(Ollama)),
            ("http://localhost:11434/api/generate", "http://localhost:11434", Some(Ollama)),
            ("http://localhost:11434/api/tags", "http://localhost:11434", Some(Ollama)),
            // Ollama ends so, and others too: only the answers tell.
            ("http://localhost:3000/api/", "http://localhost:3000/api", None),
            ("https://p.ru/api/chat/completions", "https://p.ru/api", Some(OpenaiChat)),
            ("https://api.cohere.com/v2/chat", "https://api.cohere.com", Some(Cohere)),
            ("https://g.com/v1beta/interactions?alt=sse", "https://g.com/v1beta", Some(GoogleInteractions)),
            ("https://g.com/v1beta/models/gemini:streamGenerateContent?alt=sse", "https://g.com/v1beta", Some(GoogleGenerate)),
            ("https://g.com/v1beta/models/gemini:generateContent", "https://g.com/v1beta", Some(GoogleGenerate)),
            ("https://api.x.com/v1/models", "https://api.x.com/v1", None),
            ("https://api.x.com/v1/completions", "https://api.x.com/v1", Some(OpenaiChat)),
            ("api.x.com/v1", "https://api.x.com/v1", None),
            ("API.X.com", "https://api.x.com", None),
            ("https://api.x.com:8443/v1", "https://api.x.com:8443/v1", None),
            ("192.168.1.5:1234/v1", "http://192.168.1.5:1234/v1", None),
            ("localhost:8080", "http://localhost:8080", None),
            ("nas:8080/v1", "http://nas:8080/v1", None),
            ("box.local", "http://box.local", None),
            ("[::1]:8080", "http://[::1]:8080", None),
            ("http://0.0.0.0:8000/v1", "http://127.0.0.1:8000/v1", None),
            ("0.0.0.0:11434", "http://127.0.0.1:11434", None),
        ] {
            assert_eq!(own(pasted), Ok(Own { base: base.into(), hint }), "{pasted}");
        }
    }
    #[test]
    fn an_address_that_was_found_is_not_cut_again() {
        for address in ["https://p.ru/models", "https://p.ru/api", "http://localhost:3000/api", "https://api.x.com", "https://api.x.com:8443/v1", "http://127.0.0.1:11434"] {
            assert_eq!(whole(address).as_deref(), Ok(address));
        }
        for wrong in ["", "http://api.x.com/v1", "https://me:secret@api.x.com/v1", "ftp://api.x.com"] {
            assert_eq!(whole(wrong).unwrap_err(), own(wrong).unwrap_err(), "{wrong}");
        }
    }
    #[test]
    fn a_far_address_without_encryption_is_refused() {
        for near_one in [
            "127.0.0.1", "127.5.5.5", "[::1]", "10.1.2.3", "172.16.0.1", "172.31.255.1", "192.168.0.9", "169.254.1.1", "[fd12::1]", "[fe80::1]", "[::ffff:10.0.0.1]",
            "localhost", "app.localhost", "nas", "box.local", "box.lan", "box.home.arpa", "box.internal", "BOX.LOCAL", "box.local.",
        ] {
            let address = format!("http://{near_one}:80/v1");
            assert!(near(&Url::parse(&address).unwrap()), "{near_one}");
            assert!(own(&address).is_ok(), "{near_one}");
        }
        for far in ["api.x.com", "8.8.8.8", "172.32.0.1", "172.15.0.1", "192.169.0.1", "100.64.0.1", "[2001:db8::1]", "local.example.com", "[::ffff:8.8.8.8]"] {
            let address = format!("http://{far}:80/v1");
            assert!(!near(&Url::parse(&address).unwrap()), "{far}");
            assert!(own(&address).unwrap_err().contains("https://"), "{far}");
            assert!(own(&address.replace("http://", "https://")).is_ok(), "{far}");
        }
        for wrong in ["", "   ", "ftp://api.x.com", "file:///C:/key.txt", "https://", "https://me:secret@api.x.com/v1", "javascript:alert(1)", "https://api x.com", "не адрес"] {
            let refused = own(wrong).unwrap_err();
            assert!(!refused.contains("secret"), "{wrong}: {refused}");
        }
    }
    #[test]
    fn a_key_is_taken_out_of_what_was_pasted() {
        for pasted in [
            "sk-1.a_B", "  sk-1.a_B\r\n", "Bearer sk-1.a_B", "bearer  sk-1.a_B", "\"sk-1.a_B\"", "'sk-1.a_B',", "Authorization: Bearer sk-1.a_B", "x-api-key: sk-1.a_B",
            "sk-1\n.a_B", "Api-Key sk-1.a_B", "Basic sk-1.a_B", "\u{feff}sk-1.a_B\u{200b}", "OPENAI_API_KEY=sk-1.a_B", "export OPENAI_API_KEY=\"sk-1.a_B\"",
            // The quotes that a text editor puts, and the end of a sentence in a letter.
            "\u{201c}sk-1.a_B\u{201d}", "\u{201e}sk-1.a_B\u{201c}", "\u{2018}sk-1.a_B\u{2019}", "\u{ab}sk-1.a_B\u{bb}", "OPENAI_API_KEY=\u{201c}sk-1.a_B\u{201d}", "sk-1.a_B.",
            "\"sk-1.a_B\".",
        ] {
            assert_eq!(key(pasted).as_deref(), Ok("sk-1.a_B"), "{pasted:?}");
        }
        assert_eq!(key("MDE5Yj==").as_deref(), Ok("MDE5Yj=="), "the key of GigaChat ends with these signs");
        assert_eq!(key("abc=def").as_deref(), Ok("abc=def"), "a small letter: not the name of a variable");
        for wrong in ["", " \n", "\"\"", "Bearer", "ключ-1", "sk-1 sk-2", &"a".repeat(8193)] {
            let refused = key(wrong).unwrap_err();
            assert!(!refused.contains("sk-1") && !refused.contains("ключ-1"), "{wrong}: {refused}");
        }
    }
    #[test]
    fn the_part_of_the_address_is_taken_out_of_the_whole_one() {
        for pasted in ["my-res", " my-res\n", "https://my-res.openai.azure.com/", "my-res.openai.azure.com", "https://my-res.services.ai.azure.com/openai/v1"] {
            assert_eq!(part(pasted).as_deref(), Some("my-res"), "{pasted}");
        }
        assert_eq!(part("us-east-1").as_deref(), Some("us-east-1"));
        for wrong in ["", "../x", "a b", "a?b", "a@b", "ресурс", &"a".repeat(65)] {
            assert_eq!(part(wrong), None, "{wrong}");
        }
    }
}
