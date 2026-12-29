//! The network as Windows sets it up for browsers, and the free space on a disk.
// Elsewhere the app only asks for its newest version, and such a computer has neither this proxy nor these disks.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;
use url::Url;

/// The proxy from the settings of Windows, as Windows keeps it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsProxy { pub servers: String, pub bypass: String }

impl WindowsProxy {
    /// The proxy for this address. None: go directly, as also with a proxy of the SOCKS kind alone.
    pub fn for_url(&self, url: &Url) -> Option<Url> {
        let host = url.host_str()?.to_lowercase();
        let mut exceptions = self.bypass.split([';', ',', ' ', '\t', '\r', '\n']).filter(|entry| !entry.is_empty());
        if exceptions.any(|entry| if entry == "<local>" { !host.contains(['.', ':']) } else { fits(&entry.to_lowercase(), &host) }) { return None; }
        // One server for everything, or one for each kind of address: `http=…;https=…;socks=…`.
        let server = self.servers.split(';').find_map(|entry| match entry.split_once('=') {
            Some((kind, server)) => kind.trim().eq_ignore_ascii_case(url.scheme()).then_some(server.trim()),
            None => Some(entry.trim()).filter(|server| !server.is_empty()),
        })?;
        let server = Url::parse(&if server.contains("://") { server.to_owned() } else { format!("http://{server}") }).ok()?;
        matches!(server.scheme(), "http" | "https").then_some(server)
    }
}

/// `*` in the pattern stands for any letters.
fn fits(pattern: &str, host: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else { return pattern == host; };
    let (middle, last) = rest.rsplit_once('*').unwrap_or(("", rest));
    let Some(mut left) = host.strip_prefix(first) else { return false; };
    for part in middle.split('*') {
        let Some(place) = left.find(part) else { return false; };
        left = &left[place + part.len()..];
    }
    left.ends_with(last)
}

/// A client that reaches the network as a browser does: through the proxy of Windows, with its certificates. If a script
/// (PAC) chooses the proxy, it goes directly. Every root of Windows is trusted, whatever Windows allows it for: this client
/// is for files whose sums the app knows, not for a login.
pub fn client() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(windows)]
    let builder = {
        let builder = windows_certificates().into_iter().fold(builder, reqwest::ClientBuilder::add_root_certificate);
        let proxy = windows_proxy();
        if proxy.servers.is_empty() { builder } else { through_proxy(builder, proxy) }
    };
    builder
}

/// The same proxy for a client that carries keys: the certificates stay those of the library. The settings are read anew for
/// each address, so that a proxy turned on later works too. One that is set for programs (`HTTPS_PROXY`) goes before them.
pub fn proxied(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    #[cfg(windows)]
    let builder = {
        let for_programs = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"].iter().any(|name| std::env::var_os(name).is_some_and(|proxy| !proxy.is_empty()));
        if for_programs { builder } else { builder.proxy(reqwest::Proxy::custom(|url| windows_proxy().for_url(url))) }
    };
    builder
}

fn through_proxy(builder: reqwest::ClientBuilder, proxy: WindowsProxy) -> reqwest::ClientBuilder {
    builder.proxy(reqwest::Proxy::custom(move |url| proxy.for_url(url)))
}

#[cfg(windows)]
fn windows_proxy() -> WindowsProxy {
    use windows::{core::PWSTR, Win32::{Foundation::{GlobalFree, HGLOBAL}, Networking::WinHttp::{WinHttpGetIEProxyConfigForCurrentUser, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG}}};
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) }.is_err() { return WindowsProxy::default(); }
    // The texts are ours to free.
    let take = |text: PWSTR| {
        if text.is_null() { return String::new(); }
        let copy = unsafe { text.to_string() }.unwrap_or_default();
        let _ = unsafe { GlobalFree(Some(HGLOBAL(text.0.cast()))) };
        copy
    };
    take(config.lpszAutoConfigUrl);
    WindowsProxy { servers: take(config.lpszProxy), bypass: take(config.lpszProxyBypass) }
}

