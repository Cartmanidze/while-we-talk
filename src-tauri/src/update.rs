//! The update of the app itself: what is known of a newer version, what the window says of it and what its buttons do.
//! The installer comes only after a press, and it starts when the app is gone: `Backend::install_update`.

use crate::journal::{self, Part};
use crate::model_download::{disk_of, patiently, remove_folder, sum_of, Download, DownloadGate, Failure, Model, Step, Stop};
use crate::release::{Release, Site};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, fs, io, path::{Path, PathBuf}, sync::Mutex, time::Duration};
use tokio::sync::watch;

/// In the folder of the update: the signed file of the version the person has asked for.
const SIGNED: &str = "update.json";
/// And the mark that its installer was started. The installer takes it away with its last step: installer-hooks.nsh.
const STARTED: &str = "started";
/// And the mark that the app was opened while the installer worked. The installer opens it when it is done.
const OPENED: &str = "opened";
/// And the mark that the installer has given up. It may still be there itself, but it changes nothing any more.
const FAILED: &str = "failed";
/// How long to wait before the next question about a newer version, and after one that got no answer.
const AGAIN: Duration = Duration::from_secs(6 * 60 * 60);
const AFTER_FAILURE: Duration = Duration::from_secs(30 * 60);
/// The installer first unpacks all it has into one temporary file, about four times as big as it is itself. Windows keeps that
/// file in the memory while there is enough of it, and on the disk otherwise. One more is for what else comes meanwhile: a disk
/// that fills up in the middle leaves the app without half of its files.
const UNPACKED: u64 = 5;

