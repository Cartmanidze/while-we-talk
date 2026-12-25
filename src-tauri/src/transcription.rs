use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use serde_json::{json, Value};
use crate::core::SpeechLanguage;
use crate::journal::RAW_LIMIT;
use crate::recognition::{cause_of, is_auto, Cause, StartFailure};
use crate::turbo::Graphics;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use windows::Win32::System::Diagnostics::Debug::{GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WarmupResult {
    pub load_seconds: f64,
    pub warmup_seconds: f64,
    /// The model that was actually loaded: the automatic choice depends on what is downloaded.
    #[serde(default)]
    pub model: String,
    /// The way in which the graphics card read the phrase of the check. Only with the libraries of the app.
    #[serde(default)]
    pub way: Option<String>,
    /// The worker runs on the graphics card. It has said so in its first message.
    #[serde(skip)]
    pub graphics_card: bool,
}

fn transcribe_header(samples: usize, hint: &str, language: SpeechLanguage) -> Value {
    let mut header = json!({"command":"transcribe","samples":samples,"language":language.code()});
    let hint = hint.trim();
    if !hint.is_empty() { header["hint"] = hint.into(); }
    header
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Transcription {
    pub text: String, pub seconds: f64,
    /// The language the phrase was decoded in: "ru" or "en".
    #[serde(default)]
    pub language: String,
}

fn check_transcription(result: Transcription) -> Result<Transcription, String> {
    if result.text.len() > 50000 || !result.seconds.is_finite() || result.seconds < 0.0 {
        return Err("Whisper вернул некорректную расшифровку".into());
    }
    if !["ru", "en"].contains(&result.language.as_str()) { return Err("Whisper вернул неизвестный язык фразы".into()); }
    Ok(result)
}

fn encode_audio(samples: &[f32]) -> Result<Vec<u8>, String> {
    if samples.len() > 320000 || samples.iter().any(|value| !value.is_finite()) {
        return Err("Некорректный или слишком длинный фрагмент звука".into());
    }
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for value in samples { bytes.extend_from_slice(&value.to_le_bytes()); }
    Ok(bytes)
}

/// Everything the worker starts with.
#[derive(Clone, Copy)]
pub struct Start<'a> {
    pub python: &'a Path,
    /// The Python that came with the app. It keeps its compiled files in `cache`, so nothing is written beside the app.
    pub built_in: bool,
    pub cache: &'a Path,
    pub worker: &'a Path,
    /// The folder with the NVIDIA libraries, or "auto": the processor.
    pub cuda: &'a str,
    /// Turbo on the libraries of the app. `cuda` is not read then.
    pub graphics: Option<&'a Graphics>,
    /// The app's own models. The worker looks there first.
    pub models: Option<&'a Path>,
    /// "auto", a Whisper model name or a folder with a converted model.
    pub model: &'a str,
}

/// How the worker runs.
#[derive(Debug, PartialEq)]
struct Launch {
    /// The folder with the NVIDIA libraries. Without it the worker runs on the processor.
    cuda: Option<PathBuf>,
    /// What the user should know about how recognition runs.
    notice: Option<String>,
}

/// The start of the notice shown when recognition runs without the graphics card.
pub const PROCESSOR_NOTICE: &str = "Распознавание идёт на процессоре, медленнее обычного.";

/// Whether the folder holds the NVIDIA libraries: the worker loads exactly these two folders.
pub fn has_nvidia_libraries(folder: &Path) -> bool {
    ["cublas", "cudnn"].iter().all(|name| folder.join("nvidia").join(name).join("bin").is_dir())
}

fn launch_plan(start: &Start) -> Result<Launch, StartFailure> {
    let Start { python, worker, cuda, .. } = *start;
    for (file, cause) in [(python, Cause::NoPython), (worker, Cause::NoWorker)] {
        if !file.is_file() { return Err(StartFailure { cause, raw: file.display().to_string() }); }
    }
    if let Some(graphics) = start.graphics { return Ok(Launch { cuda: Some(graphics.folder.clone()), notice: None }); }
    // Linux runs Whisper on the processor. In Windows the graphics card is for those who chose its folder.
    if cfg!(target_os = "linux") || is_auto(cuda) { return Ok(Launch { cuda: None, notice: None }); }
    let folder = PathBuf::from(cuda);
    // A moved or empty folder must not switch recognition off.
    if has_nvidia_libraries(&folder) { return Ok(Launch { cuda: Some(folder), notice: None }); }
    Ok(Launch { cuda: None, notice: Some(format!("{PROCESSOR_NOTICE} Библиотеки NVIDIA не найдены в папке {}. Укажи верную папку: «Настройки» → «Программы и распознавание» → «Распознавание речи» → «Папка с библиотеками NVIDIA».", folder.display())) })
}

/// The keys of Python itself, the first on the command line. `cache`: where the built-in one keeps its compiled files.
pub fn python_keys(cache: Option<&Path>) -> Vec<OsString> {
    let mut keys: Vec<OsString> = vec!["-X".into(), "utf8".into()];
    if let Some(folder) = cache {
        let mut cache = OsString::from("pycache_prefix=");
        cache.push(folder);
        keys.extend(["-X".into(), cache]);
    }
    keys
}

/// What follows the Python on the command line. `cuda`: the folder with the NVIDIA libraries that are there.
fn arguments(start: &Start, cuda: Option<&Path>) -> Vec<OsString> {
    let mut line = python_keys(start.built_in.then_some(start.cache));
    line.extend(["-u".into(), start.worker.into()]);
    for (key, folder) in [("--cuda-lib-dir", cuda), ("--models-dir", start.models)] {
        if let Some(folder) = folder { line.extend([key.into(), folder.into()]); }
    }
    line.extend(["--model".into(), start.model.trim().into()]);
    if let Some(graphics) = start.graphics { line.extend(["--ways".into(), graphics.ways.as_str().into()]); }
    line
}

/// Windows shows neither a console of the process nor a window about its trouble.
pub fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        // About a library that is not beside Python Windows shows a window of its own, and the process waits until
        // somebody closes it. A process inherits this mode from the app: without the library it ends at once.
        unsafe { SetErrorMode(THREAD_ERROR_MODE(GetErrorMode()) | SEM_FAILCRITICALERRORS) };
        command.creation_flags(0x08000000);
    }
    command
}

