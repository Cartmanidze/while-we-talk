//! The graphics card of NVIDIA in this computer: what its driver says about it, and the libraries for it out of their
//! package. Short runs of the built-in Python do both, so that the app never holds the card of a laptop awake.
use crate::journal::{self, Part};
use crate::recognition::Places;
use crate::transcription::{ended_within, python_keys, quiet, raw_text, Tail};
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the driver may take to answer.
const ANSWER: Duration = Duration::from_secs(10);
/// Seconds on this disk, minutes on a slow one with an antivirus.
const UNPACKING: Duration = Duration::from_secs(600);

/// What a short run needs.
pub struct Tools {
    /// The Python of the app and its compiled files.
    pub python: PathBuf,
    pub cache: Option<PathBuf>,
    pub script: PathBuf,
    /// The library of the driver. Without it there is no card to ask about.
    pub driver: PathBuf,
}

impl Tools {
    pub fn of(places: &Places) -> Self {
        Self { python: places.python.clone(), cache: places.cache.clone(), script: places.graphics_card.clone(), driver: driver() }
    }
}

fn driver() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join("nvcuda.dll")
}

fn line(tools: &Tools, arguments: &[&OsStr]) -> Vec<OsString> {
    let mut line = python_keys(tools.cache.as_deref());
    line.push(tools.script.clone().into());
    line.extend(arguments.iter().map(OsString::from));
    line
}

/// Runs the script: it answers with one line of JSON. Err: there is no answer, with the words for the journal.
fn run(tools: &Tools, arguments: &[&OsStr], limit: Duration, stop: &dyn Fn() -> bool) -> io::Result<Value> {
    let mut command = Command::new(&tools.python);
    command.args(line(tools, arguments)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = quiet(&mut command).spawn()?;
    let answer = Tail::read(child.stdout.take().expect("the output is a pipe"));
    let errors = Tail::read(child.stderr.take().expect("the errors are a pipe"));
    let until = Instant::now() + limit;
    let ended = loop {
        let ended = ended_within(&mut child, Duration::from_millis(50));
        if ended.is_some() || stop() || Instant::now() >= until { break ended; }
    };
    let Some(status) = ended else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::new(ErrorKind::TimedOut, raw_text("Нет ответа", None, &errors.text())));
    };
    let answer = answer.text();
    serde_json::from_str(answer.trim()).map_err(|_| io::Error::other(raw_text(&answer, Some(status.to_string()), &errors.text())))
}

/// Asks the driver about the first card: recognition takes that one. None: there is no answer. Some(None): there is no card
/// that could be used. `stop`: the app closes, and nobody waits for the answer.
pub fn ask(tools: &Tools, stop: &dyn Fn() -> bool) -> Option<Option<GraphicsCard>> {
    let no_card = |why: String| { journal::write(Part::Whisper, "видеокарты NVIDIA нет", &[(journal::RAW, why)]); Some(None) };
    let no_answer = |why: String| { journal::write(Part::Whisper, "драйвер видеокарты не ответил", &[(journal::RAW, why)]); None };
    if !tools.driver.is_file() { return no_card("драйвер не установлен".into()); }
    let answer = match run(tools, &["card".as_ref()], ANSWER, stop) { Ok(answer) => answer, Err(error) => return no_answer(error.to_string()) };
    if answer["type"] == "no_card" { return no_card(answer.to_string()); }
    let Ok(card) = serde_json::from_value::<GraphicsCard>(answer.clone()) else { return no_answer(answer.to_string()); };
    journal::write(Part::Whisper, "видеокарта", &[
        ("название", card.name.clone()),
        ("память", format!("{:.1}ГБ", card.memory as f64 / 1e9)),
        ("поколение", format!("{}.{}", card.capability / 10, card.capability % 10)),
        ("CUDA", format!("{}.{}", card.cuda / 1000, card.cuda % 1000 / 10)),
    ]);
    Some(Some(card))
}

/// Takes the libraries out of their package into `folder`. Err: `StorageFull` when the disk is full, `InvalidData` when
/// the package is torn, with the words for the journal.
pub fn unpack(tools: &Tools, archive: &Path, folder: &Path, stop: &dyn Fn() -> bool) -> io::Result<()> {
    let answer = run(tools, &["unpack".as_ref(), archive.as_ref(), folder.as_ref()], UNPACKING, stop)?;
    if answer["type"] == "unpacked" { return Ok(()); }
    let kind = match answer["code"].as_str() { Some("no_space") => ErrorKind::StorageFull, Some("wrong_sum") => ErrorKind::InvalidData, _ => ErrorKind::Other };
    Err(io::Error::new(kind, answer["message"].as_str().unwrap_or_default()))
}

