//! Downloads the model of speech recognition. What has come stays on the disk, the next download goes on from there, and
//! the model gets its name only when every file has its sum.

use crate::journal::{self, Part};
use crate::recognition::{Card, OWN_MODEL};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs;
use std::future::Future;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::Url;

/// Stays free on the disk after the download.
const RESERVE: u64 = 200_000_000;

#[derive(Clone)]
pub struct ModelFile { pub name: String, pub bytes: u64, pub sha256: String }
/// `sources`: the addresses of the folder with the files. The next one is asked when one does not give them.
#[derive(Clone)]
pub struct Model { pub name: String, pub files: Vec<ModelFile>, pub sources: Vec<String> }

impl Model {
    pub fn total(&self) -> u64 { self.files.iter().map(|file| file.bytes).sum() }
    /// Where the model lies among the others in `folder`, and where it lies until it is whole.
    pub fn ready(&self, folder: &Path) -> PathBuf { folder.join(&self.name) }
    pub fn part(&self, folder: &Path) -> PathBuf { folder.join(format!("{}.part", self.name)) }
    /// How much of an unfinished download is here.
    pub fn saved(&self, folder: &Path) -> u64 { self.files.iter().map(|file| file.saved(&self.part(folder))).sum() }
    /// The model has its name, and every file its size. The sums were compared when it came.
    pub fn is_whole(&self, folder: &Path) -> bool {
        self.files.iter().all(|file| fs::metadata(self.ready(folder).join(&file.name)).is_ok_and(|there| there.len() == file.bytes))
    }
    /// How much of the model is here, ready or not.
    pub fn here(&self, folder: &Path) -> u64 { if self.is_whole(folder) { self.total() } else { self.saved(folder) } }
}

impl ModelFile {
    /// How much of the file has come. One longer than it should be counts as nothing: it is written anew.
    fn saved(&self, part: &Path) -> u64 {
        fs::metadata(part.join(&self.name)).ok().map(|there| there.len()).filter(|length| *length <= self.bytes).unwrap_or(0)
    }
}

/// The model the button downloads, in a version that never changes.
pub fn small() -> Model {
    let file = |name: &str, bytes, sha256: &str| ModelFile { name: name.into(), bytes, sha256: sha256.into() };
    Model {
        name: OWN_MODEL.into(),
        files: vec![
            file("config.json", 2_370, "b55496ac7940a7ae47d2c01eab40edfd8701feec1229d9cce3b40014383fb828"),
            file("tokenizer.json", 2_203_239, "fb7b63191e9bb045082c79fd742a3106a12c99513ab30df4a0d47fa6cb6fd0ab"),
            file("vocabulary.txt", 459_861, "34ce3fe1c5041027b3f8d42912270993f986dbc4bb34cf27f951e34a1e453913"),
            file("model.bin", 483_546_902, "3e305921506d8872816023e4c273e75d2419fb89b24da97b4fe7bce14170d671"),
        ],
        sources: vec!["https://huggingface.co/Systran/faster-whisper-small/resolve/536b0662742c02347bc0e980a01041f333bce120".into()],
    }
}

/// `pauses`: before each of the tries in a row that bring nothing new. `silence`: how long a site may send nothing.
/// `rename`: how long the ready folder may refuse its name.
pub struct Timing { pub pauses: Vec<Duration>, pub connect: Duration, pub silence: Duration, pub report: Duration, pub rename: Duration }

impl Default for Timing {
    fn default() -> Self {
        Self { pauses: [1, 2, 4, 8, 15].map(Duration::from_secs).to_vec(), connect: Duration::from_secs(10), silence: Duration::from_secs(30),
            report: Duration::from_millis(500), rename: Duration::from_secs(10) }
    }
}

pub struct Download {
    /// The app's folder of models.
    pub folder: PathBuf,
    pub model: Model,
    /// Asked anew before every pass through the addresses: the proxy may have changed meanwhile.
    pub client: Box<dyn Fn() -> reqwest::ClientBuilder + Send + Sync>,
    pub free_space: fn(&Path) -> Option<u64>,
    pub timing: Timing,
    /// What else will need room on the disk after this download.
    pub also: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { Loaded { saved: u64 }, Retrying { saved: u64 }, Checking }

#[derive(Debug, PartialEq)]
pub enum Stop { Cancelled, Failed(Failure) }

/// Why the model did not come. The numbers are the answers of the site.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure { NoAnswer, Broken, Refused(u16), Overloaded(u16), Certificate, NoSpace { disk: Option<char>, missing: u64 }, NotWritten(PathBuf), WrongSum }

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Self::NoAnswer => "Сайт с моделью не отвечает. Проверь интернет. Если другие сайты открываются, включи или выключи VPN.".into(),
            Self::Broken => "Связь прервалась.".into(),
            Self::Refused(code) => format!("Сайт с моделью отказал (код {code}). Так бывает, когда он закрыт в твоей стране или сети. Попробуй через VPN."),
            Self::Overloaded(code) => format!("Сайт с моделью сейчас не справляется (код {code}). Попробуй через несколько минут."),
            Self::Certificate => "Не удалось проверить защищённое соединение с сайтом. Проверь дату на компьютере. Иногда мешает антивирус, который проверяет трафик.".into(),
            Self::NoSpace { disk, missing } => {
                let disk = disk.map(|letter| format!(" {letter}:")).unwrap_or_default();
                format!("На диске{disk} не хватает места: освободи ещё {} МБ.", missing.div_ceil(1_000_000))
            }
            Self::NotWritten(folder) => format!("Windows не дала записать модель в папку {}.", folder.display()),
            Self::WrongSum => "Файл скачался с ошибкой, я его удалил. Нажми \"Повторить\", чтобы скачать его снова.".into(),
        }
    }
    /// Another try at the same address may go better.
    fn may_pass(&self) -> bool { matches!(self, Self::NoAnswer | Self::Broken | Self::Overloaded(_)) }
    /// Another address may do better.
    fn is_of_the_site(&self) -> bool { self.may_pass() || matches!(self, Self::Refused(_) | Self::Certificate) }
}