/// How far it is with a newer version.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Stage {
    /// Nothing is known, and nobody has asked.
    #[default]
    Quiet,
    Checking, Latest, CheckFailed { reason: String },
    /// From here on there is a newer version.
    Offer, Downloading { saved: u64, retrying: bool }, Verifying, DownloadFailed { reason: String },
    /// It is installed when the app closes.
    Ready,
    /// Its installer is here and has not done its work. `reason`: empty when the app knows none.
    NotInstalled { reason: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Newer { pub version: String, pub bytes: u64 }

/// What the settings show, and from `Offer` on the main window too.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub stage: Stage,
    #[serde(flatten)]
    pub newer: Option<Newer>,
    /// This copy does not replace itself: the button opens the page of the release.
    pub by_hand: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action { Check, Install, Cancel, Restart, News }

/// What a press leaves to the app.
pub enum Next { Nothing, Check, Download(watch::Receiver<bool>), Restart, Open(String) }

/// A newer version and its signed file.
struct Found { file: Vec<u8>, release: Release }
#[derive(Default)]
struct Known { stage: Stage, found: Option<Found> }

pub struct Updates {
    current: Version,
    site: Site,
    /// Where the installer lands. None: this copy does not replace itself.
    folder: Option<PathBuf>,
    /// Free bytes on the disk of a folder. None: unknown.
    free_space: fn(&Path) -> Option<u64>,
    known: Mutex<Known>,
    downloads: DownloadGate,
    /// Whoever holds it changes the folder.
    order: tokio::sync::Mutex<()>,
}

impl Updates {
    pub fn open(current: Version, site: Site, folder: Option<PathBuf>, free_space: fn(&Path) -> Option<u64>) -> Self {
        let known = folder.as_deref().and_then(|folder| left(&current, &site, folder, free_space)).unwrap_or_default();
        Self { current, site, folder, free_space, known: Mutex::new(known), downloads: DownloadGate::default(), order: tokio::sync::Mutex::default() }
    }

    pub fn view(&self) -> View {
        let known = self.known.lock().unwrap();
        let newer = known.found.as_ref().map(|Found { release, .. }| Newer { version: release.version.to_string(), bytes: release.setup.bytes });
        View { stage: known.stage.clone(), newer, by_hand: self.folder.is_none() }
    }

    /// The person presses a button. `occupied`: a talk or an answer goes on, so the app must not close now.
    pub fn press(&self, action: Action, occupied: bool) -> Next {
        let mut known = self.known.lock().unwrap();
        let page = |known: &Known| Next::Open(self.site.page(known.found.as_ref().map_or(&self.current, |found| &found.release.version)));
        match (action, &known.stage) {
            (Action::News, _) => page(&known),
            (Action::Check, Stage::Quiet | Stage::Latest | Stage::CheckFailed { .. }) => {
                known.stage = Stage::Checking;
                Next::Check
            }
            (Action::Install, Stage::Offer | Stage::DownloadFailed { .. }) => {
                let (Some(folder), Some(found)) = (&self.folder, &known.found) else { return page(&known); };
                // None: the last bytes of the one before are still being written.
                let Some(cancel) = self.downloads.begin() else { return Next::Nothing; };
                known.stage = Stage::Downloading { saved: self.site.model(&found.release).saved(folder), retrying: false };
                Next::Download(cancel)
            }
            // Its installer is here: it gets another try, if it can.
            (Action::Install, Stage::NotInstalled { .. }) => {
                let full = known.found.as_ref().and_then(|found| no_room(&found.release, self.free_space));
                known.stage = full.map_or(Stage::Ready, |reason| Stage::NotInstalled { reason });
                Next::Nothing
            }
            (Action::Cancel, Stage::Downloading { .. }) => { self.downloads.cancel(); Next::Nothing }
            (Action::Restart, Stage::Ready) if !occupied => Next::Restart,
            _ => Next::Nothing,
        }
    }

    /// What is on its way is brought and installed first. The version after it is the business of the next start.
    fn may_check(&self) -> bool {
        let known = self.known.lock().unwrap();
        known.stage != Stage::Checking && !known.stage.is_under_way()
    }

    /// Asks for the newest version. `asked`: the person waits for the answer. Returns how long to wait with the next question.
    pub async fn check(&self, asked: bool, client: reqwest::ClientBuilder) -> Duration {
        if !asked && !self.may_check() { return AGAIN; }
        let answer = self.site.ask(client).await;
        let outcome = match &answer { Ok((_, release)) => release.version.to_string(), Err(trouble) => format!("{trouble:?}") };
        journal::write(Part::App, "проверка обновления", &[("последняя", outcome)]);
        let pause = if answer.is_ok() { AGAIN } else { AFTER_FAILURE };
        {
            let mut known = self.known.lock().unwrap();
            // The button may have been pressed after the question.
            if known.stage.is_under_way() { return pause; }
            match answer {
                // The same one again is no news: why it did not come or did not work stays on the screen.
                Ok((_, release)) if known.found.as_ref().is_some_and(|found| found.release == release) => {}
                Ok((file, release)) if release.version > self.current => *known = Known { stage: Stage::Offer, found: Some(Found { file, release }) },
                Ok(_) => {
                    let told = asked || matches!(known.stage, Stage::Checking | Stage::Latest | Stage::CheckFailed { .. });
                    *known = Known { stage: if told { Stage::Latest } else { Stage::Quiet }, found: None };
                }
                Err(trouble) if asked && known.stage == Stage::Checking => known.stage = Stage::CheckFailed { reason: trouble.text() },
                Err(_) => {}
            }
        }
        self.clean().await;
        pause
    }

    /// Brings the installer, once `press` has said so. `of`: a download as the app does it. `changed`: there is something new to show.
    pub async fn download(&self, cancel: watch::Receiver<bool>, of: fn(PathBuf, Model) -> Download, changed: impl Fn()) {
        let result = self.bring(cancel, of, &changed).await;
        self.downloads.end();
        self.put(match result {
            Ok(()) => Stage::Ready,
            Err(Stop::Cancelled) => Stage::Offer,
            Err(Stop::Failed(failure)) => Stage::DownloadFailed { reason: reason(&failure) },
        });
        changed();
    }

    async fn bring(&self, cancel: watch::Receiver<bool>, of: fn(PathBuf, Model) -> Download, changed: &impl Fn()) -> Result<(), Stop> {
        let found = self.known.lock().unwrap().found.as_ref().map(|found| (found.file.clone(), self.site.model(&found.release)));
        let (Some(folder), Some((file, model))) = (self.folder.clone(), found) else { return Err(Stop::Cancelled); };
        let also = UNPACKED * model.total();
        let download = Download { part: Part::App, what: "обновление", also, ..of(folder.clone(), model) };
        let _order = self.order.lock().await;
        patiently(download.timing.rename, || prepare(&folder, &file)).await
            .map_err(|error| download.trouble(download.not_written(&error), None, error.to_string()))?;
        download.run(cancel, |step| {
            self.put(match step {
                Step::Loaded { saved } => Stage::Downloading { saved, retrying: false },
                Step::Retrying { saved } => Stage::Downloading { saved, retrying: true },
                Step::Checking => Stage::Verifying,
            });
            changed();
        }).await
    }

    fn put(&self, stage: Stage) { self.known.lock().unwrap().stage = stage; }

    /// The app closes: a download goes on after the next start.
    pub fn stop(&self) { self.downloads.cancel(); }

    /// The installer, if it is here, is the very one that was signed and has room to unpack. If not, the window says why. Reads the
    /// whole file.
    pub fn whole_installer(&self) -> Option<PathBuf> {
        let folder = self.folder.as_deref()?;
        let release = {
            let known = self.known.lock().unwrap();
            if known.stage != Stage::Ready { return None; }
            known.found.as_ref()?.release.clone()
        };
        let ready = self.site.model(&release).ready(folder);
        let file = ready.join(&release.setup.name);
        let (stage, raw) = match sum_of(&file) {
            Ok(sum) if sum == release.setup.sha256 => match no_room(&release, self.free_space) {
                None => return Some(file),
                Some(reason) => (Stage::NotInstalled { reason }, String::new()),
            },
            // Somebody holds it, an antivirus for example.
            Err(error) if error.kind() != io::ErrorKind::NotFound => (Stage::NotInstalled { reason: "Windows не дала прочитать файл обновления.".into() }, error.to_string()),
            other => {
                let _ = remove_folder(&ready);
                (Stage::DownloadFailed { reason: Failure::WrongSum.text() }, other.unwrap_or_else(|error| error.to_string()))
            }
        };
        journal::write(Part::App, "обновление не ставится", &[("причина", format!("{stage:?}")), (journal::RAW, raw)]);
        self.put(stage);
        None
    }

    /// The installer to start now that the app is gone. `waits`: Windows shuts down, and whatever starts now is cut short. It is
    /// marked as started: without the mark one that does not work would start again at every closing.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn installer(&self, waits: impl Fn() -> bool) -> Option<PathBuf> {
        let folder = self.folder.as_deref()?;
        if self.view().stage != Stage::Ready { return None; }
        let file = if waits() { None } else { Some(self.whole_installer()?) };
        // Asked again: the file is big, and Windows may have begun to shut down while it was read.
        let Some(file) = file.filter(|_| !waits()) else {
            journal::write(Part::App, "обновление ждёт следующего закрытия", &[]);
            return None;
        };
        for mark in [OPENED, FAILED] { let _ = fs::remove_file(folder.join(mark)); }
        fs::write(folder.join(STARTED), "").is_ok().then_some(file)
    }

    /// Takes the folder away when nothing in it is of use: after an update, or when its version is offered no more.
    pub async fn clean(&self) {
        let Some(folder) = &self.folder else { return; };
        let needed = || self.known.lock().unwrap().found.is_some();
        if needed() || !folder.exists() { return; }
        let _order = self.order.lock().await;
        if needed() { return; }
        // The installer that has opened this app may still be ending.
        if let Err(error) = patiently(Duration::from_secs(10), || remove_folder(folder)).await {
            journal::write(Part::App, "папка обновления осталась", &[(journal::RAW, error.to_string())]);
        }
    }
}

