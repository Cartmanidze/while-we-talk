//! What GitHub says about the newest release. The file `update.json` lies there beside the installer, signed with the secret
//! key of this project by scripts/update-file.mjs. Nothing in it is believed without that signature.

use crate::model_download::{Model, ModelFile};
use crate::system_network::bad_certificate;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

const ADDRESS: &str = "https://github.com/Cartmanidze/while-we-talk/releases";
/// The public half of the key that signs the releases. The script compares its key with this line.
const KEY: &str = "VzfWOvQtpxpCUMOjbn9v8X6cFPgGog7O28P3xldHXks=";
/// Far more than the file ever has. What is longer is a page of somebody else.
const LIMIT: usize = 64 * 1024;

/// The installer for Windows.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Setup { pub name: String, pub bytes: u64, pub sha256: String }
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Release { pub version: Version, pub setup: Setup }

/// Why nothing is known about the newest release. The number is the answer of the site.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble { NoAnswer, Certificate, Refused(u16), Unreadable, NotSigned }

/// Where the releases lie, and the key they are signed with.
pub struct Site { address: String, key: Vec<u8> }

impl Site {
    /// `key`: 32 bytes in base64. With any other words in it no release is believed.
    pub fn new(address: &str, key: &str) -> Self { Self { address: address.into(), key: STANDARD.decode(key).unwrap_or_default() } }

    /// The releases of this project. A build for a check may have others; `Build.ps1` never lets it.
    pub fn github() -> Self { Self::new(option_env!("WWT_UPDATE_SITE").unwrap_or(ADDRESS), option_env!("WWT_UPDATE_KEY").unwrap_or(KEY)) }

    /// The release the file tells about, if the file is ours.
    pub fn read(&self, file: &[u8]) -> Result<Release, Trouble> {
        #[derive(Deserialize)]
        struct Signed { release: String, signature: String }
        let Signed { release, signature } = serde_json::from_slice(file).map_err(|_| Trouble::Unreadable)?;
        let signature = STANDARD.decode(signature).map_err(|_| Trouble::NotSigned)?;
        UnparsedPublicKey::new(&ED25519, &self.key).verify(release.as_bytes(), &signature).map_err(|_| Trouble::NotSigned)?;
        let release: Release = serde_json::from_str(&release).map_err(|_| Trouble::Unreadable)?;
        // A name, not a path to somewhere else.
        let name = Path::new(&release.setup.name);
        if name.file_name() == Some(name.as_os_str()) { Ok(release) } else { Err(Trouble::Unreadable) }
    }

    /// Asks for the newest release. Its file comes along: it lies beside what is downloaded.
    pub async fn ask(&self, client: reqwest::ClientBuilder) -> Result<(Vec<u8>, Release), Trouble> {
        let failed = |error: reqwest::Error| if bad_certificate(&error) { Trouble::Certificate } else { Trouble::NoAnswer };
        let client = client.connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(30)).build().map_err(failed)?;
        let mut answer = client.get(format!("{}/latest/download/update.json", self.address)).send().await.map_err(failed)?;
        if !answer.status().is_success() { return Err(Trouble::Refused(answer.status().as_u16())); }
        let mut file = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(failed)? {
            file.extend_from_slice(&part);
            if file.len() > LIMIT { return Err(Trouble::Unreadable); }
        }
        let release = self.read(&file)?;
        Ok((file, release))
    }

    /// What is new in a version.
    pub fn page(&self, version: &Version) -> String { format!("{}/tag/v{version}", self.address) }

    /// The installer for the downloader. The address names the version: a release that comes out meanwhile changes nothing.
    pub fn model(&self, release: &Release) -> Model {
        let Setup { name, bytes, sha256 } = release.setup.clone();
        Model { name: release.version.to_string(), files: vec![ModelFile { name, bytes, sha256 }], sources: vec![format!("{}/download/v{}", self.address, release.version)] }
    }
}