impl Download {
    fn ready(&self) -> PathBuf { self.model.ready(&self.folder) }
    fn part(&self) -> PathBuf { self.model.part(&self.folder) }

    /// How much of the model lies in the folder of the download.
    pub fn saved(&self) -> u64 { self.model.saved(&self.folder) }

    /// Takes the ready model away, before it is downloaded anew.
    pub fn remove(&self) -> io::Result<()> { remove_folder(&self.ready()) }

    /// Brings what is missing, checks it and gives the model its name.
    pub async fn run(&self, cancel: watch::Receiver<bool>, report: impl Fn(Step)) -> Result<(), Stop> {
        let started = Instant::now();
        journal::write(Part::Whisper, "загрузка начата", &[("модель", self.model.name.clone()), ("скачано", megabytes(self.saved()))]);
        let result = self.bring(&cancel, &report).await;
        let outcome = match &result { Ok(()) => "готова", Err(Stop::Cancelled) => "отменена", Err(Stop::Failed(_)) => "ошибка" };
        let saved = if result.is_ok() { self.model.total() } else { self.saved() };
        journal::write(Part::Whisper, "загрузка окончена", &[("исход", outcome.to_owned()), ("скачано", megabytes(saved)), ("длительность", journal::seconds(started.elapsed()))]);
        result
    }

    async fn bring(&self, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), Stop> {
        tokio::fs::create_dir_all(self.part()).await.map_err(|error| self.trouble(self.not_written(&error), None, error.to_string()))?;
        if self.saved() < self.model.total() { self.load(cancel, report).await?; }
        report(Step::Loaded { saved: self.model.total() });
        report(Step::Checking);
        self.check().await?;
        self.give_name().await
    }

    /// Passes through the addresses until all files are here or the tries are over.
    async fn load(&self, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), Stop> {
        if let Some(free) = (self.free_space)(&self.folder).filter(|free| *free < self.needed()) {
            return Err(self.trouble(self.no_space(free), None, String::new()));
        }
        report(Step::Loaded { saved: self.saved() });
        let mut tries = 0;
        loop {
            let before = self.saved();
            let Some((failure, hope)) = self.pass(cancel, report).await? else { return Ok(()); };
            // Something new has come: the count starts anew.
            if self.saved() > before { tries = 0; }
            let Some(pause) = self.timing.pauses.get(tries).filter(|_| hope) else { return Err(Stop::Failed(failure)); };
            tries += 1;
            report(Step::Retrying { saved: self.saved() });
            unless_cancelled(cancel, tokio::time::sleep(*pause)).await?;
        }
    }