/// Whether the worker's first message says that it runs on the graphics card.
fn runs_on_graphics_card(ready: &Value) -> bool {
    ready.get("device").and_then(Value::as_str) == Some("cuda")
}

/// What came instead of the expected reply.
#[derive(Clone, Debug)]
enum Trouble {
    /// Nothing within the time given.
    Silent,
    /// The process has ended.
    Ended,
    /// It cannot be asked, or what it says cannot be read.
    Unclear(&'static str),
    /// The process says what is wrong, or something else than was asked.
    Told(Value),
}

impl Trouble {
    /// What the process says about it, or what the app knows.
    fn words(&self) -> &str {
        match self {
            Self::Silent => "Истекло время ожидания локального Whisper",
            Self::Ended => "Локальный процесс Whisper завершился",
            Self::Unclear(words) => words,
            Self::Told(value) => value.get("message").and_then(Value::as_str).unwrap_or("Неожиданный ответ локального Whisper"),
        }
    }
    /// The journal's line about a phrase that failed.
    fn text(&self) -> String {
        match self {
            Self::Told(_) => format!("Локальный Whisper: {}", self.words().chars().take(600).collect::<String>()),
            _ => self.words().to_owned(),
        }
    }
    /// Why recognition did not start. `was_ready`: the first message of the process had come before.
    fn cause(&self, was_ready: bool) -> Cause {
        match self {
            Self::Silent => Cause::NoAnswer,
            Self::Ended if !was_ready => Cause::DiedAtOnce,
            Self::Told(value) => cause_of(value),
            _ => Cause::Other,
        }
    }
}

/// What the journal keeps of a failed start: the words of the process, how it ended and the end of what it wrote into its
/// errors. A line that lost its beginning goes as a whole: the journal would not know the folder of the user by a half of it.
pub fn raw_text(words: &str, ended: Option<String>, errors: &str) -> String {
    let mut text: String = words.trim().chars().take(RAW_LIMIT).collect();
    if let Some(status) = ended {
        if !text.is_empty() { text.push(' '); }
        text.push_str(&format!("Процесс завершился: {status}."));
    }
    let errors = errors.trim();
    let room = RAW_LIMIT.saturating_sub(text.chars().count() + 1);
    let extra = errors.chars().count().saturating_sub(room);
    let from = errors.char_indices().nth(extra).map_or(errors.len(), |(place, _)| place);
    let (cut, mut kept) = errors.split_at(from);
    if !cut.is_empty() && !cut.ends_with('\n') { kept = kept.split_once('\n').map_or(kept, |(_, whole_lines)| whole_lines); }
    if !text.is_empty() && !kept.is_empty() { text.push(' '); }
    text + kept
}

/// The end of what a process writes into a pipe. Somebody has to read it all the time: a full pipe stops the writer.
pub struct Tail { end: Arc<Mutex<Vec<u8>>>, reader: Option<JoinHandle<()>> }

impl Tail {
    /// More than the journal keeps, so that the cut between two lines is made there.
    const KEPT: usize = 16 * 1024;