impl Trouble {
    pub fn text(&self) -> String {
        match self {
            Self::NoAnswer => "GitHub не отвечает. Проверь интернет.".into(),
            Self::Certificate => "Не удалось проверить защищённое соединение с GitHub. Проверь дату на компьютере. Иногда мешает антивирус, который проверяет трафик.".into(),
            Self::Refused(code) => format!("GitHub не ответил на вопрос о новой версии (код {code}). Попробуй позже."),
            Self::Unreadable => "Вместо сведений о новой версии пришло что-то другое. Так бывает в сети, где сначала нужно войти на её страницу.".into(),
            Self::NotSigned => "Подпись новой версии не подошла, поэтому приложение её не поставит.".into(),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::model_download::tests::{Move, Site as Server};
    use ring::signature::Ed25519KeyPair;

    /// What the script has written with a key made for this test.
    const SIGNED: &str = r#"{
  "release": "{\"version\":\"0.16.0\",\"setup\":{\"name\":\"WhileWeTalk-0.16.0-x64-setup.exe\",\"bytes\":25,\"sha256\":\"cf039d0b6446bd3f62c5151e87f8b09fe58f832ed1b76c94a89410786e0384a4\"}}",
  "signature": "0gCW5eF8zHT4bHBBL1bQsqErMh4TpOlMYVDiwiEGGpQa4/a/VhBaHMHJGBoFhEDiQJCqUuad6j7UClbhnO0vCQ=="
}
"#;
    const ITS_KEY: &str = "PfaB9AHMzpsiamwQa1Wb86gnhH9u+2SIXd/i21Kbo7c=";
    const HERE: &str = "http://127.0.0.1/releases";

    fn pair() -> Ed25519KeyPair { Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap() }
    /// The public half of the key of the tests.
    pub fn key() -> String { use ring::signature::KeyPair; STANDARD.encode(pair().public_key()) }
    /// `update.json` with these words, signed with the key of the tests.
    pub fn signed(release: &str) -> Vec<u8> {
        serde_json::json!({ "release": release, "signature": STANDARD.encode(pair().sign(release.as_bytes())) }).to_string().into_bytes()
    }
    fn words(version: &str, name: &str) -> String {
        format!(r#"{{"version":"{version}","setup":{{"name":"{name}","bytes":25,"sha256":"00"}},"notes":"of a later version"}}"#)
    }

    #[test]
    fn a_file_of_the_script_is_read() {
        let release = Site::new(HERE, ITS_KEY).read(SIGNED.as_bytes()).unwrap();
        assert_eq!(release.version, Version::new(0, 16, 0));
        assert_eq!(release.setup, Setup { name: "WhileWeTalk-0.16.0-x64-setup.exe".into(), bytes: 25,
            sha256: "cf039d0b6446bd3f62c5151e87f8b09fe58f832ed1b76c94a89410786e0384a4".into() });
    }
    #[test]
    fn a_file_somebody_else_signed_or_changed_is_not() {
        let read = |text: &str, key: &str| Site::new(HERE, key).read(text.as_bytes());
        assert_eq!(read(&SIGNED.replace("0.16.0", "0.17.0"), ITS_KEY), Err(Trouble::NotSigned));
        assert_eq!(read(SIGNED, &key()), Err(Trouble::NotSigned));
        assert_eq!(read(SIGNED, ""), Err(Trouble::NotSigned));
        for signature in ["", "не подпись", "AAAA"] {
            assert_eq!(read(&serde_json::json!({ "release": words("0.16.0", "a.exe"), "signature": signature }).to_string(), ITS_KEY), Err(Trouble::NotSigned), "{signature}");
        }
    }
    #[test]
    fn what_is_not_the_file_of_a_release_is_told_apart() {
        let read = |file: &[u8]| Site::new(HERE, &key()).read(file);
        assert!(read(&signed(&words("0.16.0", "a.exe"))).is_ok(), "a field of a later version is no trouble");
        for file in [b"<html>".to_vec(), b"{}".to_vec(), signed("{}"), signed(&words("шестнадцать", "a.exe"))] {
            assert_eq!(read(&file), Err(Trouble::Unreadable));
        }
        // The name becomes a file in the folder of the update, and nowhere else.
        for name in ["", "..", "../a.exe", "a/b.exe", "/a.exe"] { assert_eq!(read(&signed(&words("0.16.0", name))), Err(Trouble::Unreadable), "{name}"); }
        #[cfg(windows)]
        for name in ["C:a.exe", "C:\\\\a.exe", "a\\\\b.exe"] { assert_eq!(read(&signed(&words("0.16.0", name))), Err(Trouble::Unreadable), "{name}"); }
    }
    #[test]
    fn the_addresses_name_the_version() {
        let release = Site::new(HERE, ITS_KEY).read(SIGNED.as_bytes()).unwrap();
        let github = Site::github();
        assert_eq!(github.page(&release.version), "https://github.com/Cartmanidze/while-we-talk/releases/tag/v0.16.0");
        let model = github.model(&release);
        assert_eq!((model.name.as_str(), model.total()), ("0.16.0", 25));
        assert_eq!(model.sources, ["https://github.com/Cartmanidze/while-we-talk/releases/download/v0.16.0"]);
        assert_eq!((model.files[0].name.as_str(), model.files[0].sha256.as_str()), (release.setup.name.as_str(), release.setup.sha256.as_str()));
        assert_eq!(github.key.len(), 32);
    }

    async fn ask(file: Vec<u8>, moves: &[Move]) -> (Result<(Vec<u8>, Release), Trouble>, Vec<String>) {
        let server = Server::with(vec![("update.json", file)], moves).await;
        let answer = Site::new(&server.address, &key()).ask(reqwest::Client::builder()).await;
        (answer, server.paths())
    }
    #[tokio::test]
    async fn the_newest_release_is_asked_for() {
        let file = signed(&words("0.16.0", "a.exe"));
        let (answer, paths) = ask(file.clone(), &[]).await;
        let (given, release) = answer.unwrap();
        assert_eq!((given, release.version), (file, Version::new(0, 16, 0)));
        assert_eq!(paths, ["/models/latest/download/update.json"]);
    }
    #[tokio::test]
    async fn every_other_answer_has_its_reason() {
        let file = || signed(&words("0.16.0", "a.exe"));
        assert_eq!(ask(file(), &[Move::Status(404)]).await.0, Err(Trouble::Refused(404)));
        assert_eq!(ask(file(), &[Move::Drop]).await.0, Err(Trouble::NoAnswer));
        assert_eq!(ask(file(), &[Move::CutAfter(10)]).await.0, Err(Trouble::NoAnswer));
        assert_eq!(ask(b"<html>".to_vec(), &[]).await.0, Err(Trouble::Unreadable));
        assert_eq!(ask(vec![b' '; LIMIT + 1], &[]).await.0, Err(Trouble::Unreadable));
        let nobody = Site::new("http://127.0.0.1:1", &key()).ask(reqwest::Client::builder()).await;
        assert_eq!(nobody, Err(Trouble::NoAnswer));
    }
    #[tokio::test]
    #[ignore = "Asks the real GitHub. After every release: its update.json is there, and this version believes it."]
    async fn the_last_release_on_github_is_ours() {
        let (_, release) = Site::new(ADDRESS, KEY).ask(crate::system_network::client()).await.unwrap();
        println!("{release:?}");
    }
    #[test]
    fn every_trouble_is_told_in_words() {
        for trouble in [Trouble::NoAnswer, Trouble::Certificate, Trouble::Refused(404), Trouble::Unreadable, Trouble::NotSigned] {
            let text = trouble.text();
            assert!(text.ends_with('.') && text.contains(' '), "{text}");
        }
        assert!(Trouble::Refused(404).text().contains("404"));
    }
}