/// The site did not prove who it is: a wrong date on the computer, or somebody between it and the app.
pub fn bad_certificate(error: &(dyn std::error::Error + 'static)) -> bool {
    if matches!(error.downcast_ref(), Some(rustls::Error::InvalidCertificate(_))) { return true; }
    // An error of `io` skips the error inside it when it names its source.
    let inside = error.downcast_ref::<std::io::Error>().and_then(|error| error.get_ref()).map(|inside| inside as &(dyn std::error::Error + 'static));
    inside.or_else(|| error.source()).is_some_and(bad_certificate)
}

/// The roots Windows trusts. One that reqwest cannot read is left out: with it no client would be made at all.
#[cfg(windows)]
fn windows_certificates() -> Vec<reqwest::Certificate> {
    use windows::{core::w, Win32::Security::Cryptography::{CertCloseStore, CertEnumCertificatesInStore, CertOpenSystemStoreW}};
    let mut found = Vec::new();
    unsafe {
        let Ok(store) = CertOpenSystemStoreW(None, w!("ROOT")) else { return found; };
        // Each call frees the certificate it is given.
        let mut root = CertEnumCertificatesInStore(store, None);
        while !root.is_null() {
            let bytes = std::slice::from_raw_parts((*root).pbCertEncoded, (*root).cbCertEncoded as usize);
            if rustls::RootCertStore::empty().add(bytes.into()).is_ok() { found.extend(reqwest::Certificate::from_der(bytes)); }
            root = CertEnumCertificatesInStore(store, Some(root));
        }
        let _ = CertCloseStore(Some(store), 0);
    }
    found
}

/// Free bytes on the disk of `folder`, which may not exist yet. None: unknown, always so in Linux.
pub fn free_space(folder: &Path) -> Option<u64> {
    #[cfg(windows)] {
        use windows::{core::HSTRING, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};
        let there = folder.ancestors().find(|folder| folder.is_dir())?;
        let mut free = 0;
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(there), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
    #[cfg(not(windows))] { let _ = folder; None }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: &str = "https://huggingface.co/x";
    const PROXY: &str = "127.0.0.1:8080";
    fn through(servers: &str, bypass: &str, url: &str) -> Option<String> {
        WindowsProxy { servers: servers.into(), bypass: bypass.into() }.for_url(&Url::parse(url).unwrap()).map(String::from)
    }

    #[test]
    fn the_proxy_is_read_as_windows_writes_it() {
        for servers in [PROXY, "http://127.0.0.1:8080", "http=127.0.0.1:1;https=127.0.0.1:8080;socks=127.0.0.1:3", " HTTPS = 127.0.0.1:8080 "] {
            assert_eq!(through(servers, "", HUB).as_deref(), Some("http://127.0.0.1:8080/"), "{servers}");
        }
        for servers in ["", ";", "http=127.0.0.1:1", "socks=127.0.0.1:3", "socks5://127.0.0.1:3", "не адрес"] {
            assert_eq!(through(servers, "", HUB), None, "{servers}");
        }
        assert_eq!(through("proxy.office", "", HUB).as_deref(), Some("http://proxy.office/"), "without a port it is 80");
    }
    #[test]
    fn sites_from_the_exceptions_go_directly() {
        for bypass in ["huggingface.co", "*.co", "localhost;HuggingFace.co", "hugging*", "*gging*.co", "*", "localhost, huggingface.co"] {
            assert_eq!(through(PROXY, bypass, HUB), None, "{bypass}");
        }
        for bypass in ["", "<local>", "localhost;127.*", "face.co", "hugging", "*.com", "*x*.co", "huggingface.co*x"] {
            assert!(through(PROXY, bypass, HUB).is_some(), "{bypass}");
        }
        assert_eq!(through(PROXY, "<local>", "http://server/x"), None);
        assert!(through(PROXY, "aba*ba", "http://aba/x").is_some(), "the end does not lie over the beginning");
    }
    /// What the first request of a client with this proxy says to it.
    #[tokio::test]
    async fn a_request_really_goes_to_the_proxy() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = WindowsProxy { servers: listener.local_addr().unwrap().to_string(), bypass: "<local>".into() };
        let asked = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 1024];
            let length = stream.read(&mut request).await.unwrap();
            stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await.unwrap();
            String::from_utf8_lossy(&request[..length]).into_owned()
        });
        let client = through_proxy(reqwest::Client::builder(), proxy).build().unwrap();
        assert_eq!(client.get("http://model.invalid/x").send().await.unwrap().status(), 204);
        assert!(asked.await.unwrap().starts_with("GET http://model.invalid/x HTTP/1.1\r\n"));
    }
    #[test]
    fn a_bad_certificate_is_recognised_inside_the_error() {
        let bad = || rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        let wrapped = |error: rustls::Error| std::io::Error::other(std::io::Error::new(std::io::ErrorKind::InvalidData, error));
        assert!(bad_certificate(&bad()) && bad_certificate(&wrapped(bad())));
        assert!(!bad_certificate(&wrapped(rustls::Error::HandshakeNotComplete)) && !bad_certificate(&std::io::Error::from(std::io::ErrorKind::TimedOut)));
    }
    #[cfg(windows)]
    #[test]
    fn a_client_is_made_from_this_windows() {
        assert!(!windows_certificates().is_empty());
        client().build().unwrap();
        assert!(free_space(&std::env::temp_dir().join("нет такой папки/и такой")).unwrap() > 0);
        assert_eq!(free_space(Path::new("")), None);
    }
}
