use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use serde_json::{json, Value};
use crate::core::SpeechLanguage;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WarmupResult {
    pub load_seconds: f64,
    pub warmup_seconds: f64,
    /// The model that was actually loaded: the automatic choice depends on what is downloaded.
    #[serde(default)]
    pub model: String,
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

/// How the worker starts.
#[derive(Debug, PartialEq)]
struct Launch<'a> {
    /// The folder with the NVIDIA libraries. Without it the worker runs on the processor.
    cuda: Option<&'a Path>,
    /// What the user should know about how recognition runs.
    notice: Option<String>,
}

/// The start of the notice shown when recognition runs without the graphics card.
pub const PROCESSOR_NOTICE: &str = "Распознавание идёт на процессоре, медленнее обычного.";

fn launch_plan<'a>(python_path: &Path, worker_path: &Path, cuda_lib_dir: &'a Path) -> Result<Launch<'a>, String> {
    #[cfg(target_os = "linux")]
    if !python_path.is_file() || !worker_path.is_file() {
        return Err("Для расшифровки установи Whisper командой while-we-talk-setup-whisper и перезапусти приложение.".into());
    }
    if !python_path.is_file() {
        return Err(format!("Не найден Python для Whisper: {}. Укажи верный путь: «Настройки» → «Программы и распознавание» → «Распознавание речи» → «Python для Whisper».", python_path.display()));
    }
    if !worker_path.is_file() {
        return Err(format!("Не найден модуль распознавания: {}. Переустанови While We Talk.", worker_path.display()));
    }
    // Linux runs Whisper on the processor.
    if cfg!(target_os = "linux") { return Ok(Launch { cuda: None, notice: None }); }
    // The worker loads exactly these folders. A moved or empty folder must not switch recognition off.
    if ["cublas", "cudnn"].iter().all(|name| cuda_lib_dir.join("nvidia").join(name).join("bin").is_dir()) {
        return Ok(Launch { cuda: Some(cuda_lib_dir), notice: None });
    }
    Ok(Launch { cuda: None, notice: Some(format!("{PROCESSOR_NOTICE} Библиотеки NVIDIA не найдены в папке {}. Укажи верную папку: «Настройки» → «Программы и распознавание» → «Распознавание речи» → «Папка с библиотеками NVIDIA».", cuda_lib_dir.display())) })
}

/// Whether the worker's first message says that it runs on the graphics card.
fn runs_on_graphics_card(ready: &Value) -> bool {
    ready.get("device").and_then(Value::as_str) == Some("cuda")
}

type Reply = Result<Value, String>;

pub struct Transcriber {
    child: Mutex<Child>,
    input: Mutex<BufWriter<ChildStdin>>,
    output: [Mutex<Receiver<Reply>>; 2],
    parallel: bool,
    reader: Option<JoinHandle<()>>,
    healthy: AtomicBool,
    notice: Option<String>,
    graphics_card: bool,
}

impl Transcriber {
    /// `model` is "auto", a Whisper model name or a folder with a converted model.
    pub fn new(python_path: &Path, worker_path: &Path, cuda_lib_dir: &Path, model: &str) -> Result<Self, String> {
        let launch = launch_plan(python_path, worker_path, cuda_lib_dir)?;
        let mut command = Command::new(python_path);
        command.args(["-X", "utf8", "-u"]).arg(worker_path);
        if let Some(folder) = launch.cuda { command.arg("--cuda-lib-dir").arg(folder); }
        command.arg("--model").arg(model.trim());
        command.env("PYTHONUTF8", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command.spawn().map_err(|e| format!("Не удалось запустить локальный Whisper: {e}"))?;
        let input = BufWriter::new(child.stdin.take().ok_or("Нет входного канала Whisper")?);
        let stdout = child.stdout.take().ok_or("Нет выходного канала Whisper")?;
        let (primary, first) = mpsc::sync_channel(2);
        let (secondary, second) = mpsc::sync_channel(2);
        let tx = [primary, secondary];
        let reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let read = (&mut reader).take(65_537).read_until(b'\n', &mut line);
                let response: Reply = match read {
                    Ok(0) => Err("Локальный процесс Whisper завершился".to_string()),
                    Ok(_) if line.len() <= 65_536 && line.ends_with(b"\n") =>
                        serde_json::from_slice(&line).map_err(|_| "Whisper вернул неверный формат ответа".to_string()),
                    Ok(_) => Err("Whisper превысил размер сообщения".to_string()),
                    Err(_) => Err("Не удалось прочитать ответ Whisper".to_string()),
                };
                let lane = match &response {
                    Ok(value) => value.get("lane").and_then(Value::as_u64).unwrap_or(0),
                    Err(error) => {
                        for sender in &tx { let _ = sender.try_send(Err(error.clone())); }
                        break;
                    }
                };
                if lane > 1 || tx[lane as usize].try_send(response).is_err() { break; }
            }
        });
        let mut worker = Self { child: Mutex::new(child), input: Mutex::new(input),
            output: [Mutex::new(first), Mutex::new(second)], parallel: false,
            reader: Some(reader), healthy: AtomicBool::new(true), notice: launch.notice, graphics_card: false };
        let ready = worker.receive(&worker.output[0].lock().unwrap(), "ready", Duration::from_secs(15))?;
        worker.graphics_card = runs_on_graphics_card(&ready);
        Ok(worker)
    }

    /// What the user should know about how recognition runs, such as running without the graphics card.
    pub fn notice(&self) -> Option<&str> { self.notice.as_deref() }

    /// Whether the worker runs on the graphics card: only there a phrase is decoded ahead of its pause.
    pub fn on_graphics_card(&self) -> bool { self.graphics_card }

    pub fn parallel(&self) -> bool { self.parallel }
    pub fn healthy(&self) -> bool { self.healthy.load(Ordering::Acquire) }

    fn fail(&self) {
        if self.healthy.swap(false, Ordering::AcqRel) {
            let _ = self.child.lock().unwrap().kill();
        }
    }

    fn receive(&self, receiver: &Receiver<Reply>, expected: &str, timeout: Duration) -> Reply {
        let reply = receiver.recv_timeout(timeout).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => "Истекло время ожидания локального Whisper".to_string(),
            mpsc::RecvTimeoutError::Disconnected => "Локальный процесс Whisper завершился".to_string(),
        }).and_then(|value| value);
        match reply {
            Ok(value) if value.get("type").and_then(Value::as_str) == Some(expected) => Ok(value),
            Ok(value) => {
                self.fail();
                let message = value.get("message").and_then(Value::as_str).unwrap_or("Неожиданный ответ локального Whisper");
                Err(format!("Локальный Whisper: {}", message.chars().take(600).collect::<String>()))
            }
            Err(error) => { self.fail(); Err(error) }
        }
    }

    fn request(&self, lane: usize, header: Value, data: &[u8], expected: &str, timeout: Duration) -> Reply {
        // Only one outstanding request per lane. Lock the pipe for the complete
        // frame, then let the other source write while this one waits for its reply.
        let receiver = self.output[lane].lock().unwrap();
        if !self.healthy() { return Err("Перезапусти приложение, чтобы снова включить распознавание".into()); }
        let sent = (|| -> std::io::Result<()> {
            let mut input = self.input.lock().unwrap();
            writeln!(input, "{header}")?;
            input.write_all(data)?;
            input.flush()
        })();
        if sent.is_err() {
            self.fail();
            return Err("Не удалось передать звук в локальный Whisper".into());
        }
        self.receive(&receiver, expected, timeout)
    }

    pub fn warmup(&mut self) -> Result<WarmupResult, String> {
        let value = self.request(0, json!({"command":"warmup","parallel":self.graphics_card}), &[], "warmup", Duration::from_secs(90))?;
        self.parallel = self.graphics_card && value["parallel"].as_bool().unwrap_or(false);
        let result: WarmupResult = serde_json::from_value(value).map_err(|_| "Whisper вернул неверные параметры прогрева")?;
        if !result.load_seconds.is_finite() || !result.warmup_seconds.is_finite() || result.load_seconds < 0.0 || result.warmup_seconds < 0.0 {
            return Err("Whisper вернул некорректное время прогрева".into());
        }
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
        let value = self.request(lane, header, &bytes, "result", Duration::from_secs(60))?;
        serde_json::from_value(value).map_err(|_| "Whisper вернул неверную расшифровку".to_string())
            .and_then(check_transcription).inspect_err(|_| self.fail())
    }
}

