//! The installation of Turbo: the libraries of NVIDIA, the word of the graphics card, the model. The card comes before the
//! model, so one that does not suit costs a quarter of the download. What has come stays: another try goes on from there.
use crate::journal::{self, Part};
use crate::model_download::{self, patiently, remove_folder, unless_cancelled, Download, Failure, Stop};
use crate::recognition::{Cause, StartFailure};
use crate::turbo::{End, Reason, Step};
use crate::turbo_files::Files;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::watch;

/// Takes the libraries out of the package, the first path, into the folder, the second one.
pub type Unpack = Arc<dyn Fn(&Path, &Path) -> io::Result<()> + Send + Sync>;
/// Has the card read the phrase. Ok: the way in which it did.
pub type Check = Arc<dyn Fn() -> Result<String, StartFailure> + Send + Sync>;

pub struct Install {
    pub files: Files,
    /// The downloads of the package of NVIDIA and of the model.
    pub archive: Download,
    pub model: Download,
    /// The way in which the card has read the phrase already: it is not asked again.
    pub way: Option<String>,
    pub unpack: Unpack,
    pub check: Check,
}

impl From<Stop> for End {
    fn from(stop: Stop) -> Self { match stop { Stop::Cancelled => Self::Cancelled, Stop::Failed(failure) => Self::Failed(failure) } }
}

impl Install {
    /// Brings what is missing.
    pub async fn run(mut self, cancel: watch::Receiver<bool>, report: impl Fn(Step)) -> End {
        self.bring(&cancel, &report).await.err().unwrap_or(End::Ready)
    }

    async fn bring(&mut self, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), End> {
        let files = &self.files;
        if !files.libraries_ready() {
            let of_the_model = files.model.here(&files.models());
            // The disk is asked for all that is to come, before the first byte.
            self.archive.also = files.unpacked() + files.model.total() - of_the_model;
            if !files.archive.is_whole(&files.whisper) { load(&self.archive, of_the_model, cancel, report).await?; }
            report(Step::Checking);
            self.unpack().await?;
        }
        if self.way.is_none() { self.ask_the_card(cancel, report).await?; }
        if !files.model_ready() { load(&self.model, files.archive.total(), cancel, report).await?; }
        Ok(())
    }

    /// The libraries out of their package, which goes after that.
    async fn unpack(&self) -> Result<(), End> {
        let files = &self.files;
        let (package, folder, patience) = (files.archive.ready(&files.whisper), files.unpacking_folder(), self.archive.timing.rename);
        let (unpack, inside, all, into) = (self.unpack.clone(), package.join(&files.archive.files[0].name), files.clone(), folder.clone());
        // It takes seconds, so it has a thread of its own.
        let unpacked = tokio::task::spawn_blocking(move || {
            // A half of the last time may lie there.
            remove_folder(&into)?;
            unpack(&inside, &into)?;
            if all.libraries_in(&into) { Ok(()) } else { Err(io::Error::other("после распаковки библиотек нет")) }
        }).await.map_err(io::Error::other).and_then(|result| result);
        let named = match unpacked {
            Ok(()) => patiently(patience, || remove_folder(&files.libraries_folder()).and_then(|()| std::fs::rename(&folder, files.libraries_folder()))).await,
            Err(error) => Err(error),
        };
        if let Err(error) = named {
            let _ = remove_folder(&folder);
            // The words about a wrong sum say that the file is gone.
            let failure = if error.kind() == ErrorKind::InvalidData { let _ = remove_folder(&package); Failure::WrongSum } else { self.archive.not_written(&error) };
            return Err(self.archive.trouble(failure, None, error.to_string()).into());
        }
        // If it stays, only the room on the disk is lost, and the removal of Turbo takes it too.
        let _ = patiently(patience, || remove_folder(&package)).await;
        Ok(())
    }

    /// On the model that works now, so that nobody waits for 1.6 GB in vain.
    async fn ask_the_card(&self, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), End> {
        report(Step::CheckingCard);
        let (check, started) = (self.check.clone(), Instant::now());
        let answer = unless_cancelled(cancel, async { tokio::task::spawn_blocking(move || check()).await }).await?
            .unwrap_or_else(|error| Err(StartFailure { cause: Cause::Other, raw: error.to_string() }));
        let mut details = match &answer {
            Ok(way) => vec![("исход", "готова".to_owned()), ("способ", way.clone())],
            Err(failure) => vec![("исход", failure.cause.code().to_owned()), (journal::RAW, failure.raw.clone())],
        };
        details.insert(1, ("длительность", journal::seconds(started.elapsed())));
        journal::write(Part::Whisper, "проверка видеокарты", &details);
        let failure = match answer { Ok(way) => { report(Step::CardReads { way }); return Ok(()); } Err(failure) => failure };
        // What is wrong with the model of the check is not wrong with Turbo.
        let reason = Reason::of(&failure.cause).filter(|reason| *reason != Reason::ModelBroken).unwrap_or(Reason::NoAnswer);
        // Of no use to this card, or broken: another try brings them anew.
        if matches!(reason, Reason::WrongText | Reason::LibraryBroken) { let _ = self.files.remove_libraries(); }
        Err(End::Refused(reason))
    }
}