/// The first card, as its driver describes it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct GraphicsCard {
    pub name: String,
    /// In bytes.
    pub memory: u64,
    /// Compute Capability, the generation of the card: 75 for 7.5.
    pub capability: u32,
    /// The latest CUDA the driver knows: 12020 for 12.2.
    pub cuda: u32,
}

impl GraphicsCard {
    /// Turbo wants a GTX 16, an RTX 20 or a later card with 4 GB of memory. A card names a little less than its box.
    pub fn is_too_old(&self) -> bool { self.capability < 75 || self.memory < 3_700_000_000 }
    /// The libraries want CUDA 12: in Windows it comes with the driver 528.33.
    pub fn has_an_old_driver(&self) -> bool { self.cuda < 12_000 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcription::tests::stand_in;
    use std::io::ErrorKind;

    /// The tools with a stand-in for Python: a command file in Windows, a script of `sh` elsewhere.
    fn tools(windows: &str, elsewhere: &str) -> Tools {
        let python = stand_in(windows, elsewhere);
        let folder = python.parent().unwrap();
        Tools { cache: Some(folder.join("cache")), script: folder.join("graphics_card.py"), driver: python.clone(), python }
    }
    fn answering(answer: &str) -> Tools { tools(&format!("@echo off\necho {answer}\n"), &format!("#!/bin/sh\necho '{answer}'\n")) }
    /// A stand-in that writes into the file `alive` beside itself and never ends.
    fn hanging() -> Tools {
        tools("@echo off\n:again\necho x>> \"%~dp0alive\"\ngoto again\n", "#!/bin/sh\nwhile :; do echo x >> \"$(dirname \"$0\")/alive\"; done\n")
    }
    /// How much the stand-in has written.
    fn alive(tools: &Tools) -> u64 { tools.python.with_file_name("alive").metadata().map_or(0, |file| file.len()) }
    fn remove(tools: &Tools) { std::fs::remove_dir_all(tools.python.parent().unwrap()).unwrap(); }
    const GOES_ON: &dyn Fn() -> bool = &|| false;

    #[test]
    fn the_driver_names_the_card() {
        let tools = answering(r#"{"type":"card","name":"NVIDIA GeForce GTX 1650","memory":4294770688,"capability":75,"cuda":12020}"#);
        let card = ask(&tools, GOES_ON);
        remove(&tools);
        assert_eq!(card, Some(Some(GraphicsCard { name: "NVIDIA GeForce GTX 1650".into(), memory: 4_294_770_688, capability: 75, cuda: 12_020 })));
    }
    #[test]
    fn a_driver_without_a_card_is_told_from_one_that_does_not_answer() {
        let no_card = Some(None);
        for (answer, told) in [(r#"{"type":"no_card","message":"cuInit: 100"}"#, no_card), (r#"{"type":"card","name":"NVIDIA"}"#, None), ("no sense at all", None), ("", None)] {
            let tools = answering(answer);
            let card = ask(&tools, GOES_ON);
            remove(&tools);
            assert_eq!(card, told, "{answer:?}");
        }
    }
    #[test]
    fn without_the_driver_of_nvidia_no_process_starts() {
        // Most computers have no such card. The stand-in would leave a file behind.
        let tools = Tools { driver: "nowhere/nvcuda.dll".into(), ..tools("@echo off\necho x> \"%~dp0alive\"\n", "#!/bin/sh\necho x > \"$(dirname \"$0\")/alive\"\n") };
        assert_eq!(ask(&tools, GOES_ON), Some(None));
        assert_eq!(alive(&tools), 0);
        remove(&tools);
    }
    #[test]
    fn a_script_that_hangs_is_stopped_after_a_while_and_when_the_app_closes() {
        for (limit, stop) in [(Duration::from_millis(500), GOES_ON), (Duration::from_secs(60), &(|| true) as &dyn Fn() -> bool)] {
            let tools = hanging();
            let started = Instant::now();
            assert_eq!(run(&tools, &["card".as_ref()], limit, stop).unwrap_err().kind(), ErrorKind::TimedOut);
            assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
            let written = alive(&tools);
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(alive(&tools), written, "the process still writes");
            remove(&tools);
        }
    }
    #[test]
    fn a_failed_unpacking_says_what_kind_of_failure_it_is() {
        let unpacked = |answer: &str| {
            let tools = answering(answer);
            let result = unpack(&tools, Path::new("a.wheel"), Path::new("b.part"), GOES_ON);
            remove(&tools);
            result.map_err(|error| (error.kind(), error.to_string()))
        };
        assert_eq!(unpacked(r#"{"type":"unpacked"}"#), Ok(()));
        let broken = |code: &str| unpacked(&format!(r#"{{"type":"error","code":"{code}","message":"the words of the system"}}"#));
        let words = || "the words of the system".to_owned();
        assert_eq!(broken("wrong_sum"), Err((ErrorKind::InvalidData, words())));
        assert_eq!(broken("no_space"), Err((ErrorKind::StorageFull, words())));
        assert_eq!(broken("other"), Err((ErrorKind::Other, words())));
        // Without an answer the journal gets what the process has written into its errors.
        let tools = tools("@echo off\necho no module named zipfile 1>&2\nexit 3\n", "#!/bin/sh\necho no module named zipfile >&2\nexit 3\n");
        let error = unpack(&tools, Path::new("a.wheel"), Path::new("b.part"), GOES_ON).unwrap_err();
        remove(&tools);
        assert_eq!(error.kind(), ErrorKind::Other);
        assert!(error.to_string().contains("no module named zipfile"), "{error}");
    }
    #[test]
    fn a_lost_python_is_an_error_and_no_answer() {
        let there = answering("");
        let lost = Tools { python: "nowhere/python.exe".into(), cache: Some("cache".into()), script: "graphics_card.py".into(), driver: there.driver.clone() };
        assert_eq!(ask(&lost, GOES_ON), None);
        assert!(unpack(&lost, Path::new("a.wheel"), Path::new("b.part"), GOES_ON).is_err());
        remove(&there);
    }
    #[test]
    fn the_python_keeps_its_compiled_files_out_of_the_app() {
        let tools = Tools { python: "python.exe".into(), cache: Some("cache".into()), script: "graphics_card.py".into(), driver: "nvcuda.dll".into() };
        let line = |arguments: &[&std::ffi::OsStr]| line(&tools, arguments).iter().map(|part| part.to_string_lossy().into_owned()).collect::<Vec<_>>().join("|");
        assert_eq!(line(&["card".as_ref()]), "-X|utf8|-X|pycache_prefix=cache|graphics_card.py|card");
        assert_eq!(line(&["unpack".as_ref(), "a.wheel".as_ref(), "b.part".as_ref()]), "-X|utf8|-X|pycache_prefix=cache|graphics_card.py|unpack|a.wheel|b.part");
    }
    #[test]
    #[ignore = "Asks the driver of this computer. Needs a card of NVIDIA and WWT_TEST_PYTHON."]
    fn the_real_driver_names_its_card() {
        let tools = Tools { python: std::env::var("WWT_TEST_PYTHON").unwrap().into(), cache: Some(std::env::temp_dir().join("wwt-whisper-cache")),
            script: Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/graphics_card.py"), driver: driver() };
        let card = ask(&tools, GOES_ON).flatten().expect("a card of NVIDIA");
        println!("{card:?}, too old: {}, an old driver: {}", card.is_too_old(), card.has_an_old_driver());
        assert!(card.name.contains("NVIDIA") && card.memory > 1_000_000_000, "{card:?}");
    }
    #[test]
    fn turbo_needs_a_card_of_the_last_generations_with_enough_memory() {
        // A GTX 1650. A card names a little less memory than its box.
        let weakest = GraphicsCard { name: "NVIDIA GeForce GTX 1650".into(), memory: 4_294_770_688, capability: 75, cuda: 12_000 };
        assert!(!weakest.is_too_old() && !weakest.has_an_old_driver());
        for card in [GraphicsCard { capability: 70, ..weakest.clone() }, GraphicsCard { capability: 61, ..weakest.clone() }, GraphicsCard { memory: 3_221_225_472, ..weakest.clone() }] {
            assert!(card.is_too_old(), "{card:?}");
        }
        assert!(!GraphicsCard { memory: 3_700_000_000, ..weakest.clone() }.is_too_old());
        assert!(GraphicsCard { cuda: 11_080, ..weakest.clone() }.has_an_old_driver());
        assert!(!GraphicsCard { cuda: 13_010, ..weakest }.has_an_old_driver());
    }
}