    pub fn read(mut pipe: impl Read + Send + 'static) -> Self {
        let end = Arc::new(Mutex::new(Vec::new()));
        let all = end.clone();
        let reader = thread::spawn(move || {
            let mut part = [0; 4096];
            loop {
                match pipe.read(&mut part) {
                    Ok(0) => break,
                    Ok(length) => {
                        let mut kept = all.lock().unwrap();
                        kept.extend_from_slice(&part[..length]);
                        let extra = kept.len().saturating_sub(Self::KEPT);
                        kept.drain(..extra);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
        Self { end, reader: Some(reader) }
    }

    /// What has come so far. After the end of the process this is all of it: the reader is given a moment to finish.
    pub fn text(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(1);
        while self.reader.as_ref().is_some_and(|reader| !reader.is_finished()) && Instant::now() < deadline { thread::sleep(Duration::from_millis(5)); }
        String::from_utf8_lossy(&self.end.lock().unwrap()).into_owned()
    }
}

/// How the process ended, if it did within `time`.
pub fn ended_within(child: &mut Child, time: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + time;
    loop {
        let ended = child.try_wait().ok().flatten();
        if ended.is_some() || Instant::now() >= deadline { return ended; }
        thread::sleep(Duration::from_millis(20));
    }
}
/// How long a process that is ending by itself, or was asked to, may take before it is stopped.
const LAST_MOMENT: Duration = Duration::from_secs(2);

type Reply = Result<Value, Trouble>;

pub struct Transcriber {
    child: Mutex<Child>,
    /// Why the process is of no more use, and how it ended, if it ended by itself.
    failed: Mutex<Option<(Trouble, Option<ExitStatus>)>>,
    /// Whole messages for the process, one after another. A thread of its own writes them: a process that hangs does not
    /// read either, and whoever wrote to it directly would wait without a limit.
    input: Sender<Vec<u8>>,
    output: [Mutex<Receiver<Reply>>; 2],
    errors: Tail,
    /// The one the warm-up has loaded.
    model: String,
    parallel: bool,
    reader: Option<JoinHandle<()>>,
    healthy: AtomicBool,
    notice: Option<String>,
    graphics_card: bool,
}

impl Transcriber {
    pub fn new(start: &Start) -> Result<Self, StartFailure> {
        let launch = launch_plan(start)?;
        let mut command = Command::new(start.python);
        command.args(arguments(start, launch.cuda.as_deref()));
        command.env("PYTHONUTF8", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = quiet(&mut command).spawn().map_err(|error| StartFailure { cause: Cause::NotStarted, raw: format!("{}: {error}", start.python.display()) })?;
        let mut stdin = child.stdin.take().expect("the input is a pipe");
        let (input, messages) = mpsc::channel::<Vec<u8>>();
        // Ends with the process, whose pipe breaks, or with the `Transcriber`, which holds the other end.
        thread::spawn(move || messages.iter().try_for_each(|message| stdin.write_all(&message)));
        let stdout = child.stdout.take().expect("the output is a pipe");
        let errors = Tail::read(child.stderr.take().expect("the errors are a pipe"));
        let (primary, first) = mpsc::sync_channel(2);
        let (secondary, second) = mpsc::sync_channel(2);
        let tx = [primary, secondary];
        let reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let read = (&mut reader).take(65_537).read_until(b'\n', &mut line);
                let response: Reply = match read {
                    Ok(0) => Err(Trouble::Ended),
                    Ok(_) if line.len() <= 65_536 && line.ends_with(b"\n") =>
                        serde_json::from_slice(&line).map_err(|_| Trouble::Unclear("Whisper вернул неверный формат ответа")),
                    Ok(_) => Err(Trouble::Unclear("Whisper превысил размер сообщения")),
                    Err(_) => Err(Trouble::Unclear("Не удалось прочитать ответ Whisper")),
                };
                let lane = match &response {
                    Ok(value) => value.get("lane").and_then(Value::as_u64).unwrap_or(0),
                    Err(trouble) => {
                        for sender in &tx { let _ = sender.try_send(Err(trouble.clone())); }
                        break;
                    }
                };
                if lane > 1 || tx[lane as usize].try_send(response).is_err() { break; }
            }
        });
        let mut worker = Self { child: Mutex::new(child), failed: Mutex::new(None), input,
            output: [Mutex::new(first), Mutex::new(second)], errors, model: String::new(), parallel: false,
            reader: Some(reader), healthy: AtomicBool::new(true), notice: launch.notice, graphics_card: false };
        let ready = worker.receive(&worker.output[0].lock().unwrap(), "ready", Duration::from_secs(15));
        let ready = ready.map_err(|trouble| worker.start_failure(&trouble, false))?;
        worker.graphics_card = runs_on_graphics_card(&ready);
        Ok(worker)
    }

    /// Why the start failed. The process has ended or been stopped by now, so what it wrote is complete.
    fn start_failure(&self, trouble: &Trouble, was_ready: bool) -> StartFailure {
        let ended = self.failed.lock().unwrap().as_ref().and_then(|(_, ended)| ended.map(|status| status.to_string()));
        StartFailure { cause: trouble.cause(was_ready), raw: raw_text(trouble.words(), ended, &self.errors.text()) }
    }
    /// Why the process fell after its warm-up. None: it works.
    pub fn failure(&self) -> Option<StartFailure> {
        let trouble = self.failed.lock().unwrap().as_ref().map(|(trouble, _)| trouble.clone())?;
        Some(self.start_failure(&trouble, true))
    }

    /// What the user should know about how recognition runs, such as running without the graphics card.
    pub fn notice(&self) -> Option<&str> { self.notice.as_deref() }

    /// Whether the worker runs on the graphics card: only there a phrase is decoded ahead of its pause.
    pub fn on_graphics_card(&self) -> bool { self.graphics_card }
    pub fn model(&self) -> &str { &self.model }

    pub fn parallel(&self) -> bool { self.parallel }
    pub fn healthy(&self) -> bool { self.healthy.load(Ordering::Acquire) }

    /// The process is of no more use and is stopped. `patience`: one that is ending by itself keeps its own exit code,
    /// which tells the journal why. The first trouble is the cause: the other lane only sees that the process is gone.
    fn fail(&self, trouble: &Trouble, patience: Duration) {
        // Whoever asks for the cause meanwhile waits here until the process has ended.
        let mut failed = self.failed.lock().unwrap();
        if failed.is_some() { return; }
        self.healthy.store(false, Ordering::Release);
        let mut child = self.child.lock().unwrap();
        let ended = ended_within(&mut child, patience);
        if ended.is_none() { let _ = child.kill(); }
        *failed = Some((trouble.clone(), ended));
    }

    fn receive(&self, receiver: &Receiver<Reply>, expected: &str, timeout: Duration) -> Reply {
        let reply = receiver.recv_timeout(timeout).unwrap_or_else(|error| Err(match error {
            mpsc::RecvTimeoutError::Timeout => Trouble::Silent,
            mpsc::RecvTimeoutError::Disconnected => Trouble::Ended,
        })).and_then(|value| if value.get("type").and_then(Value::as_str) == Some(expected) { Ok(value) } else { Err(Trouble::Told(value)) });
        if let Err(trouble) = &reply { self.fail(trouble, if matches!(trouble, Trouble::Ended) { LAST_MOMENT } else { Duration::ZERO }); }
        reply
    }

    fn request(&self, lane: usize, header: Value, data: &[u8], expected: &str, timeout: Duration) -> Reply {
        // Only one outstanding request per lane: the other source may ask while this one waits for its reply.
        let receiver = self.output[lane].lock().unwrap();
        if !self.healthy() { return Err(Trouble::Unclear("Перезапусти приложение, чтобы снова включить распознавание")); }
        // What a process that has ended cannot take needs no word here: the end of its output says so.
        let _ = self.input.send([format!("{header}\n").as_bytes(), data].concat());
        self.receive(&receiver, expected, timeout)
    }

    pub fn warmup(&mut self) -> Result<WarmupResult, StartFailure> {
        let reply = self.request(0, json!({"command":"warmup","parallel":self.graphics_card}), &[], "warmup", Duration::from_secs(90));
        let value = reply.map_err(|trouble| self.start_failure(&trouble, true))?;
        self.parallel = self.graphics_card && value["parallel"].as_bool().unwrap_or(false);
        let unclear = |words: &str| StartFailure { cause: Cause::Other, raw: words.into() };
        let mut result: WarmupResult = serde_json::from_value(value).map_err(|_| unclear("Whisper вернул неверные параметры прогрева"))?;
        result.graphics_card = self.graphics_card;
        if !result.load_seconds.is_finite() || !result.warmup_seconds.is_finite() || result.load_seconds < 0.0 || result.warmup_seconds < 0.0 {
            return Err(unclear("Whisper вернул некорректное время прогрева"));
        }
        self.model = result.model.clone();
        Ok(result)
    }

    /// `hint` lists names and terms the speakers are likely to use. `language` is the room's speech language.
    #[cfg(test)]
    pub fn transcribe(&self, samples: &[f32], hint: &str, language: SpeechLanguage) -> Result<Transcription, String> {
        self.transcribe_channel(false, samples, &[], hint, language)
    }

    pub fn transcribe_channel(&self, microphone: bool, samples: &[f32], playback: &[f32], hint: &str, language: SpeechLanguage) -> Result<Transcription, String> {
        let mut bytes = encode_audio(samples)?;
        let mut header = transcribe_header(samples.len(), hint, language);
        let lane = usize::from(self.parallel && microphone);
        if self.parallel { header["lane"] = json!(lane); }
        if microphone && !playback.is_empty() {
            if playback.len() > samples.len() + 12_000 || playback.iter().any(|s| !s.is_finite()) {
                return Err("Некорректный опорный звук".into());
            }
            header["playback"] = json!(playback.len());
            bytes.extend(playback.iter().flat_map(|x| x.to_le_bytes()));
        }
        let value = self.request(lane, header, &bytes, "result", Duration::from_secs(60)).map_err(|trouble| trouble.text())?;
        const WRONG: &str = "Whisper вернул неверную расшифровку";
        serde_json::from_value(value).map_err(|_| WRONG.to_string())
            .and_then(check_transcription).inspect_err(|_| self.fail(&Trouble::Unclear(WRONG), Duration::ZERO))
    }
}

impl Drop for Transcriber {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(|e| e.into_inner());
        if child.try_wait().ok().flatten().is_none() {
            let _ = self.input.send(format!("{}\n", json!({"command":"shutdown"})).into_bytes());
            if ended_within(child, LAST_MOMENT).is_none() { let _ = child.kill(); }
        }
        let _ = child.wait();
        for reader in [self.reader.take(), self.errors.reader.take()].into_iter().flatten() { let _ = reader.join(); }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::turbo::Graphics;
    #[test]
    fn encodes_binary_pcm_without_json_expansion() {
        assert_eq!(encode_audio(&[0.25, -0.5]).unwrap(), [0.25_f32.to_le_bytes(), (-0.5_f32).to_le_bytes()].concat());
    }
    #[test]
    #[ignore = "Runs the real Whisper worker. Needs WWT_TEST_PYTHON and WWT_TEST_SPEECH_F32 (16 kHz mono f32le). On Windows WWT_TEST_CUDA names the NVIDIA libraries; without them the worker runs on the processor. Optional: WWT_TEST_MODEL, WWT_TEST_MODELS (the folder of the app's own models), WWT_TEST_HINT, WWT_TEST_LANGUAGE (ru, en or ru+en; ru by default)."]
    fn a_recording_goes_through_phrase_splitting_and_whisper() {
        let (whisper, samples, hint, language) = real_whisper();
        let mut heard = 0;
        for phrase in crate::audio::split_phrases(&samples) {
            let result = whisper.transcribe(&phrase, &hint, language).unwrap();
            println!("PHRASE {:.1} s in {:.2} s | {} | {}", phrase.len() as f64 / crate::audio::SAMPLE_RATE as f64, result.seconds, result.language, result.text);
            heard += usize::from(!result.text.trim().is_empty());
        }
        assert!(heard > 0, "A recording with speech must produce text");
    }
    #[test]
    #[ignore = "Real CUDA model. Same WWT_TEST_* variables as a_recording_goes_through_phrase_splitting_and_whisper, with at least two distinct phrases."]
    fn parallel_replies_keep_their_source_and_match_solo_decoding() {
        let (whisper, samples, hint, language) = real_whisper();
        assert!(whisper.parallel());
        let parts = crate::audio::split_phrases(&samples);
        assert!(parts.len() >= 2);
        let single = |audio: &[f32]| whisper.transcribe(audio, &hint, language).unwrap().text;
        let expected = [single(&parts[0]), single(&parts[1])];
        assert_ne!(expected[0], expected[1]);
        for i in [0, 1] {
            std::thread::scope(|scope| {
                let mic = scope.spawn(|| whisper.transcribe_channel(true, &parts[i], &[], &hint, language).unwrap());
                assert_eq!(single(&parts[1-i]), expected[1-i]);
                assert_eq!(mic.join().unwrap().text, expected[i]);
            });
        }
        let echo = whisper.transcribe_channel(true, &parts[0], &parts[0], &hint, language).unwrap();
        assert!(echo.text.is_empty());
        assert_eq!(single(&parts[0]), expected[0]);
    }
    /// The real Whisper worker, the recording, the hint and the room language that the WWT_TEST_* variables name.
    fn real_whisper() -> (Transcriber, Vec<f32>, String, SpeechLanguage) {
        let variable = |name: &str| std::env::var(name).unwrap_or_default();
        let bytes = std::fs::read(variable("WWT_TEST_SPEECH_F32")).expect("WWT_TEST_SPEECH_F32 must name a recording");
        let samples: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let worker = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/whisper_worker.py");
        let or_auto = |name: &str| Some(variable(name)).filter(|value| !value.is_empty()).unwrap_or_else(|| "auto".into());
        let (python, cuda, models, model) = (PathBuf::from(variable("WWT_TEST_PYTHON")), or_auto("WWT_TEST_CUDA"), variable("WWT_TEST_MODELS"), or_auto("WWT_TEST_MODEL"));
        // The set that prepare-whisper.ps1 made has its mark beside the Python.
        let built_in = python.with_file_name("set.json").is_file();
        let mut whisper = Transcriber::new(&Start { python: &python, built_in, cache: &std::env::temp_dir().join("wwt-whisper-cache"), worker: &worker,
            cuda: &cuda, graphics: None, models: Some(Path::new(&models)).filter(|folder| !folder.as_os_str().is_empty()), model: &model }).unwrap();
        let loaded = whisper.warmup().unwrap();
        println!("model: {} (loaded in {:.1} s), on the graphics card: {}, notice: {:?}", loaded.model,
            loaded.load_seconds + loaded.warmup_seconds, whisper.on_graphics_card(), whisper.notice());
        assert!(!loaded.model.is_empty(), "The worker must report the model it loaded");
        let language = match variable("WWT_TEST_LANGUAGE").as_str() { "en" => SpeechLanguage::En, "ru+en" => SpeechLanguage::RuEn, _ => SpeechLanguage::Ru };
        (whisper, samples, variable("WWT_TEST_HINT"), language)
    }
    #[test]
    #[ignore = "Runs the real Whisper worker on the recording of WWT_TEST_SPEECH_F32, which must hold a phrase shorter than 5 s with a second of silence around it. The variables are those of a_recording_goes_through_phrase_splitting_and_whisper."]
    fn an_early_copy_reads_as_its_closed_phrase() {
        let (whisper, samples, hint, language) = real_whisper();
        // Capitals and punctuation may differ between two runs of Whisper; the words may not.
        let words = |text: &str| text.to_lowercase().chars().filter(|letter| letter.is_alphanumeric() || letter.is_whitespace())
            .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let mut compared = 0;
        for (phrase, copy) in crate::audio::split_phrases_with_copies(&samples) {
            let Some(copy) = copy else { continue };
            let early = whisper.transcribe(&copy, &hint, language).unwrap();
            let closed = whisper.transcribe(&phrase, &hint, language).unwrap();
            println!("EARLY {:.2} s | {} || CLOSED {:.2} s | {}", early.seconds, early.text, closed.seconds, closed.text);
            assert_eq!(words(&early.text), words(&closed.text));
            compared += 1;
        }
        assert!(compared > 0, "No phrase of the recording closed with an early copy");
    }
    #[test]
    fn the_worker_tells_whether_it_runs_on_the_graphics_card() {
        assert!(runs_on_graphics_card(&json!({"type":"ready","engine":"faster-whisper","device":"cuda","model":"auto"})));
        assert!(!runs_on_graphics_card(&json!({"type":"ready","device":"cpu"})));
        assert!(!runs_on_graphics_card(&json!({"type":"ready"})));
    }
    #[test]
    fn the_longest_phrase_from_the_splitter_fits_one_request() {
        assert!(encode_audio(&vec![0.1; crate::audio::MAX_FRAMES]).is_ok());
    }
    #[test]
    fn terms_travel_with_the_request_only_when_present() {
        assert_eq!(transcribe_header(16000, " \n", SpeechLanguage::Ru), json!({"command":"transcribe","samples":16000,"language":"ru"}));
        assert_eq!(transcribe_header(16000, " SSR, метатеги \n", SpeechLanguage::Ru),
            json!({"command":"transcribe","samples":16000,"hint":"SSR, метатеги","language":"ru"}));
    }
    #[test]
    fn the_room_language_travels_with_every_phrase() {
        assert_eq!(transcribe_header(16000, "", SpeechLanguage::En)["language"], "en");
        assert_eq!(transcribe_header(16000, "", SpeechLanguage::RuEn)["language"], "ru+en");
    }
    #[test]
    fn the_longest_allowed_hint_fits_the_worker_header_limit() {
        // The worker refuses header lines above 4096 bytes. A control character is the costliest to escape.
        let header = transcribe_header(320000, &"\u{1}".repeat(400), SpeechLanguage::RuEn).to_string();
        assert!(header.len() < 4096, "{} bytes", header.len());
    }
    #[test]
    fn the_terms_of_a_room_and_of_the_settings_together_fit_the_worker_header_limit() {
        // The longest of each, in letters of four bytes. The lane and the length of the output sound add up to 30 bytes.
        let hint = crate::core::recognition_hint(&"🙂".repeat(400), &"😀".repeat(400));
        assert_eq!(hint.chars().count(), 802);
        let header = transcribe_header(320000, &hint, SpeechLanguage::RuEn).to_string();
        assert!(header.len() < 4096 - 64, "{} bytes", header.len());
    }
    #[test]
    fn a_result_without_a_known_language_is_refused() {
        let result = |language: &str| Transcription { text: "Hello".into(), seconds: 0.5, language: language.into() };
        for language in ["de", ""] {
            assert_eq!(check_transcription(result(language)).unwrap_err(), "Whisper вернул неизвестный язык фразы", "{language}");
        }
        assert_eq!(check_transcription(result("en")).unwrap().language, "en");
        // The earlier checks of a result stay.
        assert!(check_transcription(Transcription { seconds: f64::NAN, ..result("ru") }).is_err());
        assert!(check_transcription(Transcription { text: "а".repeat(50001), ..result("ru") }).is_err());
    }
    #[test]
    fn rejects_nonfinite_and_oversized_audio() {
        assert!(encode_audio(&[f32::INFINITY]).is_err());
        assert!(encode_audio(&vec![0.1; 320001]).is_err());
    }
    /// The command line of a start, its arguments divided by `|`.
    fn line(start: &Start, cuda: Option<&str>) -> String {
        arguments(start, cuda.map(Path::new)).iter().map(|part| part.to_string_lossy().into_owned()).collect::<Vec<_>>().join("|")
    }
    #[test]
    fn the_built_in_python_keeps_its_compiled_files_out_of_the_app() {
        let built_in = Start { python: Path::new("python"), built_in: true, cache: Path::new("cache"), worker: Path::new("worker.py"),
            cuda: "auto", graphics: None, models: Some(Path::new("models")), model: " auto " };
        assert_eq!(line(&built_in, None), "-X|utf8|-X|pycache_prefix=cache|-u|worker.py|--models-dir|models|--model|auto");
        // One's own Python starts as before, only with the folder of models.
        let own = Start { built_in: false, ..built_in };
        assert_eq!(line(&own, None), "-X|utf8|-u|worker.py|--models-dir|models|--model|auto");
        assert_eq!(line(&own, Some("nvidia")), "-X|utf8|-u|worker.py|--cuda-lib-dir|nvidia|--models-dir|models|--model|auto");
        let linux = Start { models: None, ..own };
        assert_eq!(line(&linux, None), "-X|utf8|-u|worker.py|--model|auto");
        // With the libraries of the app the worker checks the card itself and tries these ways.
        let graphics = Graphics { folder: "libraries".into(), ways: "int8_float16,int8_float32".into() };
        let turbo = Start { graphics: Some(&graphics), ..built_in };
        assert_eq!(line(&turbo, Some("libraries")),
            "-X|utf8|-X|pycache_prefix=cache|-u|worker.py|--cuda-lib-dir|libraries|--models-dir|models|--model|auto|--ways|int8_float16,int8_float32");
    }
    #[test]
    fn turbo_runs_on_the_libraries_of_the_app_and_does_not_read_the_folder_of_the_settings() {
        let python = std::env::current_exe().unwrap();
        let worker = bundled_worker();
        // This folder has neither all the libraries of one's own folder nor has to: `turbo.rs` has looked at them.
        let graphics = Graphics { folder: "libraries of the app".into(), ways: "int8_float16".into() };
        for cuda in ["auto", "a folder of one's own"] {
            let turbo = Start { graphics: Some(&graphics), ..start_with(&python, &worker, cuda) };
            assert_eq!(launch_plan(&turbo), Ok(Launch { cuda: Some("libraries of the app".into()), notice: None }), "{cuda}");
        }
        let lost = scratch("python").join("python.exe");
        let turbo = Start { graphics: Some(&graphics), ..start_with(&lost, &worker, "auto") };
        assert_eq!(launch_plan(&turbo).unwrap_err().cause, Cause::NoPython);
    }
    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("wwt-launch-{name}-{:032x}", rand::random::<u128>()))
    }
    fn bundled_worker() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/whisper_worker.py") }
    fn start_with<'a>(python: &'a Path, worker: &'a Path, cuda: &'a str) -> Start<'a> {
        Start { python, built_in: false, cache: Path::new("cache"), worker, cuda, graphics: None, models: None, model: "auto" }
    }
    /// What the app does about a start with this Python, worker and folder with the NVIDIA libraries.
    fn plan(python: &Path, worker: &Path, cuda: &str) -> Result<Launch, StartFailure> { launch_plan(&start_with(python, worker, cuda)) }
    /// A program that stands in for Python: a command file in Windows, a script of `sh` elsewhere. It lies alone in a new folder.
    pub fn stand_in(windows: &str, elsewhere: &str) -> PathBuf {
        let folder = scratch("stand-in");
        std::fs::create_dir_all(&folder).unwrap();
        if cfg!(windows) {
            let program = folder.join("python.cmd");
            std::fs::write(&program, windows.replace('\n', "\r\n")).unwrap();
            return program;
        }
        // Another process writes the file: a program that a test beside starts would get it open as well, and Linux does
        // not run a file that is open for writing.
        let program = folder.join("python");
        let mut writer = Command::new("sh").args(["-c", r#"cat > "$0" && chmod +x "$0""#]).arg(&program).stdin(Stdio::piped()).spawn().unwrap();
        writer.stdin.take().unwrap().write_all(elsewhere.as_bytes()).unwrap();
        assert!(writer.wait().unwrap().success());
        program
    }
    /// Why the warm-up of a stand-in failed. It has said that it is ready before.
    fn warmup_failure(windows: &str, elsewhere: &str) -> StartFailure {
        let program = stand_in(windows, elsewhere);
        let started = Transcriber::new(&start_with(&program, &bundled_worker(), "auto"));
        let failure = started.expect("it says that it is ready").warmup().unwrap_err();
        std::fs::remove_dir_all(program.parent().unwrap()).unwrap();
        failure
    }
    #[test]
    fn what_the_process_wrote_before_its_end_goes_to_the_journal() {
        // The file of these tests stands in for Python: it does not know the key `-X`, says so and ends at once.
        let failure = Transcriber::new(&start_with(&std::env::current_exe().unwrap(), &bundled_worker(), "auto")).err().unwrap();
        assert_eq!(failure.cause, Cause::DiedAtOnce);
        assert!(failure.raw.contains("101") && failure.raw.contains('X'), "{}", failure.raw);
    }
    #[test]
    fn a_process_that_writes_many_errors_is_not_held_up_by_them() {
        // More than a pipe holds before the first message, and the reason at the very end.
        let failure = warmup_failure(
            "@echo off\nfor /L %%i in (1,1,1500) do echo 0123456789012345678901234567890123456789012345678901234567890123456789 1>&2\necho {\"type\":\"ready\"}\nset /p line=\necho the last words 1>&2\nexit 7\n",
            "#!/bin/sh\ni=0\nwhile [ $i -lt 1500 ]; do echo 0123456789012345678901234567890123456789012345678901234567890123456789 >&2; i=$((i+1)); done\necho '{\"type\":\"ready\"}'\nread line\necho the last words >&2\nexit 7\n");
        assert_eq!(failure.cause, Cause::Other, "it was ready, so its files are there");
        assert!(failure.raw.contains('7') && failure.raw.ends_with("the last words"), "{}", failure.raw);
        assert!(failure.raw.chars().count() <= crate::journal::RAW_LIMIT, "the journal would cut the end off");
    }
    #[test]
    fn the_worker_names_the_cause_itself() {
        let told = r#"{"type":"error","code":"no_memory","model":"medium","own":false,"message":"mkl_malloc: failed to allocate memory"}"#;
        let failure = warmup_failure(
            &format!("@echo off\necho {{\"type\":\"ready\"}}\nset /p line=\necho {told}\n"),
            &format!("#!/bin/sh\necho '{{\"type\":\"ready\"}}'\nread line\necho '{told}'\n"));
        assert_eq!(failure.cause, Cause::NoMemory { model: "medium".into(), own: false });
        assert!(failure.raw.starts_with("mkl_malloc: failed to allocate memory"), "{}", failure.raw);
    }
    /// Runs `ask` on a stand-in that is ready and warm, and does this after the line of the next request.
    fn with_a_warm_worker(windows: &str, elsewhere: &str, ask: impl Fn(&Transcriber)) {
        const READY: &str = r#"{"type":"ready","device":"cuda"}"#;
        const WARM: &str = r#"{"type":"warmup","load_seconds":2,"warmup_seconds":1,"model":"large-v3-turbo","way":"int8_float16"}"#;
        let program = stand_in(
            &format!("@echo off\necho {READY}\nset /p line=\necho {WARM}\nset /p line=\n{windows}\n"),
            &format!("#!/bin/sh\necho '{READY}'\nread line\necho '{WARM}'\nread line\n{elsewhere}\n"));
        let mut worker = Transcriber::new(&start_with(&program, &bundled_worker(), "auto")).expect("it says that it is ready");
        let warmup = worker.warmup().expect("it says that it is warm");
        assert_eq!((warmup.graphics_card, warmup.way.as_deref(), worker.model()), (true, Some("int8_float16"), "large-v3-turbo"));
        assert_eq!(worker.failure(), None, "it works");
        ask(&worker);
        drop(worker);
        std::fs::remove_dir_all(program.parent().unwrap()).unwrap();
    }
    #[test]
    fn a_worker_that_fell_in_the_middle_of_listening_leaves_the_cause() {
        let told = r#"{"type":"error","code":"card_memory","message":"CUDA failed with error out of memory"}"#;
        with_a_warm_worker(&format!("echo {told}"), &format!("echo '{told}'"), |worker| {
            let words = worker.transcribe(&[0.0; 16], "", SpeechLanguage::Ru).unwrap_err();
            assert_eq!(words, "Локальный Whisper: CUDA failed with error out of memory");
            let failure = worker.failure().expect("the process is stopped");
            assert_eq!(failure.cause, Cause::CardMemory);
            assert!(failure.raw.starts_with("CUDA failed with error out of memory"), "{}", failure.raw);
            // What comes later does not hide the first cause.
            worker.transcribe(&[0.0; 16], "", SpeechLanguage::Ru).unwrap_err();
            assert_eq!(worker.failure().unwrap().cause, Cause::CardMemory);
            // Neither does the other lane, which only sees that the process is gone.
            worker.fail(&Trouble::Ended, Duration::ZERO);
            assert_eq!(worker.failure().unwrap().cause, Cause::CardMemory);
        });
    }
    #[test]
    fn a_worker_that_is_silent_or_gone_has_a_cause_too() {
        let ask = |worker: &Transcriber| worker.request(0, json!({"command":"transcribe"}), &[], "result", Duration::from_millis(300)).unwrap_err();
        with_a_warm_worker(":wait\nset /p line=\ngoto wait", "while read line; do :; done", |worker| {
            assert!(matches!(ask(worker), Trouble::Silent));
            assert_eq!(worker.failure().unwrap().cause, Cause::NoAnswer);
        });
        with_a_warm_worker("echo the driver has been reset 1>&2\nexit 7", "echo the driver has been reset >&2\nexit 7", |worker| {
            assert!(matches!(ask(worker), Trouble::Ended));
            let failure = worker.failure().unwrap();
            assert_eq!(failure.cause, Cause::Other);
            assert!(failure.raw.contains("7") && failure.raw.ends_with("the driver has been reset"), "{}", failure.raw);
        });
    }
    #[test]
    fn a_worker_that_does_not_even_read_holds_nobody() {
        // It neither reads the sound nor says anything, and ends by itself much later than the test waits.
        with_a_warm_worker("for /l %%i in (1,1,30000000) do rem", "exec sleep 30", |worker| {
            let asked = Instant::now();
            let sound = vec![0; 4_000_000]; // more than any pipe takes at once
            let trouble = worker.request(0, json!({"command":"transcribe"}), &sound, "result", Duration::from_millis(300)).unwrap_err();
            assert!(matches!(trouble, Trouble::Silent), "{trouble:?}");
            assert!(asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
            assert_eq!(worker.failure().unwrap().cause, Cause::NoAnswer);
        });
    }
    #[test]
    fn a_process_nobody_needs_any_more_is_asked_to_end() {
        let heard = scratch("last-word");
        with_a_warm_worker(&format!("echo %line%> \"{}\"", heard.display()), &format!("echo \"$line\" > '{}'", heard.display()), |_| {});
        assert_eq!(std::fs::read_to_string(&heard).unwrap().trim(), r#"{"command":"shutdown"}"#);
        std::fs::remove_file(heard).unwrap();
    }
    #[test]
    fn a_process_that_says_nothing_of_the_kind_has_a_cause_too() {
        assert_eq!(Trouble::Silent.cause(false), Cause::NoAnswer);
        assert_eq!(Trouble::Silent.cause(true), Cause::NoAnswer);
        assert_eq!(Trouble::Ended.cause(false), Cause::DiedAtOnce);
        assert_eq!(Trouble::Ended.cause(true), Cause::Other);
        assert_eq!(Trouble::Unclear("Whisper вернул неверный формат ответа").cause(false), Cause::Other);
        assert_eq!(Trouble::Told(json!({"type":"error","code":"no_library"})).cause(true), Cause::NoLibrary);
        assert_eq!(Trouble::Told(json!({"type":"ready"})).cause(true), Cause::Other);
    }
    #[test]
    fn a_phrase_that_failed_is_told_in_the_words_of_before() {
        assert_eq!(Trouble::Silent.text(), "Истекло время ожидания локального Whisper");
        assert_eq!(Trouble::Ended.text(), "Локальный процесс Whisper завершился");
        assert_eq!(Trouble::Unclear("Whisper превысил размер сообщения").text(), "Whisper превысил размер сообщения");
        assert_eq!(Trouble::Told(json!({"type":"error","message":"я".repeat(700)})).text(), format!("Локальный Whisper: {}", "я".repeat(600)));
        assert_eq!(Trouble::Told(json!({"type":"ready"})).text(), "Локальный Whisper: Неожиданный ответ локального Whisper");
    }
    #[test]
    fn the_journal_keeps_the_end_of_long_errors_from_the_start_of_a_line() {
        let limit = crate::journal::RAW_LIMIT;
        let errors = format!("{}\nTraceback\n  File \"x.py\"\nModuleNotFoundError: No module named 'numpy'\n", "я".repeat(limit));
        let raw = raw_text("", Some("exit code: 3".into()), &errors);
        assert_eq!(raw, "Процесс завершился: exit code: 3. Traceback\n  File \"x.py\"\nModuleNotFoundError: No module named 'numpy'");
        // Nothing is lost while there is room.
        assert_eq!(raw_text("нет модели", None, " \n"), "нет модели");
        assert_eq!(raw_text("нет модели", None, "предупреждение\n"), "нет модели предупреждение");
        // Letters, not bytes, and never more than the journal keeps.
        let words = "ю".repeat(limit - 10);
        assert_eq!(raw_text(&words, None, &"я\n".repeat(limit)).chars().count(), limit - 10 + 1 + 9);
        assert_eq!(raw_text(&"ю".repeat(limit + 50), None, "ошибка").chars().count(), limit);
    }
    #[cfg(windows)]
    #[test]
    fn without_a_chosen_nvidia_folder_nothing_is_said_about_the_graphics_card() {
        for word in ["auto", " Auto "] {
            assert_eq!(plan(&std::env::current_exe().unwrap(), &bundled_worker(), word), Ok(Launch { cuda: None, notice: None }), "{word:?}");
        }
    }
    #[cfg(windows)]
    #[test]
    fn without_the_nvidia_libraries_recognition_starts_on_the_processor_and_names_the_folder_to_fix() {
        // A reinstall that wipes the settings brings back a default folder that may not exist.
        let python = std::env::current_exe().unwrap();
        let missing = scratch("missing");
        let empty = scratch("empty");
        std::fs::create_dir_all(&empty).unwrap();
        // Whisper needs both libraries on the graphics card.
        let partial = scratch("partial");
        std::fs::create_dir_all(partial.join("nvidia/cublas/bin")).unwrap();
        let launches = [&missing, &empty, &partial].map(|folder| plan(&python, &bundled_worker(), folder.to_str().unwrap()));
        std::fs::remove_dir_all(&empty).unwrap();
        std::fs::remove_dir_all(&partial).unwrap();
        for (folder, launch) in [&missing, &empty, &partial].into_iter().zip(launches) {
            let launch = launch.unwrap();
            assert_eq!(launch.cuda, None);
            let notice = launch.notice.expect("the user must learn why the graphics card is not used");
            assert!(notice.contains(&folder.display().to_string()), "{notice}");
            assert!(notice.contains("«Папка с библиотеками NVIDIA»"), "{notice}");
        }
    }
    #[cfg(windows)]
    #[test]
    fn a_folder_with_the_nvidia_libraries_starts_recognition_on_the_graphics_card() {
        let python = std::env::current_exe().unwrap();
        let cuda = scratch("cuda");
        for name in ["cublas", "cudnn"] { std::fs::create_dir_all(cuda.join("nvidia").join(name).join("bin")).unwrap(); }
        let launch = plan(&python, &bundled_worker(), cuda.to_str().unwrap());
        std::fs::remove_dir_all(&cuda).unwrap();
        assert_eq!(launch, Ok(Launch { cuda: Some(cuda), notice: None }));
    }
    #[test]
    fn a_missing_python_or_worker_is_named_in_the_message() {
        let python = std::env::current_exe().unwrap();
        let lost_python = scratch("python").join("python.exe");
        let lost_worker = scratch("worker").join("whisper_worker.py");
        let failure = |cause, path: &Path| Err(StartFailure { cause, raw: path.display().to_string() });
        assert_eq!(plan(&lost_python, &bundled_worker(), "auto"), failure(Cause::NoPython, &lost_python));
        assert_eq!(plan(&python, &lost_worker, "auto"), failure(Cause::NoWorker, &lost_worker));
    }
    /// Windows has one error mode for the whole process. A test that clears it waits for the other one: in between Windows
    /// would show a window about the broken program, and all the tests would wait until somebody closes it.
    #[cfg(windows)]
    static ERROR_MODE: Mutex<()> = Mutex::new(());
    #[cfg(windows)]
    #[test]
    fn a_file_windows_does_not_start_is_told_apart_from_a_lost_one() {
        let _alone = ERROR_MODE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = scratch("not-a-program");
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("python.exe");
        std::fs::write(&program, "not a program").unwrap();
        let failure = Transcriber::new(&start_with(&program, &bundled_worker(), "auto")).err().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(failure.cause, Cause::NotStarted);
        // The number depends on what is in the file.
        assert!(failure.raw.starts_with(&program.display().to_string()) && failure.raw.contains("os error"), "{}", failure.raw);
    }
    /// A program of Windows stands in for a Python without its python314.dll: one library in it gets a name that nothing has.
    #[cfg(windows)]
    #[test]
    fn a_python_without_a_library_ends_at_once_and_windows_shows_nothing() {
        let _alone = ERROR_MODE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // The mode is inherited, and some shells have it already.
        unsafe { SetErrorMode(THREAD_ERROR_MODE(0)) };
        let mut program = std::fs::read(r"C:\Windows\System32\where.exe").unwrap();
        let name = program.windows(11).position(|part| part == b"VERSION.dll").unwrap();
        program[name..name + 7].copy_from_slice(b"NOWHERE");
        let folder = scratch("no-library");
        std::fs::create_dir_all(&folder).unwrap();
        let python = folder.join("python.exe");
        std::fs::write(&python, program).unwrap();
        let failure = Transcriber::new(&start_with(&python, &bundled_worker(), "auto")).err().unwrap();
        // The system may hold the file of a program for a moment after its end.
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(failure.cause, Cause::DiedAtOnce, "{}", failure.raw);
    }
}