impl Drop for Transcriber {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(|e| e.into_inner());
        let input = self.input.get_mut().unwrap_or_else(|e| e.into_inner());
        if child.try_wait().ok().flatten().is_none() {
            let _ = writeln!(input, "{}", json!({"command":"shutdown"}));
            let _ = input.flush();
            let deadline = Instant::now() + Duration::from_secs(2);
            while child.try_wait().ok().flatten().is_none() && Instant::now() < deadline { thread::sleep(Duration::from_millis(20)); }
            let _ = child.kill();
        }
        let _ = child.wait();
        if let Some(reader) = self.reader.take() { let _ = reader.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_binary_pcm_without_json_expansion() {
        assert_eq!(encode_audio(&[0.25, -0.5]).unwrap(), [0.25_f32.to_le_bytes(), (-0.5_f32).to_le_bytes()].concat());
    }
    #[test]
    #[ignore = "Runs the real Whisper worker. Needs WWT_TEST_PYTHON and WWT_TEST_SPEECH_F32 (16 kHz mono f32le). On Windows WWT_TEST_CUDA names the NVIDIA libraries; without them the worker runs on the processor. Optional: WWT_TEST_MODEL, WWT_TEST_HINT, WWT_TEST_LANGUAGE (ru, en or ru+en; ru by default)."]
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
        let model = Some(variable("WWT_TEST_MODEL")).filter(|model| !model.is_empty()).unwrap_or_else(|| "auto".into());
        let mut whisper = Transcriber::new(Path::new(&variable("WWT_TEST_PYTHON")), &worker, Path::new(&variable("WWT_TEST_CUDA")), &model).unwrap();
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
    #[cfg(windows)]
    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("wwt-launch-{name}-{:032x}", rand::random::<u128>()))
    }
    #[cfg(windows)]
    fn bundled_worker() -> std::path::PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/whisper_worker.py") }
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
        let launches = [&missing, &empty, &partial].map(|folder| launch_plan(&python, &bundled_worker(), folder));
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
        let launch = launch_plan(&python, &bundled_worker(), &cuda);
        std::fs::remove_dir_all(&cuda).unwrap();
        assert_eq!(launch, Ok(Launch { cuda: Some(cuda.as_path()), notice: None }));
    }
    #[cfg(windows)]
    #[test]
    fn a_missing_python_or_worker_is_named_in_the_message() {
        let python = std::env::current_exe().unwrap();
        let cuda = scratch("cuda");
        let lost_python = scratch("python").join("python.exe");
        let error = launch_plan(&lost_python, &bundled_worker(), &cuda).unwrap_err();
        assert!(error.contains(&lost_python.display().to_string()) && error.contains("«Python для Whisper»"), "{error}");
        let lost_worker = scratch("worker").join("whisper_worker.py");
        let error = launch_plan(&python, &lost_worker, &cuda).unwrap_err();
        assert!(error.contains(&lost_worker.display().to_string()), "{error}");
    }
}