/// Brings one of the two parts. `other`: how much of the other one is here.
async fn load(download: &Download, other: u64, cancel: &watch::Receiver<bool>, report: &impl Fn(Step)) -> Result<(), End> {
    let told = |step| report(match step {
        model_download::Step::Loaded { saved } => Step::Loading { saved: other + saved, retrying: false },
        model_download::Step::Retrying { saved } => Step::Loading { saved: other + saved, retrying: true },
        model_download::Step::Checking => Step::Checking,
    });
    Ok(download.run(cancel.clone(), told).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_download::tests::{never, quick, Move, Site};
    use crate::model_download::Model;
    use crate::recognition::Cause;
    use crate::turbo_files::tests::{lay, lay_libraries, tiny, Folder, CONFIG, PACKAGE, WEIGHTS};
    use std::sync::Mutex;

    async fn site(moves: &[Move]) -> Site { Site::with(vec![(PACKAGE.0, PACKAGE.1.to_vec()), (CONFIG.0, CONFIG.1.to_vec()), (WEIGHTS.0, WEIGHTS.1.to_vec())], moves).await }
    /// An installation from this site. The unpacking lays the libraries down, the card reads well. The site notes both.
    fn install(folder: &Folder, site: &Site) -> Install {
        let (unpacked, checked, files) = (site.note(), site.note(), tiny(folder));
        let download = |folder, model: &Model| Download { folder, model: Model { sources: vec![site.address.clone()], ..model.clone() },
            client: Box::new(reqwest::Client::builder), free_space: |_| None, timing: quick(), also: 0 };
        Install {
            archive: download(files.whisper.clone(), &files.archive), model: download(files.models(), &files.model),
            way: None, files: files.clone(),
            unpack: Arc::new(move |archive, folder| {
                unpacked("распаковка");
                assert_eq!(std::fs::read(archive)?, PACKAGE.1);
                lay_libraries(&files, folder);
                std::fs::write(folder.join("License.txt"), "the licence")
            }),
            check: Arc::new(move || { checked("проверка"); Ok("int8_float16".into()) }),
        }
    }
    /// What the installation came to and what it reported on the way.
    async fn run(install: Install) -> (End, Vec<Step>) {
        let steps = Mutex::new(Vec::new());
        let end = install.run(never(), |step| steps.lock().unwrap().push(step)).await;
        (end, steps.into_inner().unwrap())
    }
    fn refusal(cause: Cause) -> Arc<dyn Fn() -> Result<String, StartFailure> + Send + Sync> {
        Arc::new(move || Err(StartFailure { cause: cause.clone(), raw: "the words of the worker".into() }))
    }
    /// How much each report says is here.
    fn numbers(steps: &[Step]) -> Vec<u64> { steps.iter().filter_map(|step| if let Step::Loading { saved, .. } = step { Some(*saved) } else { None }).collect() }

    #[tokio::test]
    async fn the_card_is_checked_before_the_model_comes() {
        let folder = Folder::new();
        let site = site(&[]).await;
        let (end, steps) = run(install(&folder, &site)).await;
        assert_eq!(end, End::Ready);
        assert_eq!(site.names(), ["package.whl", "распаковка", "проверка", "config.json", "model.bin"]);
        // The package is gone, and everything has its name.
        assert_eq!(folder.names(""), ["models", "nvidia-12.9.2.10"]);
        assert_eq!(folder.names("nvidia-12.9.2.10"), ["License.txt", "nvidia"]);
        assert_eq!(folder.names("models"), ["large-v3-turbo"]);
        assert!(tiny(&folder).libraries_ready() && tiny(&folder).model_ready());
        // The way of the card is told before the model: it outlives a download that is cancelled.
        let known = steps.iter().position(|step| *step == Step::CardReads { way: "int8_float16".into() }).unwrap();
        assert_eq!(steps[known - 1], Step::CheckingCard);
        assert!(matches!(steps[known + 1], Step::Loading { saved: 100, .. }), "{steps:?}");
        assert_eq!(steps.last(), Some(&Step::Checking));
    }
    #[tokio::test]
    async fn one_number_covers_both_parts() {
        let folder = Folder::new();
        // The connection breaks once in each part.
        let site = site(&[Move::CutAfter(60), Move::CutAfter(40), Move::CutAfter(2)]).await;
        let (end, steps) = run(install(&folder, &site)).await;
        assert_eq!(end, End::Ready);
        let numbers = numbers(&steps);
        assert_eq!((numbers.first(), numbers.last()), (Some(&0), Some(&150)));
        assert!(numbers.is_sorted(), "{numbers:?}");
        assert!(steps.contains(&Step::Loading { saved: 60, retrying: true }) && steps.contains(&Step::Loading { saved: 102, retrying: true }), "{steps:?}");
    }
    #[tokio::test]
    async fn a_half_of_the_model_counts_from_the_start() {
        let folder = Folder::new();
        folder.put("models/large-v3-turbo.part/config.json", &CONFIG.1);
        let site = site(&[]).await;
        let (end, steps) = run(install(&folder, &site)).await;
        assert_eq!((end, site.names().len()), (End::Ready, 4));
        let numbers = numbers(&steps);
        assert_eq!((numbers.first(), numbers.last()), (Some(&5), Some(&150)));
        assert!(numbers.is_sorted(), "{numbers:?}");
    }
    #[tokio::test]
    async fn a_card_that_reads_wrong_costs_no_model() {
        // The libraries are of no use to it, and those that do not open are to come anew.
        for (cause, reason) in [(Cause::WrongText, Reason::WrongText), (Cause::LibraryBroken, Reason::LibraryBroken)] {
            let folder = Folder::new();
            let site = site(&[]).await;
            let (end, _) = run(Install { check: refusal(cause), ..install(&folder, &site) }).await;
            assert_eq!(end, End::Refused(reason));
            assert_eq!(site.names(), ["package.whl", "распаковка"]);
            assert!(folder.names("").is_empty(), "{:?}", folder.names(""));
        }
    }
    #[tokio::test]
    async fn a_card_that_may_do_better_later_keeps_its_libraries() {
        let folder = Folder::new();
        let site = site(&[]).await;
        let (end, _) = run(Install { check: refusal(Cause::CardMemory), ..install(&folder, &site) }).await;
        assert_eq!(end, End::Refused(Reason::CardMemory));
        assert_eq!(folder.names(""), ["nvidia-12.9.2.10"]);
        // Another try begins with the card.
        assert_eq!(run(install(&folder, &site)).await.0, End::Ready);
        assert_eq!(site.names(), ["package.whl", "распаковка", "проверка", "config.json", "model.bin"]);
    }
    #[tokio::test]
    async fn what_the_check_says_of_another_model_is_not_said_of_turbo() {
        // The check goes on the model that works now, so its files are not those of Turbo.
        for cause in [Cause::ModelBroken { model: "small".into(), own: true }, Cause::NoModel("small".into()), Cause::NoPackage("numpy".into()), Cause::DiedAtOnce, Cause::Other] {
            let folder = Folder::new();
            let site = site(&[]).await;
            let (end, _) = run(Install { check: refusal(cause.clone()), ..install(&folder, &site) }).await;
            assert_eq!(end, End::Refused(Reason::NoAnswer), "{cause:?}");
            assert_eq!(folder.names(""), ["nvidia-12.9.2.10"]);
        }
    }
    #[tokio::test]
    async fn a_card_checked_before_is_not_checked_again() {
        let folder = Folder::new();
        let site = site(&[]).await;
        let (end, steps) = run(Install { way: Some("int8_float32".into()), ..install(&folder, &site) }).await;
        assert_eq!(end, End::Ready);
        assert_eq!(site.names(), ["package.whl", "распаковка", "config.json", "model.bin"]);
        assert!(!steps.iter().any(|step| matches!(step, Step::CheckingCard | Step::CardReads { .. })), "{steps:?}");
    }
    #[tokio::test]
    async fn an_archive_checked_before_the_app_closed_is_not_loaded_again() {
        let folder = Folder::new();
        folder.put("nvidia-12.9.2.10.wheel/package.whl", &PACKAGE.1);
        // The app was closed in the middle of the unpacking.
        folder.put("nvidia-12.9.2.10.part/nvidia/cublas/bin/cublas64_12.dll", &[1; 3]);
        folder.put("nvidia-12.9.2.10.part/torn", b"x");
        let site = site(&[]).await;
        assert_eq!(run(install(&folder, &site)).await.0, End::Ready);
        assert_eq!(site.names(), ["распаковка", "проверка", "config.json", "model.bin"]);
        assert_eq!(folder.names("nvidia-12.9.2.10"), ["License.txt", "nvidia"], "the unpacking starts over");
    }
    #[tokio::test]
    async fn what_is_here_does_not_come_again() {
        let folder = Folder::new();
        lay(&folder);
        let site = site(&[]).await;
        assert_eq!(run(install(&folder, &site)).await.0, End::Ready);
        assert_eq!(site.names(), ["проверка"]);
        // A part that was cut short on the disk comes anew, the other stays.
        folder.put("nvidia-12.9.2.10/nvidia/cublas/bin/cublas64_12.dll", &[1; 3]);
        assert_eq!(run(Install { way: Some("int8_float16".into()), ..install(&folder, &site) }).await.0, End::Ready);
        assert_eq!(site.names()[1..], ["package.whl", "распаковка"]);
        assert!(tiny(&folder).libraries_ready());
    }
    #[tokio::test]
    async fn the_disk_is_asked_for_everything_at_once() {
        let folder = Folder::new();
        let site = site(&[]).await;
        let mut short = install(&folder, &site);
        // Enough for the package (100), not for the libraries out of it (50) and the model (50) as well.
        short.archive.free_space = |_| Some(200_000_000 + 199);
        assert!(matches!(run(short).await.0, End::Failed(Failure::NoSpace { missing: 1, .. })));
        assert!(site.names().is_empty());
        let mut enough = install(&folder, &site);
        enough.archive.free_space = |_| Some(200_000_000 + 200);
        assert_eq!(run(enough).await.0, End::Ready);
    }
    #[tokio::test]
    async fn a_failed_unpacking_is_told_in_the_words_of_the_download() {
        let failing = |kind: ErrorKind| Arc::new(move |_: &Path, folder: &Path| {
            std::fs::create_dir_all(folder)?;
            std::fs::write(folder.join("half"), "x")?;
            Err(io::Error::new(kind, "the words of the system"))
        });
        let folder = Folder::new();
        let site = site(&[]).await;
        // The room it has taken is free again, and the package waits for another try.
        let mut full = Install { unpack: failing(ErrorKind::StorageFull), ..install(&folder, &site) };
        full.archive.free_space = |_| Some(200_000_300);
        assert!(matches!(run(full).await.0, End::Failed(Failure::NoSpace { .. })));
        assert_eq!(folder.names(""), ["nvidia-12.9.2.10.wheel"]);
        assert_eq!(run(Install { unpack: failing(ErrorKind::PermissionDenied), ..install(&folder, &site) }).await.0, End::Failed(Failure::NotWritten(folder.0.clone())));
        assert_eq!(folder.names(""), ["nvidia-12.9.2.10.wheel"]);
        // The words say that the file was removed.
        assert_eq!(run(Install { unpack: failing(ErrorKind::InvalidData), ..install(&folder, &site) }).await.0, End::Failed(Failure::WrongSum));
        assert!(folder.names("").is_empty(), "{:?}", folder.names(""));
        assert_eq!(site.names(), ["package.whl"], "it came once for three tries");
    }
    #[tokio::test]
    async fn libraries_that_are_not_what_they_should_be_do_not_get_their_name() {
        // An antivirus took one of them right after the unpacking.
        let folder = Folder::new();
        let site = site(&[]).await;
        let end = run(Install { unpack: Arc::new(|_, folder| std::fs::create_dir_all(folder)), ..install(&folder, &site) }).await.0;
        assert_eq!(end, End::Failed(Failure::NotWritten(folder.0.clone())));
        assert_eq!(folder.names(""), ["nvidia-12.9.2.10.wheel"]);
    }
    #[tokio::test]
    async fn a_failed_download_is_told_as_it_is() {
        let folder = Folder::new();
        let site = site(&[Move::Status(403)]).await;
        assert_eq!(run(install(&folder, &site)).await.0, End::Failed(Failure::Refused(403)));
        assert_eq!(site.names(), ["package.whl"]);
    }
    #[tokio::test]
    async fn cancel_keeps_what_has_come() {
        let folder = Folder::new();
        let site = site(&[Move::SilentAfter(60)]).await;
        let (cancel, cancelled) = tokio::sync::watch::channel(false);
        let end = install(&folder, &site).run(cancelled, |step| if step == (Step::Loading { saved: 60, retrying: false }) { cancel.send_replace(true); }).await;
        assert_eq!((end, tiny(&folder).saved()), (End::Cancelled, 60));
    }
    #[tokio::test]
    async fn an_app_that_closes_does_not_wait_for_the_card() {
        let folder = Folder::new();
        lay_libraries(&tiny(&folder), &tiny(&folder).libraries_folder());
        let site = site(&[]).await;
        let (cancel, cancelled) = tokio::sync::watch::channel(false);
        let started = std::time::Instant::now();
        let slow: Arc<dyn Fn() -> Result<String, StartFailure> + Send + Sync> = Arc::new(|| { std::thread::sleep(std::time::Duration::from_secs(3)); Ok("int8_float16".into()) });
        let end = Install { check: slow, ..install(&folder, &site) }.run(cancelled, |step| if step == Step::CheckingCard { cancel.send_replace(true); }).await;
        assert_eq!(end, End::Cancelled);
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(site.names().is_empty());
    }
}