    /// Asks the addresses one after another. None: all files are here. Some: why the last address did not give them, and
    /// whether another pass may help.
    async fn pass(&self, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<Option<(Failure, bool)>, Stop> {
        let client = match (self.client)().connect_timeout(self.timing.connect).read_timeout(self.timing.silence).build() {
            Ok(client) => client,
            Err(error) => { self.trouble(Failure::NoAnswer, None, reason(error)); return Ok(Some((Failure::NoAnswer, true))); }
        };
        let mut outcome = None;
        for source in &self.model.sources {
            let mut given = Ok(());
            for file in &self.model.files {
                given = self.fetch(&client, source, file, cancel, report).await;
                if given.is_err() { break; }
            }
            match given {
                Ok(()) => return Ok(None),
                Err(Stop::Failed(failure)) if failure.is_of_the_site() => {
                    let hope = failure.may_pass() || outcome.is_some_and(|(_, hope)| hope);
                    outcome = Some((failure, hope));
                }
                Err(stop) => return Err(stop),
            }
        }
        Ok(outcome)
    }

    /// Brings the missing part of one file from the folder `source`.
    async fn fetch(&self, client: &reqwest::Client, source: &str, file: &ModelFile, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), Stop> {
        let mut have = file.saved(&self.part());
        if have == file.bytes { return Ok(()); }
        let mut request = client.get(format!("{source}/{}", file.name));
        if have > 0 { request = request.header("Range", format!("bytes={have}-")); }
        let mut response = unless_cancelled(cancel, request.send()).await?.map_err(|error| {
            let failure = if bad_certificate(&error) { Failure::Certificate } else { Failure::NoAnswer };
            self.trouble(failure, error.url().cloned().as_ref(), reason(error))
        })?;
        let at = response.url().clone();
        let trouble = |failure: Failure, raw: &str| self.trouble(failure, Some(&at), raw.to_owned());
        let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
        let (length, range) = (header("Content-Length"), header("Content-Range"));
        let whole = match response.status().as_u16() {
            // The site cannot go on from the middle: the file starts over.
            200 => { have = 0; length.as_str() }
            206 if range.starts_with(&format!("bytes {have}-")) => range.rsplit('/').next().unwrap_or_default(),
            206 => return Err(trouble(Failure::Broken, &format!("Content-Range: {range}"))),
            code @ (429 | 500..=599) => return Err(trouble(Failure::Overloaded(code), "")),
            code => return Err(trouble(Failure::Refused(code), "")),
        };
        if whole.parse().is_ok_and(|whole: u64| whole != file.bytes) { return Err(trouble(Failure::WrongSum, &format!("{}: {whole}", file.name))); }

        let not_written = |error: io::Error| trouble(self.not_written(&error), &error.to_string());
        let mut options = tokio::fs::OpenOptions::new();
        if have == 0 { options.write(true).truncate(true) } else { options.append(true) };
        let mut target = options.create(true).open(self.part().join(&file.name)).await.map_err(not_written)?;
        let mut told = Instant::now();
        while have < file.bytes {
            let bytes = match unless_cancelled(cancel, response.chunk()).await? {
                Ok(Some(bytes)) => bytes,
                Ok(None) => return Err(trouble(Failure::Broken, "")),
                Err(error) => return Err(trouble(Failure::Broken, &reason(error))),
            };
            let bytes = &bytes[..bytes.len().min((file.bytes - have) as usize)];
            target.write_all(bytes).await.map_err(not_written)?;
            // Without it the last bytes may still be on their way to the disk when the next request counts them.
            target.flush().await.map_err(not_written)?;
            have += bytes.len() as u64;
            if told.elapsed() >= self.timing.report {
                told = Instant::now();
                report(Step::Loaded { saved: self.saved() });
            }
        }
        Ok(())
    }

    /// Compares every file with its sum. It takes seconds, so it has a thread of its own. A wrong file goes.
    async fn check(&self) -> Result<(), Stop> {
        let files: Vec<_> = self.model.files.iter().map(|file| (self.part().join(&file.name), file.sha256.clone())).collect();
        let wrong = tokio::task::spawn_blocking(move || -> io::Result<Vec<String>> {
            let mut wrong = Vec::new();
            for (path, sum) in files {
                let mut hasher = Sha256::new();
                io::copy(&mut fs::File::open(&path)?, &mut hasher)?;
                let is = format!("{:x}", hasher.finalize());
                if is != sum { fs::remove_file(&path)?; wrong.push(format!("{}: {is}", path.display())); }
            }
            Ok(wrong)
        }).await.map_err(io::Error::other).and_then(|wrong| wrong).map_err(|error| self.trouble(self.not_written(&error), None, error.to_string()))?;
        if wrong.is_empty() { Ok(()) } else { Err(self.trouble(Failure::WrongSum, None, wrong.join(" "))) }
    }

    async fn give_name(&self) -> Result<(), Stop> {
        let named = patiently(self.timing.rename, || self.remove().and_then(|()| fs::rename(self.part(), self.ready()))).await;
        named.map_err(|error| self.trouble(self.not_written(&error), None, error.to_string()))
    }

    /// What the disk has to take: the rest of the model, what comes after it and the reserve.
    fn needed(&self) -> u64 { self.model.total() - self.model.here(&self.folder) + self.also + RESERVE }
    fn no_space(&self, free: u64) -> Failure { Failure::NoSpace { disk: disk_of(&self.folder), missing: self.needed().saturating_sub(free).max(1) } }
    /// What it means that the disk did not take a file.
    pub fn not_written(&self, error: &io::Error) -> Failure {
        if error.kind() == ErrorKind::StorageFull { self.no_space((self.free_space)(&self.folder).unwrap_or(0)) } else { Failure::NotWritten(self.folder.clone()) }
    }

    /// Tells the journal. `raw`: the words of the library or the system.
    pub fn trouble(&self, failure: Failure, at: Option<&Url>, raw: String) -> Stop {
        journal::write(Part::Whisper, "загрузка прервалась",
            &[("причина", format!("{failure:?}")), ("сайт", site(at)), ("скачано", megabytes(self.saved())), (journal::RAW, raw)]);
        Stop::Failed(failure)
    }
}

/// Does something with the files that have just come. An antivirus may still hold one: then it goes a little later.
pub async fn patiently(time: Duration, act: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let until = Instant::now() + time;
    loop {
        let done = act();
        if done.is_ok() || Instant::now() >= until { return done; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Takes a folder away with all that lies in it, if it is there.
pub fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) { Err(error) if error.kind() != ErrorKind::NotFound => Err(error), _ => Ok(()) }
}

/// One download at a time. Settings of recognition saved meanwhile wait for its end.
#[derive(Default)]
pub struct DownloadGate { state: Mutex<Option<Running>> }
struct Running { cancel: watch::Sender<bool>, settings_changed: bool }

impl DownloadGate {
    /// None: one runs already. The download ends when the receiver shows true.
    pub fn begin(&self) -> Option<watch::Receiver<bool>> {
        let mut state = self.state.lock().unwrap();
        if state.is_some() { return None; }
        let (cancel, cancelled) = watch::channel(false);
        *state = Some(Running { cancel, settings_changed: false });
        Some(cancelled)
    }
    pub fn cancel(&self) {
        if let Some(running) = &*self.state.lock().unwrap() { running.cancel.send_replace(true); }
    }
    pub fn running(&self) -> bool { self.state.lock().unwrap().is_some() }
    /// True: a download runs, and its end will start recognition with the new settings.
    pub fn settings_changed(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if let Some(running) = &mut *state { running.settings_changed = true; }
        state.is_some()
    }
    /// True: the settings were changed meanwhile.
    pub fn end(&self) -> bool { self.state.lock().unwrap().take().is_some_and(|running| running.settings_changed) }
}

pub fn card_of(step: &Step, total: u64) -> Card {
    match *step {
        Step::Loaded { saved } => Card::Downloading { saved, total, retrying: false },
        Step::Retrying { saved } => Card::Downloading { saved, total, retrying: true },
        Step::Checking => Card::Checking,
    }
}

/// What the card shows after the download and whether recognition starts now. `before`: the card whose button was pressed.
pub fn after(result: &Result<(), Stop>, settings_changed: bool, saved: u64, total: u64, before: &Card) -> (Card, bool) {
    match result {
        Err(Stop::Cancelled) if !settings_changed => {
            let unopened = if let Card::Offer { unopened, .. } = before { unopened.clone() } else { None };
            (Card::Offer { unopened, saved, total }, false)
        }
        Err(Stop::Failed(failure)) if !settings_changed => (Card::DownloadFailed { reason: failure.text(), saved, total }, false),
        _ => (Card::Starting, true),
    }
}

/// What `work` came to, or Cancelled as soon as the person cancels.
pub async fn unless_cancelled<T>(cancel: &watch::Receiver<bool>, work: impl Future<Output = T>) -> Result<T, Stop> {
    let mut cancel = cancel.clone();
    let cancelled = async {
        let nobody_can = cancel.wait_for(|stop| *stop).await.is_err();
        if nobody_can { std::future::pending::<()>().await; }
    };
    tokio::select! { biased; () = cancelled => Err(Stop::Cancelled), done = work => Ok(done) }
}

/// The site did not prove who it is: a wrong date on the computer, or somebody between it and the app.
fn bad_certificate(error: &(dyn Error + 'static)) -> bool {
    if matches!(error.downcast_ref(), Some(rustls::Error::InvalidCertificate(_))) { return true; }
    // An error of `io` skips the error inside it when it names its source.
    let inside = error.downcast_ref::<io::Error>().and_then(|error| error.get_ref()).map(|inside| inside as &(dyn Error + 'static));
    inside.or_else(|| error.source()).is_some_and(bad_certificate)
}

/// Every word of the library about the failure. Its address stays out: it may hold a key.
fn reason(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut next = error.source();
    while let Some(error) = next { text.push_str(&format!(": {error}")); next = error.source(); }
    text
}

/// The site alone: the rest of the address may hold a key.
fn site(address: Option<&Url>) -> String { address.and_then(Url::host_str).unwrap_or("нет").to_owned() }

fn megabytes(bytes: u64) -> String { format!("{}МБ", bytes / 1_000_000) }

/// The letter of the disk with this folder.
fn disk_of(folder: &Path) -> Option<char> {
    let Component::Prefix(prefix) = folder.components().next()? else { return None; };
    match prefix.kind() { Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(char::from(letter).to_ascii_uppercase()), _ => None }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::recognition::Remedy;
    use std::collections::VecDeque;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    use tokio::io::AsyncReadExt;
    use tokio::net::{TcpListener, TcpStream};

    /// What the site does with a request. With no moves left it gives what is asked for.
    #[derive(Clone, Copy)]
    pub enum Move { CutAfter(usize), SilentAfter(usize), NoRange, NoRangeAndCutAfter(usize), Status(u16), OtherBytes, OtherLength, Drop }
    use Move::*;

    /// The files of the model: 1000 and 5000 bytes.
    fn files() -> [(&'static str, Vec<u8>); 2] {
        [("config.json", (0..1000u32).map(|n| (n % 251) as u8).collect()), ("model.bin", (0..5000u32).map(|n| (n % 241) as u8).collect())]
    }
    const TOTAL: u64 = 6000;

    struct Desk { files: Vec<(&'static str, Vec<u8>)>, moves: VecDeque<Move>, ranges: Vec<Option<String>>, names: Vec<String> }
    /// A site with the model. It remembers which part of which file each request wanted.
    pub struct Site { pub address: String, desk: Arc<Mutex<Desk>> }
    impl Site {
        async fn start(moves: &[Move]) -> Self { Self::with(files().to_vec(), moves).await }
        pub async fn with(files: Vec<(&'static str, Vec<u8>)>, moves: &[Move]) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}/models", listener.local_addr().unwrap());
            let desk = Arc::new(Mutex::new(Desk { files, moves: moves.iter().copied().collect(), ranges: Vec::new(), names: Vec::new() }));
            let shared = desk.clone();
            tokio::spawn(async move { while let Ok((stream, _)) = listener.accept().await { tokio::spawn(serve(stream, shared.clone())); } });
            Self { address, desk }
        }
        fn ranges(&self) -> Vec<Option<String>> { self.desk.lock().unwrap().ranges.clone() }
        /// What the requests have asked for, and what else was noted between them.
        pub fn names(&self) -> Vec<String> { self.desk.lock().unwrap().names.clone() }
        /// Notes something else that happens, in its place between the requests.
        pub fn note(&self) -> impl Fn(&str) + Send + Sync + 'static {
            let desk = self.desk.clone();
            move |what| desk.lock().unwrap().names.push(what.into())
        }
    }
    async fn serve(mut stream: TcpStream, desk: Arc<Mutex<Desk>>) -> std::io::Result<()> {
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut part = [0; 1024];
            match stream.read(&mut part).await? { 0 => return Ok(()), length => request.extend_from_slice(&part[..length]) }
        }
        let request = String::from_utf8(request).unwrap();
        let name = request.split_whitespace().nth(1).unwrap().rsplit('/').next().unwrap().to_owned();
        let range = request.lines().find_map(|line| line.to_lowercase().strip_prefix("range: ").map(str::to_owned));
        let (next, mut bytes) = {
            let mut desk = desk.lock().unwrap();
            let bytes = desk.files.iter().find(|(file, _)| *file == name).unwrap().1.clone();
            desk.ranges.push(range.clone());
            desk.names.push(name);
            (desk.moves.pop_front(), bytes)
        };
        match next {
            Some(Drop) => return Ok(()),
            Some(Status(code)) => {
                stream.write_all(format!("HTTP/1.1 {code} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await?;
                return stream.shutdown().await;
            }
            Some(OtherBytes) => bytes.reverse(),
            Some(OtherLength) => bytes.push(0),
            _ => {}
        }
        let from = range.filter(|_| !matches!(next, Some(NoRange | NoRangeAndCutAfter(_)))).map(|range| range.strip_prefix("bytes=").unwrap().strip_suffix('-').unwrap().parse::<usize>().unwrap());
        let total = bytes.len();
        let status = from.map_or("200 OK".into(), |from| format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{total}", total - 1));
        let body = &bytes[from.unwrap_or(0)..];
        stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await?;
        match next {
            Some(CutAfter(length) | NoRangeAndCutAfter(length)) => stream.write_all(&body[..length]).await?,
            Some(SilentAfter(length)) => {
                stream.write_all(&body[..length]).await?;
                // Until the other side gives up.
                let _ = stream.read(&mut [0; 16]).await;
            }
            _ => stream.write_all(body).await?,
        }
        stream.shutdown().await
    }

    /// The folder of the models of one test. The name of the user has a space and Russian letters.
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self { Self(std::env::temp_dir().join(format!("Анна Тест {:032x}", rand::random::<u128>()))) }
        fn models(&self) -> PathBuf { self.0.join("whisper/models") }
        fn has(&self, path: &str) -> bool { self.models().join(path).exists() }
        fn put(&self, path: &str, bytes: &[u8]) {
            let path = self.models().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        /// The model lies there under its name, whole, and nothing is left of the download.
        fn is_ready(&self) -> bool {
            !self.has("small.part") && files().iter().all(|(name, bytes)| fs::read(self.models().join("small").join(name)).is_ok_and(|there| there == *bytes))
        }
    }
    impl std::ops::Drop for Folder { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    fn download(folder: &Folder, sites: &[&Site]) -> Download {
        let sum = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        Download {
            folder: folder.models(),
            model: Model {
                name: "small".into(),
                files: files().iter().map(|(name, bytes)| ModelFile { name: (*name).into(), bytes: bytes.len() as u64, sha256: sum(bytes) }).collect(),
                sources: sites.iter().map(|site| site.address.clone()).collect(),
            },
            client: Box::new(reqwest::Client::builder),
            free_space: |_| None,
            timing: quick(),
            also: 0,
        }
    }
    /// The pauses of a test.
    pub fn quick() -> Timing {
        Timing { pauses: vec![Duration::from_millis(1); 5], connect: Duration::from_secs(5), silence: Duration::from_secs(5), report: Duration::ZERO, rename: Duration::from_secs(5) }
    }
    pub fn never() -> watch::Receiver<bool> { watch::channel(false).1 }
    /// What the download came to and what it reported on the way.
    async fn run(download: &Download) -> (Result<(), Stop>, Vec<Step>) {
        let steps = Mutex::new(Vec::new());
        let result = download.run(never(), |step| steps.lock().unwrap().push(step)).await;
        (result, steps.into_inner().unwrap())
    }
    fn range(from: u64) -> Option<String> { Some(format!("bytes={from}-")) }

    #[test]
    fn the_model_of_the_button_is_the_one_the_design_names() {
        let model = small();
        assert_eq!((model.name.as_str(), model.total()), ("small", 486_212_372));
        assert_eq!(model.files.iter().map(|file| (file.name.as_str(), file.bytes, &file.sha256[..8])).collect::<Vec<_>>(), [
            ("config.json", 2_370, "b55496ac"), ("tokenizer.json", 2_203_239, "fb7b6319"),
            ("vocabulary.txt", 459_861, "34ce3fe1"), ("model.bin", 483_546_902, "3e305921")]);
        assert!(model.files.iter().all(|file| file.sha256.len() == 64));
        assert_eq!(model.sources, ["https://huggingface.co/Systran/faster-whisper-small/resolve/536b0662742c02347bc0e980a01041f333bce120"]);
        let timing = Timing::default();
        assert_eq!(timing.pauses.iter().map(Duration::as_secs).collect::<Vec<_>>(), [1, 2, 4, 8, 15]);
        assert_eq!((timing.connect.as_secs(), timing.silence.as_secs(), timing.report.as_millis(), timing.rename.as_secs()), (10, 30, 500, 10));
    }
    #[tokio::test]
    async fn the_whole_model_arrives_and_only_then_gets_its_name() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        let steps = Mutex::new(Vec::new());
        let result = download(&folder, &[&site]).run(never(), |step| {
            assert!(!folder.has("small"), "{step:?}");
            steps.lock().unwrap().push(step);
        }).await;
        assert_eq!(result, Ok(()));
        assert!(folder.is_ready());
        assert_eq!(site.ranges(), [None, None]);
        let steps = steps.into_inner().unwrap();
        assert_eq!(steps[0], Step::Loaded { saved: 0 });
        assert_eq!(steps[steps.len() - 2..], [Step::Loaded { saved: TOTAL }, Step::Checking]);
    }
    #[tokio::test]
    async fn a_broken_connection_goes_on_from_the_same_place() {
        let (folder, site) = (Folder::new(), Site::start(&[CutAfter(700)]).await);
        let (result, steps) = run(&download(&folder, &[&site])).await;
        assert_eq!(result, Ok(()));
        assert!(folder.is_ready());
        assert_eq!(site.ranges(), [None, range(700), None]);
        assert!(steps.contains(&Step::Retrying { saved: 700 }), "{steps:?}");
    }
    #[tokio::test]
    async fn a_silent_connection_is_broken_off() {
        let (folder, site) = (Folder::new(), Site::start(&[SilentAfter(700)]).await);
        let mut download = download(&folder, &[&site]);
        download.timing.silence = Duration::from_millis(300);
        assert_eq!(run(&download).await.0, Ok(()));
        assert_eq!(site.ranges()[1], range(700));
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn every_pass_asks_for_the_proxy_anew() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        let (folder, site) = (Folder::new(), Site::start(&[CutAfter(700), CutAfter(100)]).await);
        let mut download = download(&folder, &[&site]);
        download.client = Box::new(|| { ASKED.fetch_add(1, Ordering::Relaxed); reqwest::Client::builder() });
        assert_eq!(run(&download).await.0, Ok(()));
        assert_eq!(ASKED.load(Ordering::Relaxed), 3);
    }
    #[tokio::test]
    async fn a_site_that_cannot_go_on_starts_the_file_over() {
        let (folder, site) = (Folder::new(), Site::start(&[CutAfter(700), NoRange]).await);
        assert_eq!(run(&download(&folder, &[&site])).await.0, Ok(()));
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn a_wrong_sum_removes_the_file() {
        let (folder, site) = (Folder::new(), Site::start(&[OtherBytes]).await);
        let (result, steps) = run(&download(&folder, &[&site])).await;
        assert_eq!(result, Err(Stop::Failed(Failure::WrongSum)));
        assert_eq!(steps.last(), Some(&Step::Checking));
        assert_eq!((folder.has("small.part/config.json"), folder.has("small.part/model.bin"), folder.has("small")), (false, true, false));
        // The next press brings only the removed file.
        assert_eq!(run(&download(&folder, &[&site])).await.0, Ok(()));
        assert_eq!(site.ranges().len(), 3);
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn another_file_under_this_address_is_not_taken() {
        for moves in [&[OtherLength][..], &[CutAfter(700), OtherLength], &[CutAfter(700), Status(416)]] {
            let (folder, site) = (Folder::new(), Site::start(moves).await);
            let download = download(&folder, &[&site]);
            let had = if moves.len() > 1 { 700 } else { 0 };
            let expected = if matches!(moves.last(), Some(Status(_))) { Failure::Refused(416) } else { Failure::WrongSum };
            assert_eq!(run(&download).await.0, Err(Stop::Failed(expected)));
            assert_eq!((download.saved(), site.ranges().len()), (had, moves.len()), "what came before stays");
        }
    }
    #[tokio::test]
    async fn the_next_address_goes_on_where_the_first_stopped() {
        for (first_does, second_is_asked) in [(CutAfter(700), range(700)), (Status(403), None), (Status(503), None), (Drop, None)] {
            let (folder, first, second) = (Folder::new(), Site::start(&[first_does]).await, Site::start(&[]).await);
            let (result, steps) = run(&download(&folder, &[&first, &second])).await;
            assert_eq!(result, Ok(()));
            assert!(folder.is_ready());
            assert_eq!((first.ranges().len(), second.ranges()), (1, vec![second_is_asked, None]));
            assert!(!steps.iter().any(|step| matches!(step, Step::Retrying { .. })), "the next address is asked at once");
        }
    }
    #[tokio::test]
    async fn a_refusal_of_every_site_is_final() {
        for code in [401, 403, 404, 451] {
            let (folder, first, second) = (Folder::new(), Site::start(&[Status(500), Status(403)]).await, Site::start(&[Status(code), Status(code)]).await);
            // The first address may still come round, so there is one more pass. Then nobody gives the model.
            assert_eq!(run(&download(&folder, &[&first, &second])).await.0, Err(Stop::Failed(Failure::Refused(code))));
            assert_eq!((first.ranges().len(), second.ranges().len()), (2, 2));
        }
        let (folder, site) = (Folder::new(), Site::start(&[Status(403)]).await);
        assert_eq!(run(&download(&folder, &[&site])).await.0, Err(Stop::Failed(Failure::Refused(403))));
        assert_eq!(site.ranges().len(), 1);
    }
    #[tokio::test]
    async fn five_more_tries_without_a_byte_are_enough() {
        for (does, failure) in [(Drop, Failure::NoAnswer), (Status(503), Failure::Overloaded(503)), (Status(429), Failure::Overloaded(429)), (CutAfter(0), Failure::Broken)] {
            let (folder, site) = (Folder::new(), Site::start(&[does; 20]).await);
            assert_eq!(run(&download(&folder, &[&site])).await.0, Err(Stop::Failed(failure)));
            assert_eq!(site.ranges().len(), 6);
        }
    }
    #[tokio::test]
    async fn a_new_part_starts_the_count_anew() {
        let moves = [Drop, Drop, Drop, Drop, Drop, CutAfter(700), Drop, Drop, Drop, Drop];
        let (folder, site) = (Folder::new(), Site::start(&moves).await);
        assert_eq!(run(&download(&folder, &[&site])).await.0, Ok(()));
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn the_same_part_over_and_over_is_not_a_new_one() {
        // The site cannot go on from the middle, and the connection breaks at the same place each time.
        let (folder, site) = (Folder::new(), Site::start(&[NoRangeAndCutAfter(700); 20]).await);
        assert_eq!(run(&download(&folder, &[&site])).await.0, Err(Stop::Failed(Failure::Broken)));
        assert_eq!(site.ranges().len(), 6);
    }
    #[tokio::test]
    async fn cancelling_keeps_what_has_come() {
        let (folder, site) = (Folder::new(), Site::start(&[SilentAfter(700)]).await);
        let download = download(&folder, &[&site]);
        let (stop, cancel) = watch::channel(false);
        let (result, took) = tokio::join!(download.run(cancel, |_| {}), async {
            while download.saved() < 700 { tokio::time::sleep(Duration::from_millis(5)).await; }
            stop.send(true).unwrap();
            Instant::now()
        });
        assert_eq!(result, Err(Stop::Cancelled));
        assert!(took.elapsed() < Duration::from_secs(1));
        assert_eq!(download.saved(), 700);
        assert_eq!(run(&download).await.0, Ok(()));
        assert_eq!(site.ranges()[1], range(700));
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn a_pause_between_the_tries_is_cancelled_too() {
        let (folder, site) = (Folder::new(), Site::start(&[Drop; 20]).await);
        let mut download = download(&folder, &[&site]);
        download.timing.pauses = vec![Duration::from_secs(60); 5];
        let (stop, cancel) = watch::channel(false);
        let started = Instant::now();
        let result = download.run(cancel, |step| if matches!(step, Step::Retrying { .. }) { stop.send(true).unwrap(); }).await;
        assert_eq!(result, Err(Stop::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    #[tokio::test]
    async fn the_disk_is_asked_before_the_site() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        folder.put("small.part/config.json", &files()[0].1[..400]);
        let mut download = download(&folder, &[&site]);
        download.free_space = |_| Some(1000);
        match run(&download).await.0 {
            Err(Stop::Failed(Failure::NoSpace { missing, .. })) => assert_eq!(missing, TOTAL - 400 + 200_000_000 - 1000),
            other => panic!("{other:?}"),
        }
        assert_eq!(site.ranges().len(), 0);
        download.free_space = |_| Some(TOTAL - 400 + 200_000_000);
        // Something else will need room after this download.
        download.also = 5;
        assert!(matches!(run(&download).await.0, Err(Stop::Failed(Failure::NoSpace { missing: 5, .. }))));
        assert_eq!(site.ranges().len(), 0);
        download.also = 0;
        assert_eq!(run(&download).await.0, Ok(()));
    }
    #[test]
    fn a_disk_that_fills_up_meanwhile_is_told_as_such() {
        let folder = Folder::new();
        let mut download = download(&folder, &[]);
        let failure = |download: &Download, kind: ErrorKind| download.not_written(&kind.into());
        assert!(matches!(failure(&download, ErrorKind::StorageFull), Failure::NoSpace { missing, .. } if missing == TOTAL + 200_000_000));
        download.free_space = |_| Some(200_000_000);
        assert!(matches!(failure(&download, ErrorKind::StorageFull), Failure::NoSpace { missing: TOTAL, .. }));
        for kind in [ErrorKind::PermissionDenied, ErrorKind::NotFound, ErrorKind::Other] {
            assert_eq!(failure(&download, kind), Failure::NotWritten(folder.models()));
        }
    }
    #[tokio::test]
    async fn a_folder_that_cannot_be_made_is_named() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        // A file stands where the folder of the models should be.
        fs::create_dir_all(folder.0.join("whisper")).unwrap();
        fs::write(folder.models(), "").unwrap();
        assert_eq!(run(&download(&folder, &[&site])).await.0, Err(Stop::Failed(Failure::NotWritten(folder.models()))));
        assert_eq!(site.ranges().len(), 0);
    }
    #[tokio::test]
    async fn files_that_are_all_here_are_only_checked() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        for (name, bytes) in files() { folder.put(&format!("small.part/{name}"), &bytes); }
        let mut download = download(&folder, &[&site]);
        // The files are here already: the disk has nothing more to take.
        download.free_space = |_| Some(0);
        assert_eq!(download.saved(), TOTAL);
        assert_eq!(run(&download).await, (Ok(()), vec![Step::Loaded { saved: TOTAL }, Step::Checking]));
        assert_eq!(site.ranges().len(), 0);
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn a_part_longer_than_its_file_is_dropped() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        folder.put("small.part/config.json", &[7; 1001]);
        let download = download(&folder, &[&site]);
        assert_eq!(download.saved(), 0);
        assert_eq!(run(&download).await.0, Ok(()));
        assert_eq!(site.ranges(), [None, None]);
        assert!(folder.is_ready());
    }
    #[tokio::test]
    async fn a_torn_folder_under_the_name_of_the_model_is_replaced() {
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        folder.put("small/config.json", b"torn");
        folder.put("small/old.txt", b"old");
        assert_eq!(run(&download(&folder, &[&site])).await.0, Ok(()));
        assert!(folder.is_ready() && !folder.has("small/old.txt"));
    }
    #[test]
    fn the_ready_model_goes_before_it_is_downloaded_anew() {
        let folder = Folder::new();
        folder.put("small/model.bin", b"torn");
        folder.put("medium/model.bin", b"another");
        let download = download(&folder, &[]);
        download.remove().unwrap();
        download.remove().unwrap();
        assert!(!folder.has("small") && folder.has("medium/model.bin"));
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn an_antivirus_that_holds_a_file_only_delays_the_name() {
        use std::os::windows::fs::OpenOptionsExt;
        let (folder, site) = (Folder::new(), Site::start(&[]).await);
        for (name, bytes) in files() { folder.put(&format!("small.part/{name}"), &bytes); }
        // Others may read the file, but not rename or delete it.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(folder.models().join("small.part/model.bin")).unwrap();
        let release = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); drop(held); });
        let started = Instant::now();
        let mut download = download(&folder, &[&site]);
        assert_eq!(run(&download).await.0, Ok(()));
        assert!(started.elapsed() >= Duration::from_millis(250) && folder.is_ready());
        release.join().unwrap();
        // One that never lets go is told.
        fs::rename(folder.models().join("small"), folder.models().join("small.part")).unwrap();
        let _held = fs::OpenOptions::new().read(true).share_mode(1).open(folder.models().join("small.part/model.bin")).unwrap();
        download.timing.rename = Duration::from_millis(200);
        assert_eq!(run(&download).await.0, Err(Stop::Failed(Failure::NotWritten(folder.models()))));
        assert_eq!(download.saved(), TOTAL, "nothing is to be downloaded again");
    }
    #[test]
    fn every_failure_is_told_as_in_the_design() {
        let cases = [
            (Failure::NoAnswer, "Сайт с моделью не отвечает. Проверь интернет. Если другие сайты открываются, включи или выключи VPN."),
            (Failure::Broken, "Связь прервалась."),
            (Failure::Refused(403), "Сайт с моделью отказал (код 403). Так бывает, когда он закрыт в твоей стране или сети. Попробуй через VPN."),
            (Failure::Overloaded(503), "Сайт с моделью сейчас не справляется (код 503). Попробуй через несколько минут."),
            (Failure::Certificate, "Не удалось проверить защищённое соединение с сайтом. Проверь дату на компьютере. Иногда мешает антивирус, который проверяет трафик."),
            (Failure::NoSpace { disk: Some('C'), missing: 299_000_001 }, "На диске C: не хватает места: освободи ещё 300 МБ."),
            (Failure::NoSpace { disk: None, missing: 300_000_000 }, "На диске не хватает места: освободи ещё 300 МБ."),
            (Failure::NotWritten(PathBuf::from("D:/models")), "Windows не дала записать модель в папку D:/models."),
            (Failure::WrongSum, "Файл скачался с ошибкой, я его удалил. Нажми \"Повторить\", чтобы скачать его снова."),
        ];
        for (failure, text) in cases { assert_eq!(failure.text(), text); }
    }
    #[cfg(windows)]
    #[test]
    fn the_disk_is_named_by_its_letter() {
        for (folder, disk) in [(r"d:\models", Some('D')), (r"\\?\C:\models", Some('C')), (r"\\server\share\models", None), ("models", None)] {
            assert_eq!(disk_of(Path::new(folder)), disk, "{folder}");
        }
    }
    #[test]
    fn a_second_press_changes_nothing() {
        let gate = DownloadGate::default();
        assert!(!gate.running());
        let cancel = gate.begin().unwrap();
        assert!(gate.running() && gate.begin().is_none() && !*cancel.borrow());
        gate.cancel();
        assert!(*cancel.borrow());
        assert!(!gate.end() && !gate.running() && gate.begin().is_some());
    }
    #[test]
    fn settings_saved_during_the_download_wait_for_its_end() {
        let gate = DownloadGate::default();
        assert!(!gate.settings_changed(), "без загрузки распознавание запускается сразу");
        let _cancel = gate.begin();
        assert!(gate.settings_changed() && gate.end());
        // The next download knows nothing of it.
        let _cancel = gate.begin();
        assert!(!gate.end());
        gate.cancel();
        assert!(!gate.running(), "there is nothing to cancel, and nothing begins");
    }
    #[test]
    fn every_step_has_its_card() {
        assert_eq!(card_of(&Step::Loaded { saved: 4 }, 10), Card::Downloading { saved: 4, total: 10, retrying: false });
        assert_eq!(card_of(&Step::Retrying { saved: 4 }, 10), Card::Downloading { saved: 4, total: 10, retrying: true });
        assert_eq!(card_of(&Step::Checking, 10), Card::Checking);
    }
    #[test]
    fn the_card_after_the_download() {
        let offer = Card::Offer { unopened: Some("medium".into()), saved: 0, total: 10 };
        let broken = Card::StartFailed { reason: "Файлы модели повреждены.".into(), remedy: Some(Remedy::DownloadAgain) };
        assert_eq!(after(&Ok(()), false, 10, 10, &offer), (Card::Starting, true));
        assert_eq!(after(&Err(Stop::Cancelled), false, 4, 10, &offer), (Card::Offer { unopened: Some("medium".into()), saved: 4, total: 10 }, false));
        assert_eq!(after(&Err(Stop::Cancelled), false, 4, 10, &broken), (Card::Offer { unopened: None, saved: 4, total: 10 }, false));
        assert_eq!(after(&Err(Stop::Failed(Failure::Broken)), false, 4, 10, &offer),
            (Card::DownloadFailed { reason: "Связь прервалась.".into(), saved: 4, total: 10 }, false));
        for stop in [Stop::Cancelled, Stop::Failed(Failure::Broken)] { assert_eq!(after(&Err(stop), true, 4, 10, &offer), (Card::Starting, true)); }
    }
    #[test]
    fn a_bad_certificate_is_recognised_inside_the_error() {
        let bad = || rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        let wrapped = |error: rustls::Error| std::io::Error::other(std::io::Error::new(ErrorKind::InvalidData, error));
        assert!(bad_certificate(&bad()) && bad_certificate(&wrapped(bad())));
        assert!(!bad_certificate(&wrapped(rustls::Error::HandshakeNotComplete)) && !bad_certificate(&std::io::Error::from(ErrorKind::TimedOut)));
    }
    #[test]
    fn the_journal_gets_the_site_without_the_address() {
        assert_eq!(site(Some(&"https://cdn.example/x?key=secret".parse().unwrap())), "cdn.example");
        assert_eq!(site(None), "нет");
    }
    #[tokio::test]
    async fn the_journal_gets_the_reason_without_the_address() {
        let error = reqwest::Client::new().get("http://127.0.0.1:1/x?key=secret").send().await.unwrap_err();
        let words = reason(error);
        assert!(words.contains("connect") && !words.contains("secret") && !words.contains("127.0.0.1:1/"), "{words}");
    }
}