/// The folder for the installer of a newer version. `program`: this app, `data`: where it keeps its big files. None: this copy
/// does not replace itself. Only one that the installer has laid down does: it has its uninstaller beside it, and may change it.
/// Where only an administrator may, every update would fail.
pub fn folder_for(program: &Path, data: &Path) -> Option<PathBuf> {
    let may_change = || match fs::OpenOptions::new().write(true).open(program.with_file_name("uninstall.exe")) {
        Ok(_) => true,
        // Somebody holds it for a moment.
        Err(error) => !matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied),
    };
    (cfg!(windows) && may_change()).then(|| data.join("update"))
}

/// The installer as the closing app starts it: a window with a bar and no questions (`/P`), over the version that is there
/// (`/UPDATE`), into the folder of this very copy (`/D`). `/NCRC`: it does not compare its own sum, which was compared just now;
/// on a slow computer it would do so in a window that the others in a call see. `reopens`: it opens the app in the end.
#[cfg(windows)]
pub fn installation(installer: &Path, program: &Path, reopens: bool) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(installer);
    command.args(["/P", "/UPDATE", "/NCRC"]);
    if reopens { command.arg("/R"); }
    // It takes the rest of the line as the folder: so this one comes last, and without quotes.
    let mut folder = std::ffi::OsString::from("/D=");
    folder.push(program.parent().unwrap_or(program));
    command.raw_arg(folder);
    command
}

/// The installer of an update is changing the files of the app right now. It has been told that the app was opened, and it
/// opens the app when it is done: this one has to go. The person sees the window of the installer instead.
#[cfg(windows)]
pub fn installer_opens_the_app(site: &Site, folder: &Path) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let Some(release) = fs::read(folder.join(SIGNED)).ok().and_then(|file| site.read(&file).ok()) else { return false; };
    let program = site.model(&release).ready(folder).join(&release.setup.name);
    // Windows lets nobody write to the program of a running process.
    let runs = || fs::OpenOptions::new().write(true).open(&program).is_err_and(|error| error.raw_os_error() == Some(ERROR_SHARING_VIOLATION));
    let works = folder.join(STARTED).exists() && !folder.join(FAILED).exists() && runs();
    if !works || fs::write(folder.join(OPENED), "").is_err() { return false; }
    show(&release.setup.name);
    true
}

/// Brings the window of the program with this file name to the front. It has no button in the taskbar, and it may be waiting for
/// an answer behind the others.
#[cfg(windows)]
fn show(program: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindowAsync, SW_RESTORE};
    let Some(window) = window_of(program) else { return; };
    unsafe {
        if IsIconic(window).as_bool() { let _ = ShowWindowAsync(window, SW_RESTORE); }
        let _ = SetForegroundWindow(window);
    }
}

/// The topmost window of the program with this file name. When the program asks something, that is the question.
#[cfg(windows)]
fn window_of(program: &str) -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::{BOOL, PWSTR};
    use windows::Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    struct Search<'a> { program: &'a str, window: Option<HWND> }
    fn program_of(window: HWND) -> Option<PathBuf> {
        let (mut id, mut path, mut length) = (0, [0u16; 1024], 1024);
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut id));
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
            let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
            let _ = CloseHandle(process);
            named.ok()?;
        }
        Some(String::from_utf16_lossy(&path[..length as usize]).into())
    }
    /// Windows calls it for every window, from the topmost down, until it says no.
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let found = unsafe { IsWindowVisible(window) }.as_bool() && program_of(window).is_some_and(|path| path.file_name() == Some(search.program.as_ref()));
        if found { search.window = Some(window); }
        (!found).into()
    }
    let mut search = Search { program, window: None };
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.window
}

/// Windows shuts down or the person signs out: whatever starts now is cut short.
#[cfg(windows)]
pub fn windows_ends() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

impl Stage {
    /// It comes or waits for the app to close.
    fn is_under_way(&self) -> bool { matches!(self, Self::Downloading { .. } | Self::Verifying | Self::Ready) }
}

/// What an earlier start of the app has left in the folder. None: nothing of use.
fn left(current: &Version, site: &Site, folder: &Path, free_space: fn(&Path) -> Option<u64>) -> Option<Known> {
    let file = fs::read(folder.join(SIGNED)).ok()?;
    let release = site.read(&file).ok()?;
    let started = folder.join(STARTED).exists();
    let tell = |event| journal::write(Part::App, event, &[("версия", release.version.to_string())]);
    match release.version.cmp(current) {
        Ordering::Less => return None,
        Ordering::Equal if !started => { tell("обновление поставлено"); return None; }
        // Also when this is the new version already: the program is one of the first files the installer puts in its place, and it was
        // cut short after that.
        _ if started => tell("обновление не поставилось"),
        _ => {}
    }
    let stage = if !site.model(&release).is_whole(folder) { Stage::Offer }
        else if let Some(reason) = no_room(&release, free_space) { Stage::NotInstalled { reason } }
        else if started { Stage::NotInstalled { reason: String::new() } }
        else { Stage::Ready };
    Some(Known { stage, found: Some(Found { file, release }) })
}

/// Why the installer of this release would stop half-way: the disk has no room for what it unpacks.
fn no_room(release: &Release, free_space: fn(&Path) -> Option<u64>) -> Option<String> {
    let (folder, needed) = (std::env::temp_dir(), UNPACKED * release.setup.bytes);
    let free = free_space(&folder).filter(|free| *free < needed)?;
    Some(Failure::NoSpace { disk: disk_of(&folder), missing: needed - free }.text())
}

/// Makes the folder ready for the version of this file. What is left of another one goes.
fn prepare(folder: &Path, file: &[u8]) -> io::Result<()> {
    let signed = folder.join(SIGNED);
    if fs::read(&signed).ok().as_deref() != Some(file) { remove_folder(folder)?; }
    fs::create_dir_all(folder)?;
    fs::write(signed, file)
}

/// Why the installer did not come. The words of the downloader itself are about a model.
fn reason(failure: &Failure) -> String {
    match failure {
        Failure::NoAnswer => "GitHub не отвечает. Проверь интернет. Если другие сайты открываются, включи или выключи VPN.".into(),
        Failure::Refused(404) => "Этой версии на GitHub уже нет. Приложение само проверит, не вышла ли другая.".into(),
        Failure::Refused(code) => format!("GitHub отказал (код {code}). Так бывает, когда он закрыт в твоей стране или сети. Попробуй через VPN."),
        Failure::Overloaded(code) => format!("GitHub сейчас не справляется (код {code}). Попробуй через несколько минут."),
        Failure::NotWritten(folder) => format!("Windows не дала записать обновление в папку {}.", folder.display()),
        other => other.text(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_download::tests::{quick, Move, Site as Server};
    use crate::release::{tests::{key, signed}, Trouble};
    use sha2::{Digest, Sha256};
    use std::{cell::Cell, sync::atomic::{AtomicU64, Ordering::Relaxed}};

    const SETUP: &str = "setup.exe";
    fn setup() -> Vec<u8> { (0..5000u32).map(|n| (n % 241) as u8).collect() }
    /// What `setup()` needs on the disk when it is started.
    const ROOM: u64 = 25_000;
    /// `update.json` of this version, whose installer is `setup()`.
    fn file(version: &str) -> Vec<u8> {
        signed(&format!(r#"{{"version":"{version}","setup":{{"name":"{SETUP}","bytes":5000,"sha256":"{:x}"}}}}"#, Sha256::digest(setup())))
    }

    /// A computer with the app on it. The name of the user has a space and Russian letters.
    struct Computer { user: PathBuf, github: Server }
    impl Computer {
        /// The newest release on GitHub is `version`.
        async fn with(version: &str) -> Self {
            let user = std::env::temp_dir().join(format!("Анна Тест {:032x}", rand::random::<u128>()));
            Self { user, github: Server::with(vec![("update.json", file(version)), (SETUP, setup())], &[]).await }
        }
        fn folder(&self) -> PathBuf { self.user.join("update") }
        fn site(&self) -> Site { Site::new(&self.github.address, &key()) }
        /// The app of this version starts.
        fn start(&self, version: &str) -> Updates { self.start_with(version, |_| None) }
        fn start_with(&self, version: &str, free_space: fn(&Path) -> Option<u64>) -> Updates { Updates::open(version.parse().unwrap(), self.site(), Some(self.folder()), free_space) }
        /// The app of 0.15.0 starts and learns of the newest version.
        async fn informed(&self) -> Updates {
            let updates = self.start("0.15.0");
            assert_eq!(ask(&updates, false).await, AGAIN);
            updates
        }
        /// And has brought its installer.
        async fn ready(&self) -> Updates {
            let updates = self.informed().await;
            install(&updates).await;
            assert_eq!(updates.view().stage, Stage::Ready);
            updates
        }
        fn put(&self, path: &str, bytes: &[u8]) {
            let path = self.folder().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        fn has(&self, path: &str) -> bool { self.folder().join(path).exists() }
        /// The last step of the installer.
        fn installed(&self) { fs::remove_file(self.folder().join(STARTED)).unwrap(); }
    }
    impl Drop for Computer { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.user); } }

    fn as_in_tests(folder: PathBuf, model: Model) -> Download {
        Download { folder, model, client: Box::new(reqwest::Client::builder), free_space: |_| None, timing: quick(), also: 0, part: Part::App, what: "тест" }
    }
    /// The person presses the button, and the download goes to its end.
    async fn install(updates: &Updates) {
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        updates.download(cancel, as_in_tests, || {}).await;
    }
    /// The person closes the app, and it is gone.
    fn close(updates: &Updates) -> Option<PathBuf> { updates.installer(|| false) }
    async fn ask(updates: &Updates, asked: bool) -> Duration { updates.check(asked, reqwest::Client::builder()).await }
    fn stage(updates: &Updates) -> Stage { updates.view().stage }
    fn version(updates: &Updates) -> Option<String> { updates.view().newer.map(|newer| newer.version) }
    fn nothing(next: Next) -> bool { matches!(next, Next::Nothing) }
    /// Nobody knows why.
    fn not_installed() -> Stage { Stage::NotInstalled { reason: String::new() } }

    #[tokio::test]
    async fn only_a_newer_version_is_offered() {
        let computer = Computer::with("0.16.0").await;
        assert_eq!(computer.start("0.15.0").view(), View::default(), "before the first answer the window is silent");
        let updates = computer.informed().await;
        assert_eq!(updates.view(), View { stage: Stage::Offer, newer: Some(Newer { version: "0.16.0".into(), bytes: 5000 }), by_hand: false });
        assert!(!computer.folder().exists(), "nothing comes without a press");
        for (current, newer) in [("0.16.0", false), ("0.16.1", false), ("0.9.9", true), ("0.16.0-beta.1", true)] {
            let updates = computer.start(current);
            assert_eq!(ask(&updates, false).await, AGAIN);
            assert_eq!(stage(&updates), if newer { Stage::Offer } else { Stage::Quiet }, "{current}");
        }
    }
    #[tokio::test]
    async fn the_person_is_told_only_what_was_asked_for() {
        let computer = Computer::with("0.15.0").await;
        let updates = computer.start("0.15.0");
        computer.github.next(&[Move::Status(500)]);
        assert_eq!(ask(&updates, false).await, AFTER_FAILURE);
        assert_eq!(stage(&updates), Stage::Quiet, "nobody asked");

        computer.github.next(&[Move::Status(500)]);
        assert!(matches!(updates.press(Action::Check, false), Next::Check));
        assert_eq!(stage(&updates), Stage::Checking);
        assert!(nothing(updates.press(Action::Check, false)) && !updates.may_check(), "one question at a time");
        assert_eq!(ask(&updates, true).await, AFTER_FAILURE);
        assert_eq!(stage(&updates), Stage::CheckFailed { reason: Trouble::Refused(500).text() });

        assert!(updates.may_check() && matches!(updates.press(Action::Check, false), Next::Check));
        ask(&updates, true).await;
        assert_eq!(stage(&updates), Stage::Latest);
        ask(&updates, false).await;
        assert_eq!(stage(&updates), Stage::Latest, "still true");
    }
    #[tokio::test]
    async fn the_whole_way() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        // The connection breaks twice on the way.
        computer.github.next(&[Move::CutAfter(2000), Move::Drop]);
        let steps = Mutex::new(Vec::new());
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        assert_eq!(stage(&updates), Stage::Downloading { saved: 0, retrying: false }, "at once, before the first bytes");
        updates.download(cancel, as_in_tests, || steps.lock().unwrap().push(stage(&updates))).await;
        let steps = steps.into_inner().unwrap();
        assert!(steps.contains(&Stage::Downloading { saved: 2000, retrying: true }) && steps.contains(&Stage::Verifying), "{steps:?}");
        assert_eq!(steps.last(), Some(&Stage::Ready));

        // The app went down before it closed as it should: what is here stays.
        let updates = computer.start("0.15.0");
        assert_eq!((stage(&updates), version(&updates).as_deref()), (Stage::Ready, Some("0.16.0")));
        updates.clean().await;
        assert!(!computer.has(STARTED));
        assert_eq!(fs::read(close(&updates).unwrap()).unwrap(), setup());

        // The new version needs nothing of this any more.
        computer.installed();
        let updates = computer.start("0.16.0");
        assert_eq!(updates.view(), View::default());
        updates.clean().await;
        assert!(!computer.folder().exists());
    }
    #[tokio::test]
    async fn an_installer_that_did_not_work_waits_for_a_press() {
        let computer = Computer::with("0.16.0").await;
        assert!(close(&computer.ready().await).is_some());
        let updates = computer.start("0.15.0");
        assert_eq!((stage(&updates), version(&updates).as_deref()), (not_installed(), Some("0.16.0")));
        assert!(close(&updates).is_none(), "not again and again at every closing");
        assert!(updates.may_check());
        ask(&updates, false).await;
        assert_eq!(stage(&updates), not_installed(), "the same version is no news");
        assert!(nothing(updates.press(Action::Install, false)));
        assert_eq!(stage(&updates), Stage::Ready);
        assert!(close(&updates).is_some());
    }
    #[tokio::test]
    async fn an_installation_that_was_cut_short_is_made_again() {
        let computer = Computer::with("0.16.0").await;
        assert!(close(&computer.ready().await).is_some());
        // The power went off: the program is the new one already, and half of its other files are not there.
        let updates = computer.start("0.16.0");
        assert_eq!((stage(&updates), version(&updates).as_deref()), (not_installed(), Some("0.16.0")));
        ask(&updates, false).await;
        updates.clean().await;
        assert_eq!(stage(&updates), not_installed());
        assert!(nothing(updates.press(Action::Install, false)));
        // Closed by Windows: the installer was not started this time, and there is still something to mend.
        let updates = computer.start("0.16.0");
        assert_eq!(stage(&updates), not_installed());
        updates.press(Action::Install, false);
        assert!(close(&updates).is_some());
        computer.installed();
        assert_eq!(computer.start("0.16.0").view(), View::default());
        // A newer version that came by hand has mended everything.
        computer.put(STARTED, b"");
        assert_eq!(computer.start("0.17.0").view(), View::default());
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn the_app_that_is_opened_during_an_update_waits_for_its_end() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let computer = Computer::with("0.16.0").await;
        let opens = || installer_opens_the_app(&computer.site(), &computer.folder());
        assert!(!opens(), "there is no update");
        let updates = computer.ready().await;
        let program = updates.whole_installer().unwrap();
        // As Windows holds the program of a running process.
        let run = || fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&program).unwrap();
        let check = run();
        assert!(!opens(), "it is only being read");
        drop(check);
        for mark in [OPENED, FAILED] { computer.put(mark, b""); }
        close(&updates).unwrap();
        assert!(!computer.has(OPENED) && !computer.has(FAILED), "from an earlier time");
        assert!(!opens() && !computer.has(OPENED), "the installer did not start or has ended");
        let running = run();
        assert!(opens() && computer.has(OPENED));
        // Somebody holds a file, and the person has given up. Now the installer opens the app and is still there itself.
        computer.put(FAILED, b"");
        assert!(!opens());
        assert_eq!(stage(&computer.start("0.15.0")), not_installed());
        fs::remove_file(computer.folder().join(FAILED)).unwrap();
        computer.installed();
        assert!(!opens(), "it opens the app, and is still there itself");
        drop(running);
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Requires a Windows desktop; its own windows stand outside the screen"]
    fn a_question_of_the_installer_is_found_before_its_window() {
        use windows::{core::w, Win32::{Foundation::HWND, UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE}}};
        let own = std::env::current_exe().unwrap();
        let found = || window_of(own.file_name().unwrap().to_str().unwrap());
        let open = |owner: Option<HWND>| unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE, -31000, -31000, 16, 16, owner, None, None, None).unwrap()
        };
        assert_eq!(found(), None);
        let window = open(None);
        assert_eq!(found(), Some(window));
        let question = open(Some(window));
        assert_eq!(found(), Some(question));
        unsafe { DestroyWindow(question).unwrap(); }
        assert_eq!(found(), Some(window));
        unsafe { DestroyWindow(window).unwrap(); }
        assert_eq!((found(), window_of("нет такой.exe")), (None, None));
    }
    #[test]
    fn the_installer_knows_the_marks() {
        let hooks = include_str!("../windows/installer-hooks.nsh");
        for mark in [STARTED, OPENED] { assert!(hooks.contains(&format!(r#"Delete "$LOCALAPPDATA\${{BUNDLEID}}\update\{mark}""#)), "{mark}"); }
        assert!(hooks.contains(&format!(r#"FileOpen $R9 "$WwtUpdate\{FAILED}" w"#)) && hooks.contains(&format!(r#"${{FileExists}} "$WwtUpdate\{OPENED}""#)));
    }
    #[tokio::test]
    async fn a_download_goes_on_where_it_stopped() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.next(&[Move::SilentAfter(2000)]);
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        updates.download(cancel, as_in_tests, || {
            if matches!(stage(&updates), Stage::Downloading { saved: 2000, .. }) { updates.press(Action::Cancel, false); }
        }).await;
        assert_eq!(stage(&updates), Stage::Offer);
        assert!(close(&updates).is_none());

        let updates = computer.start("0.15.0");
        assert_eq!((stage(&updates), version(&updates).as_deref()), (Stage::Offer, Some("0.16.0")));
        updates.clean().await;
        install(&updates).await;
        assert_eq!(stage(&updates), Stage::Ready);
        assert_eq!(computer.github.ranges().last().unwrap().as_deref(), Some("bytes=2000-"));
        assert!(computer.github.paths().last().unwrap().ends_with("/download/v0.16.0/setup.exe"));
    }
    #[tokio::test]
    async fn a_press_before_the_download_began_cancels_it() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        assert!(nothing(updates.press(Action::Install, false)), "a second press starts nothing");
        updates.press(Action::Cancel, false);
        updates.download(cancel, as_in_tests, || {}).await;
        assert_eq!(stage(&updates), Stage::Offer);
        assert_eq!(computer.github.names(), ["update.json"]);
    }
    #[tokio::test]
    async fn a_download_that_failed_says_why() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.next(&[Move::Status(403)]);
        install(&updates).await;
        assert_eq!(stage(&updates), Stage::DownloadFailed { reason: reason(&Failure::Refused(403)) });
        ask(&updates, false).await;
        assert!(matches!(stage(&updates), Stage::DownloadFailed { .. }), "the reason stays until a press");
        install(&updates).await;
        assert_eq!(stage(&updates), Stage::Ready);
    }
    #[tokio::test]
    async fn a_file_that_is_torn_or_gone_is_never_started() {
        for torn in [true, false] {
            let computer = Computer::with("0.16.0").await;
            let updates = computer.ready().await;
            let installer = computer.folder().join("0.16.0").join(SETUP);
            if torn { fs::write(&installer, vec![0; 5000]).unwrap(); } else { fs::remove_file(&installer).unwrap(); }
            assert!(close(&updates).is_none());
            assert_eq!(stage(&updates), Stage::DownloadFailed { reason: Failure::WrongSum.text() });
            assert!(!installer.exists() && !computer.has(STARTED));
            let updates = computer.start("0.15.0");
            assert_eq!(stage(&updates), Stage::Offer);
            install(&updates).await;
            assert!(close(&updates).is_some());
        }
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn a_good_file_that_somebody_holds_stays() {
        use std::os::windows::fs::OpenOptionsExt;
        let computer = Computer::with("0.16.0").await;
        let updates = computer.ready().await;
        let installer = computer.folder().join("0.16.0").join(SETUP);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&installer).unwrap();
        assert!(close(&updates).is_none());
        drop(held);
        assert!(installer.exists() && !computer.has(STARTED));
        let Stage::NotInstalled { reason } = stage(&updates) else { panic!("{:?}", stage(&updates)) };
        assert!(reason.contains("прочитать"), "{reason}");
        updates.press(Action::Install, false);
        assert_eq!(close(&updates), Some(installer));
    }
    #[tokio::test]
    async fn an_installer_without_room_to_unpack_is_not_started() {
        static FREE: AtomicU64 = AtomicU64::new(0);
        let computer = Computer::with("0.16.0").await;
        computer.ready().await;
        let start = |free| { FREE.store(free, Relaxed); computer.start_with("0.15.0", |_| Some(FREE.load(Relaxed))) };
        let updates = start(ROOM);
        assert_eq!(stage(&updates), Stage::Ready);
        // The disk has filled up since.
        FREE.store(ROOM - 1, Relaxed);
        assert!(close(&updates).is_none() && !computer.has(STARTED));
        let Stage::NotInstalled { reason } = stage(&updates) else { panic!("{:?}", stage(&updates)) };
        assert!(reason.contains("не хватает места") && reason.contains("1 МБ"), "{reason}");
        // The next start says so too, and a press alone changes nothing.
        let updates = start(ROOM - 1);
        assert_eq!(stage(&updates), Stage::NotInstalled { reason: reason.clone() });
        assert!(nothing(updates.press(Action::Install, false)));
        assert_eq!(stage(&updates), Stage::NotInstalled { reason });
        FREE.store(ROOM, Relaxed);
        updates.press(Action::Install, false);
        assert_eq!(stage(&updates), Stage::Ready);
        assert!(close(&updates).is_some());
    }
    #[tokio::test]
    async fn the_download_leaves_room_for_the_installation() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        // The file itself, what it unpacks and the reserve of every download, less one byte.
        updates.download(cancel, |folder, model| Download { free_space: |_| Some(5000 + ROOM + 200_000_000 - 1), ..as_in_tests(folder, model) }, || {}).await;
        let Stage::DownloadFailed { reason } = stage(&updates) else { panic!("{:?}", stage(&updates)) };
        assert!(reason.contains("не хватает места") && reason.contains(" 1 МБ"), "{reason}");
        assert_eq!(computer.github.names(), ["update.json"], "nothing of it was asked for");
    }
    #[tokio::test]
    async fn windows_may_begin_to_shut_down_while_the_file_is_read() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.ready().await;
        assert!(updates.installer(|| true).is_none());
        let asked = Cell::new(0);
        assert!(updates.installer(|| asked.replace(asked.get() + 1) > 0).is_none());
        assert!(!computer.has(STARTED));
        assert_eq!(stage(&updates), Stage::Ready, "it waits for the next closing");
        assert!(close(&updates).is_some());
    }
    #[tokio::test]
    async fn a_talk_is_never_cut_short() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        assert!(nothing(updates.press(Action::Restart, false)), "there is nothing to install yet");
        install(&updates).await;
        assert!(nothing(updates.press(Action::Restart, true)));
        assert!(matches!(updates.press(Action::Restart, false), Next::Restart));
        assert_eq!(updates.whole_installer(), Some(computer.folder().join("0.16.0").join(SETUP)));
        assert!(!computer.has(STARTED), "the app still runs");
    }
    #[tokio::test]
    async fn a_newer_version_takes_the_place_of_an_older_one() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.next(&[Move::CutAfter(2000), Move::Status(403)]);
        install(&updates).await;
        assert!(computer.has("0.16.0.part/setup.exe"));
        computer.put(STARTED, b"");
        computer.github.give("update.json", file("0.17.0"));
        ask(&updates, false).await;
        assert_eq!((stage(&updates), version(&updates).as_deref()), (Stage::Offer, Some("0.17.0")));
        install(&updates).await;
        assert!(computer.has("0.17.0/setup.exe") && !computer.has("0.16.0.part") && !computer.has(STARTED));
        assert_eq!(version(&computer.start("0.15.0")).as_deref(), Some("0.17.0"));
    }
    #[tokio::test]
    async fn what_is_on_its_way_is_not_disturbed() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.give("update.json", file("0.17.0"));
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        assert!(!updates.may_check());
        // The question was asked just before the press.
        ask(&updates, true).await;
        assert_eq!((stage(&updates), version(&updates).as_deref()), (Stage::Downloading { saved: 0, retrying: false }, Some("0.16.0")));
        updates.download(cancel, as_in_tests, || {}).await;
        assert!(!updates.may_check());
        let questions = computer.github.names().len();
        assert_eq!(ask(&updates, false).await, AGAIN);
        assert_eq!(computer.github.names().len(), questions, "nobody is asked");
        ask(&updates, true).await;
        assert_eq!((stage(&updates), version(&updates).as_deref()), (Stage::Ready, Some("0.16.0")));
    }
    #[tokio::test]
    async fn a_version_that_was_taken_back_is_offered_no_more() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.next(&[Move::CutAfter(2000), Move::Status(403)]);
        install(&updates).await;
        computer.github.give("update.json", file("0.15.0"));
        ask(&updates, false).await;
        assert_eq!(updates.view(), View::default());
        assert!(!computer.folder().exists());
        assert!(nothing(updates.press(Action::Install, false)));
    }
    #[tokio::test]
    async fn a_file_that_is_not_ours_means_nothing_on_the_disk_either() {
        let computer = Computer::with("0.16.0").await;
        computer.put("0.16.0/setup.exe", &setup());
        for file in [b"{}".to_vec(), String::from_utf8(file("0.16.0")).unwrap().replace("0.16.0", "0.16.1").into_bytes()] {
            computer.put(SIGNED, &file);
            let updates = computer.start("0.15.0");
            assert_eq!(updates.view(), View::default());
            assert!(close(&updates).is_none());
        }
        computer.start("0.15.0").clean().await;
        assert!(!computer.folder().exists());
    }
    #[tokio::test]
    async fn a_copy_that_does_not_replace_itself_opens_the_page() {
        let computer = Computer::with("0.16.0").await;
        let updates = Updates::open(Version::new(0, 15, 0), computer.site(), None, |_| None);
        let opens = |action| match updates.press(action, false) { Next::Open(page) => page.rsplit('/').next().unwrap().to_owned(), _ => panic!("no page") };
        assert_eq!(opens(Action::News), "v0.15.0");
        assert!(updates.view().by_hand);
        ask(&updates, false).await;
        assert_eq!((opens(Action::Install), opens(Action::News)), ("v0.16.0".into(), "v0.16.0".into()));
        assert_eq!(stage(&updates), Stage::Offer);
        assert!(close(&updates).is_none());
        updates.clean().await;
    }
    #[tokio::test]
    async fn the_app_closes_in_the_middle_of_a_download() {
        let computer = Computer::with("0.16.0").await;
        let updates = computer.informed().await;
        computer.github.next(&[Move::SilentAfter(2000)]);
        let Next::Download(cancel) = updates.press(Action::Install, false) else { panic!("no download") };
        updates.download(cancel, as_in_tests, || if matches!(stage(&updates), Stage::Downloading { saved: 2000, .. }) { updates.stop(); }).await;
        assert!(close(&updates).is_none());
    }
    #[cfg(windows)]
    #[test]
    fn only_an_installed_copy_replaces_itself() {
        let user = std::env::temp_dir().join(format!("Анна Тест {:032x}", rand::random::<u128>()));
        let (program, data) = (user.join("While We Talk").join("while-we-talk.exe"), user.join("data"));
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        assert_eq!(folder_for(&program, &data), None);
        fs::write(program.with_file_name("uninstall.exe"), "").unwrap();
        assert_eq!(folder_for(&program, &data), Some(data.join("update")));
        // Somebody has put it where only an administrator may write.
        let uninstaller = program.with_file_name("uninstall.exe");
        let may_write = |may: bool| { let mut rights = fs::metadata(&uninstaller).unwrap().permissions(); rights.set_readonly(!may); fs::set_permissions(&uninstaller, rights).unwrap(); };
        may_write(false);
        assert_eq!(folder_for(&program, &data), None);
        may_write(true);
        fs::remove_dir_all(&user).unwrap();
        assert!(!windows_ends());
    }
    #[cfg(windows)]
    #[test]
    fn the_installer_is_told_where_to_and_whether_to_open_the_app() {
        let line = |reopens| {
            let command = installation(Path::new(r"C:\Users\Анна Тест\update\0.16.0\setup.exe"), Path::new(r"C:\Users\Анна Тест\While We Talk\while-we-talk.exe"), reopens);
            command.get_args().map(|part| part.to_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(line(false), ["/P", "/UPDATE", "/NCRC", r"/D=C:\Users\Анна Тест\While We Talk"]);
        assert_eq!(line(true), ["/P", "/UPDATE", "/NCRC", "/R", r"/D=C:\Users\Анна Тест\While We Talk"]);
    }
    #[test]
    fn the_window_gets_these_names() {
        let json = |stage, newer, by_hand| serde_json::to_value(View { stage, newer, by_hand }).unwrap();
        let newer = || Some(Newer { version: "0.16.0".into(), bytes: 5000 });
        assert_eq!(json(Stage::Quiet, None, false), serde_json::json!({ "stage": "quiet", "byHand": false }));
        assert_eq!(json(Stage::CheckFailed { reason: "Нет".into() }, None, true), serde_json::json!({ "stage": "checkFailed", "reason": "Нет", "byHand": true }));
        assert_eq!(json(Stage::Downloading { saved: 5, retrying: true }, newer(), false),
            serde_json::json!({ "stage": "downloading", "saved": 5, "retrying": true, "version": "0.16.0", "bytes": 5000, "byHand": false }));
        assert_eq!(json(Stage::NotInstalled { reason: "Нет места".into() }, newer(), false), serde_json::json!({ "stage": "notInstalled", "reason": "Нет места", "version": "0.16.0", "bytes": 5000, "byHand": false }));
        assert_eq!(serde_json::from_str::<Action>(r#""install""#).unwrap(), Action::Install);
    }
    #[test]
    fn every_failure_is_told_about_github() {
        for (failure, part) in [(Failure::NoAnswer, "GitHub"), (Failure::Refused(403), "403"), (Failure::Overloaded(503), "503"), (Failure::NotWritten("D:/update".into()), "D:/update"),
            (Failure::Broken, "Связь"), (Failure::Certificate, "соединение"), (Failure::WrongSum, "Файл"), (Failure::NoSpace { disk: Some('C'), missing: 1 }, "диске C:")] {
            let text = reason(&failure);
            assert!(text.contains(part) && !text.contains("модел"), "{text}");
        }
        assert!(!reason(&Failure::Refused(404)).contains("VPN"), "this version was taken back");
    }
}
