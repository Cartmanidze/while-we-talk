# Надёжная расшифровка, быстрый ответ и клавиши окна — план работ

> **Для исполнителя:** обязательный навык — superpowers:subagent-driven-development (рекомендуется) или superpowers:executing-plans. Шаги отмечаются флажками (`- [ ]`).

**Цель:** слушание больше не выключается само из-за одного сбоя. Каждая неполадка видна сразу и пишется в журнал на диске. Главная кнопка даёт короткий ответ без размышления. Слушание можно включить во время ответа. Ctrl+Alt+W выводит окно вперёд, F1 открывает список всех клавиш.

**Устройство:**
- Очередь от звука к приложению становится без предела.
- Очередь к Whisper (`early.rs`) больше не отказывает фразам. Она считает фразы и их звук, держит не больше 5 минут звука и ставит пометки «[Возможен пропуск речи]».
- Новый модуль `listening.rs` без потоков и без окна решает, что делать при сбое:
  - перезапустить Whisper и повторить фразу;
  - перезапустить захват звука;
  - когда сдаться.

  Там же текст под кнопкой слушания и статус в конце слушания.
- `start_listening` в `lib.rs` только соединяет это с потоками, окном и журналом.
- Новый модуль `journal.rs` пишет журнал без новых зависимостей.
- Быстрый ответ — это `think = false` у Claude и строка о краткости в задаче для модели.
- Остальное — в окне: кнопка «Подробно», слушание во время ответа, Ctrl+Alt+W, окно «Горячие клавиши».

**Технологии:** Rust (Tauri 2, потоки `std`, `mpsc`, chrono 0.4), React и TypeScript, `node --test`.

**Замысел:** `docs/superpowers/specs/2026-12-16-interview-reliability-design.md`. Исполнитель читает его вместе с планом. Разделы «Как это работает» и «Чего нельзя допустить» — часть требований.

## Общие требования

- **Git.**
  - В плане нет шагов коммита. Исполнитель не запускает `git commit` и `git push`: коммит делается только по отдельной просьбе пользователя.
  - Перед началом в рабочей папке нет изменений, кроме файлов замысла и этого плана. «Расшифровка с опережением» уже в git (`b144fdf`).
  - Проверяющий видит работу через `git diff HEAD` и `git status --short`: новые файлы в diff не попадают.
- **Порядок задач.**
  - Задачи идут по порядку. Что задача берёт у соседей, написано в её «Связях».
  - Между задачами 3 и 7 компилятор может предупреждать о неиспользуемом коде в `early.rs` и `listening.rs`. После задачи 7 новых предупреждений нет.
- **Тексты для пользователя.** Берутся из замысла буква в букву:
  - «Распознавание отстаёт: ждут 4 фразы» — число и форма слова меняются;
  - «Распознавание не успевает: часть речи пропущена»;
  - «Перезапускаю Whisper…»;
  - «Whisper не запускается: <причина>. Слушание остановлено.»;
  - «Whisper падает снова и снова: <причина>. Слушание остановлено.»;
  - «Не удалось сохранить комнату: <причина>. Запись продолжается, сохраню вместе со следующей фразой.»;
  - «Расшифровка остановлена. Последние фразы не сохранены на диск»;
  - «Звук прервался, включаю снова…»;
  - «Звук прерывается снова и снова: <причина>. Слушание остановлено.»;
  - «Дорасшифровываю: ждут N фраз»;
  - «журнал за день заполнен»;
  - «Сочетания с Ctrl+Alt работают, пока приложение запущено.»;
  - строка о краткости: «Если в указаниях комнаты не сказано иначе, отвечай коротко: 2–5 предложений разговорным языком, без заголовков, списков и таблиц, чтобы ответ можно было сразу сказать вслух.»;
  - прежние тексты остаются: «Расшифровка прервалась», «Расшифровка остановлена. Разговор сохранён.», «Сохраняю последнюю фразу…».
- **Тексты, которых в замысле нет.** Их выбрал Claude, пользователь может поправить:
  - пропуск фразы после двух сбоев Whisper: «Whisper не смог расшифровать фразу: часть речи пропущена»;
  - «некорректный звуковой фрагмент»: «Звуковой фрагмент повреждён: часть речи пропущена»;
  - сохранение не удалось и при остановке: в красной полосе «Не удалось сохранить комнату: <причина>»;
  - остановка, когда в очереди пусто: прежнее «Сохраняю последнюю фразу…»;
  - глагол согласуется с числом: «ждёт 1 фраза», «ждёт 21 фраза»;
  - «Некорректный идентификатор аудиоустройства» не вызывает перезапуска, как и «Выбери микрофон или системный звук». Обе ошибки находит `start_capture` до того, как открыто хоть одно устройство, и перезапуск их не исправит.
- **Числа из замысла.**
  - «отстаёт» видно с 3 ждущих фраз, пока очередь не опустеет;
  - в очереди не больше 5 минут звука;
  - Whisper: не больше 3 перезапусков за 10 минут; запуск — 3 попытки, между ними паузы 2 и 5 с;
  - захват: не больше 3 перезапусков за минуту, пауза перед перезапуском 1 с;
  - закрытие окна ждёт очередь не дольше 20 с;
  - журнал: файлы хранятся 14 дней, предел 10 МБ за день (10 × 1024 × 1024 байт).
- **Журнал и личные данные.**
  - В журнал никогда не попадают текст фраз, заметок, ответов, итога и запросов, подготовка, названия комнат и снимки. Комнату обозначает её id.
  - Тексты ошибок сервисов составляет само приложение. Проверено 2026-12-16: провайдеры не вставляют в ошибку ответ сервиса. В журнале такие тексты обрезаются до 300 знаков.
- **Открытый репозиторий.** В код, тесты и документы не попадают имена людей и пути вида `C:\Users\<имя>`.
- **Порядок блокировок.**
  - Сначала `view`, потом очередь `WorkQueue`. Никогда наоборот.
  - `WorkQueue` сама других блокировок не берёт.
  - Пока занят `transcriber`, `view` не берётся. Так и сейчас.
- **Команды проверки.** PowerShell, из корня проекта:
  - Rust: `cd src-tauri; & "$env:USERPROFILE\.cargo\bin\cargo.exe" test --lib --quiet` → `test result: ok`, ни одного `FAILED`.
    - Один модуль: добавить его имя, например `... test --lib early:: --quiet`.
    - В Bash сначала `export PATH="$HOME/.cargo/bin:$PATH"`.
  - Окно: `node --test src/*.test.mjs` → все тесты `ok`.
  - Сборка окна: `npm run build` → без ошибок.
  - Linux: `wsl.exe -d Ubuntu-22.04 -- bash /mnt/d/projects/voice-assistant-rust/artifacts/real-app-check/linux-check.sh`, через инструмент PowerShell → тесты Rust и Python проходят.
    - Только там идут тесты Claude с `#[cfg(unix)]` и код `audio_linux.rs`.
    - Первый запуск WSL идёт минуты.
- **Ловушки инструментов.**
  - Русский текст в выводе PowerShell превращается в «?». Такой вывод писать в файл UTF-8 и читать инструментом Read.
  - Код со строками вроде `'\n'` писать инструментом Edit или Write, не через heredoc в Bash: там портится обратная черта.

## Карта файлов

| Файл | Что в нём |
| --- | --- |
| `src-tauri/src/journal.rs` (новый) | Журнал: строка, файл дня, удаление старых, предел за день, паники. |
| `src-tauri/src/listening.rs` (новый) | Решения слушания без потоков: перезапуски Whisper и захвата, пометки после сбоя, текст под кнопкой, статус в конце. |
| `src-tauri/src/early.rs` | Очередь к Whisper: без отказа, счёт, предел 5 минут, пометки, слив очереди. |
| `src-tauri/src/audio.rs`, `audio_linux.rs` | Очередь от звука без предела. |
| `src-tauri/src/session.rs` | Перевод узнаёт о фразе и при ошибке записи. |
| `src-tauri/src/core.rs` | Состояние окна: текст под кнопкой, предупреждения слушания, правило «слушание во время ответа». |
| `src-tauri/src/lib.rs` | Потоки слушания, перезапуск Whisper, строки журнала, быстрый ответ, Ctrl+Alt+W, команда папки журнала. |
| `src-tauri/src/context.rs`, `providers.rs`, `providers/claude.rs` | Строка о краткости, признак размышления. |
| `src-tauri/src/hotkeys.rs` | Ctrl+Alt+W. |
| `src/hotkeys.ts` (новый), `src/hotkeys-dialog.tsx` (новый) | Список клавиш, разбор клавиш окна, окно «Горячие клавиши». |
| `src/ui-state.ts`, `types.ts`, `app.tsx`, `answer-panel.tsx`, `rooms-panel.tsx`, `controls-dialog.tsx`, `icons.tsx`, `styles.css` | Окно. |
| `README.md` | Журнал, сбои, быстрый ответ, клавиши. |

## На что смотреть при проверке

Случаи, которые замысел подразумевает, но тестами не называет. У каждого теперь есть тест.

1. **После пропуска или перезапуска следующая фраза оказалась тишиной.** Пометка не пропадает: её получает первая фраза с текстом. Тест: задача 4, `a_marked_phrase_that_comes_out_empty_passes_its_mark_on`.
2. **«Остановить» нажата, пока захват ждёт секунду перед перезапуском, или сбой захвата пришёл уже после нажатия.** Новый захват не начинается, слушание кончается сразу, очередь дорасшифровывается. Тест: задача 5, `a_stop_during_the_pause_or_before_the_failure_ends_listening_without_a_restart`.
3. **Ответ начался, когда в красной полосе предупреждение слушания.** Предупреждение остаётся. Ошибка прошлого ответа уходит, как сейчас. Тест: задача 6, `a_new_request_keeps_a_listening_warning_and_clears_other_errors`.
4. **Два источника и предел 5 минут.** Удалённая фраза микрофона ставит пометку следующей фразе микрофона, а не звука компьютера, даже если та ещё не пришла. Тест: задача 3, `beyond_five_minutes_the_oldest_phrase_goes_and_the_next_of_its_own_source_is_marked`.
5. **Окно закрывают, пока Whisper сбоит.** После закрытия новых запусков Whisper нет, пауз нет, слушание кончается сразу. Тест: задача 4, `a_closing_app_gets_no_more_whisper_starts`.

---

### Задача 1: Журнал

**Файлы:**
- Создать: `src-tauri/src/journal.rs`.
- Изменить: `src-tauri/src/lib.rs`:
  - `mod journal;`;
  - в `run()`: включение журнала, перехват паник, строки запуска и закрытия;
  - строки в `prepare_audio`, `spawn_translation`, `spawn_compaction` (вокруг `run_compaction`) и `install_hotkeys`;
  - команда `open_journal_folder` и её место в `invoke_handler`.
- Изменить: `src/controls-dialog.tsx` — кнопка «Открыть папку журнала».
- Изменить: `README.md` — пункт «Журнал» в разделе «Что сохраняется».
- Тесты: `mod tests` в `journal.rs`.

**Связи:**
- Ни от кого не зависит.
- Даёт задачам 4–8, в `journal.rs`:

```rust
/// The part of the app a line belongs to. Written as: приложение, звук, whisper, слушание, комната, ответ, перевод, сжатие, клавиши, сбой.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part { App, Sound, Whisper, Listening, Room, Answer, Translation, Compression, Keys, Failure }

/// One line in today's file. Does nothing before `init` and on any error: the journal never stops the app.
/// Never pass the text of the conversation, notes, answers, summaries, requests or preparation, room titles or pictures.
/// A room is named by its id.
pub fn write(part: Part, event: &str, details: &[(&str, String)]);

/// One phrase without its text: only numbers and flags fit here.
pub struct PhraseLine {
    pub source: AudioSource,
    /// The length of the phrase.
    pub sound: Duration,
    /// From `ready_at` to the moment the recogniser took the phrase.
    pub waited: Duration,
    /// The whole step of the recogniser, restarts of Whisper included.
    pub whisper: Duration,
    /// The text of the early copy was used.
    pub early_text: bool,
    /// From the end of speech to the window. None: the text was empty, nothing was shown.
    pub shown_after: Option<Duration>,
    pub letters: usize,
    /// None: nothing was written, the text was empty or the save failed.
    pub saving: Option<Duration>,
}
/// `[звук] фраза …`
pub fn phrase(line: &PhraseLine);
/// A duration as the journal writes it: `0.41с`.
pub fn seconds(duration: Duration) -> String;
```

- Внутри модуля, открыто для тестов:

```rust
pub const KEEP_DAYS: i64 = 14;
pub const DAY_LIMIT: u64 = 10 * 1024 * 1024;
pub const FULL: &str = "журнал за день заполнен";

pub struct Journal { /* folder, limit, Mutex<the open day: date, file, bytes written, full> */ }
impl Journal {
    /// Removes the day files of the journal older than KEEP_DAYS before `today`. Creates nothing.
    pub fn open(folder: PathBuf, today: NaiveDate, limit: u64) -> Journal;
    /// Appends one line to the file of the local date of `now`, creating the folder and the file when needed.
    pub fn line(&self, now: DateTime<FixedOffset>, part: Part, event: &str, details: &[(&str, String)]);
}
/// while-we-talk-2026-12-16.log
pub fn file_name(day: NaiveDate) -> String;
pub fn format_line(now: DateTime<FixedOffset>, part: Part, event: &str, details: &[(&str, String)]) -> String;
pub fn phrase_details(line: &PhraseLine) -> Vec<(&'static str, String)>;
/// `поток=<name or «без имени»>`, `место=<file>:<line>`. The message of a panic is never taken.
pub fn panic_details(thread: Option<&str>, file: &str, line: u32) -> Vec<(&'static str, String)>;
/// The journal of the app, in a `OnceLock`: `Journal::open(folder, today, DAY_LIMIT)`, today by `chrono::Local`.
pub fn init(folder: PathBuf);
/// The folder given to `init`.
pub fn folder() -> Option<PathBuf>;
/// `std::panic::set_hook`: a line `[сбой] паника поток=… место=…`, then the hook that was there before.
pub fn catch_panics();
```

**Правила строки:**
- Вид строки: `ГГГГ-ММ-ДД ЧЧ:ММ:СС.ммм +ЧЧ:ММ [раздел] событие ключ=значение …\n`. Формат chrono: `%Y-%m-%d %H:%M:%S%.3f %:z`.
- Значение с пробелом берётся в двойные кавычки.
- Двойная кавычка внутри значения становится одинарной.
- Переводы строк и табуляции становятся пробелами.
- Значение длиннее 300 знаков обрезается до 300 и получает `…`.
- Строка фразы: `источник=system|microphone`, `звук` с одним знаком после точки, `ожидание`, `whisper`, `показана` с двумя, `знаков` целым, `сохранение` в целых миллисекундах. Нет значения — `нет`.

**Правила файла:**
- Файл выбирается по местной дате `now`. Сменилась дата — сменился файл.
- День заполнен, если его файл уже не меньше предела или уже кончается строкой `FULL`. Проверять по концу файла, не читая его целиком.
- Если строка не помещается в предел, вместо неё пишется строка `[приложение] журнал за день заполнен`. Больше за этот день ничего не пишется.
- Файл открыт на дозапись. Строка пишется целиком одним `write_all`, без `fsync`.
- Любая ошибка молча пропускается: нет папки, нет файла, нет места на диске.

- [ ] **Шаг 1: Написать падающие тесты** в `journal.rs`.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    fn at(text: &str) -> DateTime<FixedOffset> { DateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.3f %:z").unwrap() }
    fn day(text: &str) -> NaiveDate { NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap() }
    fn folder(name: &str) -> PathBuf { std::env::temp_dir().join(format!("wwt-journal-{name}-{:032x}", rand::random::<u128>())) }
    fn read(folder: &Path, date: &str) -> String { std::fs::read_to_string(folder.join(file_name(day(date)))).unwrap_or_default() }

    #[test]
    fn a_phrase_line_has_the_local_time_the_part_and_numbers_only() {
        let line = PhraseLine { source: AudioSource::System, sound: Duration::from_millis(4800), waited: Duration::from_millis(120),
            whisper: Duration::from_millis(410), early_text: false, shown_after: Some(Duration::from_millis(620)), letters: 63,
            saving: Some(Duration::from_millis(38)) };
        assert_eq!(format_line(at("2026-12-16 20:42:09.418 +06:00"), Part::Sound, "фраза", &phrase_details(&line)),
            "2026-12-16 20:42:09.418 +06:00 [звук] фраза источник=system звук=4.8с ожидание=0.12с whisper=0.41с проба=нет показана=0.62с знаков=63 сохранение=38мс\n");
        let silent = PhraseLine { early_text: true, shown_after: None, letters: 0, saving: None, ..line };
        assert!(format_line(at("2026-12-16 20:42:09.418 +06:00"), Part::Sound, "фраза", &phrase_details(&silent))
            .ends_with(" проба=да показана=нет знаков=0 сохранение=нет\n"));
    }
    #[test]
    fn a_value_stays_on_its_line_and_a_long_one_is_cut() {
        let line = format_line(at("2026-12-16 20:42:09.418 +06:00"), Part::Whisper, "сбой", &[("причина", "Whisper \"упал\"\nна фразе".into())]);
        assert!(line.ends_with(" [whisper] сбой причина=\"Whisper 'упал' на фразе\"\n"), "{line}");
        assert_eq!(line.matches('\n').count(), 1);
        let long = format_line(at("2026-12-16 20:42:09.418 +06:00"), Part::Answer, "ответ", &[("ошибка", "я".repeat(500))]);
        assert!(long.ends_with(&format!(" ошибка={}…\n", "я".repeat(300))));
    }
    #[test]
    fn each_local_day_has_its_own_file() {
        let dir = folder("days");
        let journal = Journal::open(dir.clone(), day("2026-12-16"), DAY_LIMIT);
        journal.line(at("2026-12-16 23:59:59.900 +06:00"), Part::App, "запуск", &[]);
        journal.line(at("2026-12-17 00:00:00.100 +06:00"), Part::App, "закрытие", &[]);
        assert_eq!(file_name(day("2026-12-16")), "while-we-talk-2026-12-16.log");
        assert!(read(&dir, "2026-12-16").ends_with(" [приложение] запуск\n"));
        assert!(read(&dir, "2026-12-17").ends_with(" [приложение] закрытие\n"));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn day_files_older_than_fourteen_days_go_at_start_and_nothing_else_does() {
        let dir = folder("old");
        std::fs::create_dir_all(&dir).unwrap();
        let names = ["while-we-talk-2026-12-01.log", "while-we-talk-2026-12-02.log", "while-we-talk-2026-12-16.log", "notes.txt", "while-we-talk-latest.log"];
        for name in names { std::fs::write(dir.join(name), b"x").unwrap(); }
        Journal::open(dir.clone(), day("2026-12-16"), DAY_LIMIT);
        let left: Vec<bool> = names.iter().map(|name| dir.join(name).exists()).collect();
        assert_eq!(left, [false, true, true, true, true]);
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn a_full_day_ends_with_one_marker_and_the_next_day_starts_afresh() {
        let dir = folder("full");
        let journal = Journal::open(dir.clone(), day("2026-12-16"), 200);
        for _ in 0..10 { journal.line(at("2026-12-16 10:00:00.000 +06:00"), Part::Listening, "отставание", &[("ждут", "3".into())]); }
        let text = read(&dir, "2026-12-16");
        assert!(text.ends_with(&format!(" [приложение] {FULL}\n")));
        assert_eq!(text.matches(FULL).count(), 1);
        // Another start of the app on the same day writes nothing more to it.
        Journal::open(dir.clone(), day("2026-12-16"), 200).line(at("2026-12-16 11:00:00.000 +06:00"), Part::App, "запуск", &[]);
        assert_eq!(read(&dir, "2026-12-16"), text);
        journal.line(at("2026-12-17 09:00:00.000 +06:00"), Part::App, "запуск", &[]);
        assert!(read(&dir, "2026-12-17").ends_with(" [приложение] запуск\n"));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn the_journal_never_fails_where_its_folder_cannot_be_made() {
        let blocker = folder("blocked");
        std::fs::write(&blocker, b"a file, not a folder").unwrap();
        let journal = Journal::open(blocker.join("logs"), day("2026-12-16"), DAY_LIMIT);
        journal.line(at("2026-12-16 10:00:00.000 +06:00"), Part::App, "запуск", &[]);
        assert_eq!(std::fs::read(&blocker).unwrap(), b"a file, not a folder");
        let _ = std::fs::remove_file(blocker);
    }
    #[test]
    fn a_panic_line_names_the_thread_and_the_place_but_never_the_message() {
        assert_eq!(panic_details(Some("listening"), "src/lib.rs", 812), vec![("поток", "listening".to_string()), ("место", "src/lib.rs:812".to_string())]);
        assert_eq!(panic_details(None, "src/early.rs", 7)[0], ("поток", "без имени".to_string()));
    }
}
```

- [ ] **Шаг 2: Запустить тесты и убедиться, что они падают.** Команда Rust с `journal::`. Ожидание: ошибка сборки, модуля `journal` нет. Сначала добавить `mod journal;` в `lib.rs`.

- [ ] **Шаг 3: Написать `journal.rs` по «Связям» и правилам выше.**
  - Сегодняшняя дата и время: `chrono::Local::now().fixed_offset()`.
  - Глобальный журнал: `std::sync::OnceLock<Journal>`.
  - Имя потока для паники: `std::thread::current().name()`, место: `PanicHookInfo::location()`.

- [ ] **Шаг 4: Запустить тесты.** Команда Rust с `journal::`. Ожидание: `test result: ok`, 7 тестов.

- [ ] **Шаг 5: Подключить журнал в `lib.rs`.** Здесь и дальше «`[раздел] событие ключ=…`» значит вызов `journal::write`.
  - **`run()`, `setup`:**
    - сразу после `config_dir`: `journal::init(config_dir.join("logs"))`, затем `journal::catch_panics()`;
    - строка `[приложение] запуск версия=<CARGO_PKG_VERSION> система=<OS> <ARCH>` (`std::env::consts`).
  - **`RunEvent::Exit`:** `[приложение] закрытие`, до `shutdown()`.
  - **`prepare_audio`:**
    - удача: `[whisper] готов модель=… устройство=видеокарта|процессор загрузка=…с прогрев=…с`, из `WarmupResult` и `on_graphics_card()`;
    - ошибка: `[whisper] не запустился причина=…`.
  - **`spawn_translation`:**
    - перед `translate`: `[перевод] начат сервис=claude|chatgpt|antigravity`;
    - после: `завершён длительность=…`, или `отменён` (флаг `cancel` пакета), или `не удался длительность=… ошибка=…`.
  - **`spawn_compaction`**, вокруг `run_compaction`: то же с разделом `[сжатие]` и событиями `начато`, `завершено`, `отменено`, `не удалось`.
  - **`install_hotkeys`:**
    - каждая неудачная регистрация: `[клавиши] не зарегистрировано сочетание=<label> причина=…`;
    - Wayland: `[клавиши] нет глобальных сочетаний причина=Wayland`.
  - **Команда `open_journal_folder`:**
    - подпись: `#[tauri::command] fn open_journal_folder(app: tauri::AppHandle) -> Result<(), String>`;
    - берёт `journal::folder()`, создаёт папку (`create_dir_all`) и открывает её `app.opener().open_path(…, None::<&str>)`, как в `connect_provider`;
    - при любой ошибке: «Не удалось открыть папку журнала: <причина>»;
    - добавить в `invoke_handler`.

- [ ] **Шаг 6: Кнопка в окне.** В `src/controls-dialog.tsx` в нижней строке (`controls-dialog-footer`), рядом с «Программы и распознавание»: `<button className="text-button" type="button" onClick={() => void run('open_journal_folder')}>Открыть папку журнала</button>`.

- [ ] **Шаг 7: README.** В раздел «Что сохраняется» добавить пункт:

```markdown
- **Журнал.** Приложение записывает, что с ним происходило: запуск, Whisper, начало и конец расшифровки, сбои и перезапуски, время каждой фразы и каждого ответа. Текста разговора, заметок, ответов и подготовки в журнале нет. Файлы лежат в папке `logs` внутри папки приложения, по одному на день, и хранятся 14 дней. Открыть папку: «Настройки» → «Открыть папку журнала».
```

- [ ] **Шаг 8: Полный прогон.** Команды Rust и окна, `npm run build`. Ожидание: всё проходит.

---

### Задача 2: Очередь от звука без предела

**Файлы:**
- Изменить: `src-tauri/src/audio.rs` — `start_capture`, `emit_segment`, `emit_early`, `recover_discontinuity`, `send_route`, `follow`, `EndpointStream::poll` и `close`, оба `capture_source`, тесты.
- Изменить: `src-tauri/src/audio_linux.rs` — `capture_device`, показания громкости.

**Связи:**
- Ни от кого не зависит.
- Даёт задаче 7:
  - подпись `start_capture` прежняя;
  - события больше не теряются;
  - `emit_segment` ошибается только при закрытом получателе: «Получатель звука закрыт».

- [ ] **Шаг 1: Заменить тесты.**
  - Удалить `overflowing_phrase_queue_is_an_explicit_error` и `a_copy_that_does_not_fit_the_queue_is_dropped_without_an_error`.
  - Вместо них добавить:

```rust
#[test]
fn phrases_and_copies_are_never_dropped_however_many_levels_wait_before_them() {
    let (tx, rx) = mpsc::channel();
    for _ in 0..1000 { tx.send(AudioEvent::Level { source: AudioSource::System, dbfs: -20.0 }).unwrap(); }
    let now = Instant::now();
    emit_segment(&tx, AudioSegment { source: AudioSource::System, samples: vec![0.1; 6400], sample_rate: SAMPLE_RATE,
        started_at: now, speech_end: now, ready_at: now, unreliable: false, early: None }).unwrap();
    emit_early(&tx, EarlyCopy { id: 1, source: AudioSource::System, samples: vec![0.1; 6400], closes_at: now });
    let events: Vec<AudioEvent> = rx.try_iter().collect();
    assert_eq!(events.len(), 1002);
    assert!(matches!(events[1000], AudioEvent::Segment(_)) && matches!(events[1001], AudioEvent::Early(_)));
}
```

  - В тестах с `mpsc::sync_channel(4)` и в игнорируемом `a_source_rebinds_as_its_devices_come_and_go` с `mpsc::sync_channel(16)` поставить `mpsc::channel()`. Ожидания этих тестов не меняются.

- [ ] **Шаг 2: Убедиться, что тест падает.** Команда Rust с `audio::`. Ожидание: ошибка сборки, `emit_segment` ждёт `SyncSender`.

- [ ] **Шаг 3: Перевести захват на `mpsc::Sender<AudioEvent>`.**
  - `start_capture`: `mpsc::channel()` вместо `sync_channel(16)`.
  - Все `&SyncSender<AudioEvent>` в `audio.rs` и `audio_linux.rs` становятся `&Sender<AudioEvent>`, `try_send` — `send`. Импорт `TrySendError` уходит.
  - `emit_segment`, `recover_discontinuity` и `send_route` при ошибке `send` дают «Получатель звука закрыт». Других ошибок у них нет. `send_route` больше не ждёт, параметр `stop` у неё уходит.
  - `emit_early` и показания громкости: `let _ = tx.send(...)`.
  - Комментарии о полной очереди исправить.

- [ ] **Шаг 4: Запустить тесты.**
  - Команда Rust с `audio::`. Ожидание: `test result: ok`.
  - `grep -rn "try_send\|SyncSender\|sync_channel\|очередь заполнена\|Очередь звука заполнена" src-tauri/src` → пусто.

- [ ] **Шаг 5: Проверить Linux.** `audio_linux.rs` собирается только там. Команда Linux из общих требований. Ожидание: тесты Rust и Python проходят.

---

### Задача 3: Очередь к Whisper без отказа

**Файлы:**
- Изменить: `src-tauri/src/early.rs` — `Work`, `WorkQueue`, тесты. `WAITING_PHRASES` уходит.

**Связи:**
- Ни от кого не зависит.
- Даёт задачам 4, 5 и 7:

```rust
/// Sound that may wait for the recogniser. Beyond it the oldest waiting phrase is dropped.
pub const MAX_WAITING_SOUND: Duration = Duration::from_secs(300);

/// Closed phrases and their sound. The early copy is never counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount { pub phrases: usize, pub sound: Duration }

/// The length of a phrase: samples × 10⁹ / sample_rate nanoseconds, counted in integers.
pub fn length(phrase: &AudioSegment) -> Duration;

impl Work {
    /// A closed phrase joins the queue and takes the mark that waits for its source.
    /// While more than MAX_WAITING_SOUND waits, the oldest phrase is dropped, never the one just pushed,
    /// and the next phrase of its source gets the mark (`mark_next`). Some: what was dropped.
    /// A waiting early copy of this very phrase is dropped, as before.
    pub fn push_phrase(&mut self, phrase: AudioSegment) -> Option<Amount>;
    /// What waits now.
    pub fn waiting(&self) -> Amount;
    /// The first waiting phrase of `source` gets the mark; with none waiting, the next one to come.
    pub fn mark_next(&mut self, source: AudioSource);
    /// The next phrase of `source` to come gets the mark; the ones already waiting do not.
    pub fn mark_arriving(&mut self, source: AudioSource);
    /// Removes every waiting phrase and the early copy. What was removed.
    pub fn drain(&mut self) -> Amount;
}
impl WorkQueue {
    pub fn push_phrase(&self, phrase: AudioSegment) -> Option<Amount>;
    pub fn waiting(&self) -> Amount;
    pub fn mark_next(&self, source: AudioSource);
    pub fn mark_arriving(&self, source: AudioSource);
    /// Wakes the recogniser: once the queue is closed, `next` gives None.
    pub fn drain(&self) -> Amount;
}
```

- **Пометка** — это `phrase.unreliable = true`. Ждущая пометка — по одной на источник, хранится в `Work`.
- Остальное в `early.rs` не меняется: `offer_early`, `close`, `take`, `finished`, `next`, `decode` и их тесты.

- [ ] **Шаг 1: Написать падающие тесты** в `early.rs`.
  - Во всех прежних тестах убрать `.unwrap()` после `push_phrase`: теперь она возвращает `Option`. Ожидания тех тестов не меняются.
  - Тест `the_seventh_waiting_phrase_is_refused_and_copies_do_not_count` заменить новым. Остальные тесты ниже новые.

```rust
/// Takes every waiting phrase: whether each has the mark.
fn marks(work: &mut Work) -> Vec<bool> {
    std::iter::from_fn(|| match work.take(Instant::now()) { Some(Job::Phrase(phrase)) => Some(phrase.unreliable), _ => None }).collect()
}
fn long(source: AudioSource) -> AudioSegment { AudioSegment { samples: vec![0.1; 20 * crate::audio::SAMPLE_RATE as usize], ..phrase(source, None) } }

#[test]
fn the_seventh_waiting_phrase_is_kept_and_copies_do_not_count() {
    let (mut work, now) = (Work::default(), Instant::now());
    work.offer_early(copy(1, now + Duration::from_millis(400)));
    for _ in 0..7 { assert_eq!(work.push_phrase(phrase(AudioSource::System, None)), None); }
    assert_eq!(work.waiting(), Amount { phrases: 7, sound: Duration::from_millis(2800) });
    for _ in 0..7 { assert_eq!(kind(work.take(now)), Some(("phrase", None))); }
    assert_eq!(kind(work.take(now)), Some(("early", Some(1))));
    assert_eq!(work.waiting(), Amount::default());
}
#[test]
fn beyond_five_minutes_the_oldest_phrase_goes_and_the_next_of_its_own_source_is_marked() {
    let mut work = Work::default();
    work.push_phrase(long(AudioSource::Microphone));
    for _ in 0..14 { assert_eq!(work.push_phrase(long(AudioSource::System)), None, "five minutes still fit"); }
    assert_eq!(work.push_phrase(long(AudioSource::System)), Some(Amount { phrases: 1, sound: Duration::from_secs(20) }));
    assert_eq!(work.waiting(), Amount { phrases: 15, sound: Duration::from_secs(300) });
    assert_eq!(marks(&mut work), [false; 15], "no phrase of the microphone waits: the mark waits for the next one");
    work.push_phrase(phrase(AudioSource::System, None));
    work.push_phrase(phrase(AudioSource::Microphone, None));
    work.push_phrase(phrase(AudioSource::Microphone, None));
    assert_eq!(marks(&mut work), [false, true, false]);
}
#[test]
fn a_mark_goes_to_the_first_waiting_phrase_of_its_source_or_else_to_the_next_to_come() {
    let mut work = Work::default();
    work.push_phrase(phrase(AudioSource::Microphone, None));
    work.push_phrase(phrase(AudioSource::System, None));
    work.push_phrase(phrase(AudioSource::System, None));
    work.mark_next(AudioSource::System);
    assert_eq!(marks(&mut work), [false, true, false]);
    work.mark_next(AudioSource::Microphone);
    work.push_phrase(phrase(AudioSource::System, None));
    work.push_phrase(phrase(AudioSource::Microphone, None));
    work.push_phrase(phrase(AudioSource::Microphone, None));
    assert_eq!(marks(&mut work), [false, true, false]);
}
#[test]
fn a_mark_for_an_arriving_phrase_passes_over_the_waiting_ones() {
    let mut work = Work::default();
    work.push_phrase(phrase(AudioSource::System, None));
    work.mark_arriving(AudioSource::System);
    work.push_phrase(phrase(AudioSource::System, None));
    assert_eq!(marks(&mut work), [false, true]);
}
#[test]
fn draining_says_what_was_removed_and_ends_the_recogniser() {
    let (queue, now) = (WorkQueue::default(), Instant::now());
    queue.push_phrase(phrase(AudioSource::System, None));
    queue.push_phrase(phrase(AudioSource::Microphone, None));
    queue.offer_early(copy(1, now + Duration::from_millis(400)));
    queue.close();
    assert_eq!(queue.drain(), Amount { phrases: 2, sound: Duration::from_millis(800) });
    assert!(queue.next().is_none());
}
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `early::`. Ожидание: ошибка сборки, нет `Amount`, `waiting`, `mark_next`.

- [ ] **Шаг 3: Написать изменения `early.rs` по «Связям».**
  - Сумму звука хранить в `Work` или считать при каждом вызове. Очередь — не больше 5 минут звука, это сотни фраз, подходит и то, и другое.
  - Новые методы `WorkQueue` берут только свой `Mutex`. `drain` ещё и будит ждущий поток (`notify_all`).
  - Описание модуля и `push_phrase` исправить: седьмой фразе больше не отказывают.

- [ ] **Шаг 4: Запустить тесты.** Команда Rust с `early::`. Ожидание: `test result: ok`, все прежние тесты `early.rs` тоже проходят.

---

### Задача 4: Whisper восстанавливается во время слушания

**Файлы:**
- Создать: `src-tauri/src/listening.rs`.
- Изменить: `src-tauri/src/lib.rs` — `mod listening;`.

**Связи:**
- Берёт у задачи 3: `WorkQueue::mark_next`, `early::length`. Берёт из `early.rs`: `Job`, `Heard`, `EarlyTexts`, `decode` (не меняются).
- Берёт у задачи 1: `journal::write`.
- Даёт задачам 5 и 7:

```rust
/// Restarts allowed within a window of time.
pub struct RestartLimit { /* most, window, the moments of the restarts counted */ }
impl RestartLimit {
    pub fn new(most: usize, window: Duration) -> Self;
    /// Counts a restart at `now` when fewer than `most` were counted within `window` before it.
    /// False: one too many, and it is not counted.
    pub fn allow(&mut self, now: Instant) -> bool;
}
pub const WHISPER_RESTARTS: usize = 3;
pub const WHISPER_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The pauses before the second and the third start of Whisper.
pub const START_PAUSES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];

/// What the recogniser needs of Whisper. `lib.rs` gives the worker of `Backend`, tests a fake.
pub trait Whisper {
    fn transcribe(&mut self, samples: &[f32], hint: &str, language: SpeechLanguage) -> Result<Transcription, String>;
    /// Whether the worker that runs now runs on the graphics card.
    fn on_graphics_card(&self) -> bool;
    /// Closes the broken worker and starts a new one with the settings `prepare_audio` uses. Err: why it did not start.
    fn restart(&mut self) -> Result<(), String>;
    /// Waits before the next start. False when the app closes meanwhile: no more starts.
    fn wait(&mut self, pause: Duration) -> bool;
}

/// What one job came to.
pub enum Outcome {
    /// A closed phrase with its text, which may be empty.
    Heard(Heard),
    /// An early copy, decoded or skipped: nothing to show.
    Nothing,
    /// A phrase Whisper failed on twice: skipped, and the next phrase of its source has the mark.
    Skipped { source: AudioSource, sound: Duration, error: String },
    /// Whisper does not start or fails again and again: listening stops with this message.
    Stop(String),
}

/// The recogniser of one listening: the early texts, the restarts of Whisper, the marks a failure leaves.
pub struct Decoder<W: Whisper> { /* whisper, texts: EarlyTexts, restarts: RestartLimit, queue: Arc<WorkQueue> */ }
impl<W: Whisper> Decoder<W> {
    pub fn new(whisper: W, queue: Arc<WorkQueue>) -> Self;
    pub fn decode(&mut self, job: Job, hint: &str, language: SpeechLanguage) -> Outcome;
    /// For tests.
    #[cfg(test)]
    pub fn whisper(&self) -> &W;
}
```

**Правила `decode`:**
1. **Копия на процессоре.** Пробная копия при `!on_graphics_card()` → `Nothing`. Whisper не вызывается.
2. **Обычный путь.** Иначе задание идёт в `early::decode`, как сейчас. Повтор делается внутри замыкания `transcribe`, поэтому `early::decode` и его тесты не меняются. Источник и длину фразы запомнить до вызова: задание уходит в `early::decode` целиком.
3. **Сбой Whisper** — любая ошибка `transcribe`:
   - `restarts.allow(Instant::now())` ложно → `Stop(«Whisper падает снова и снова: {ошибка}. Слушание остановлено.»)`;
   - иначе запуск: `restart()`; при ошибке `wait(2 с)` и снова `restart()`; при ошибке `wait(5 с)` и `restart()`;
   - три неудачи подряд или `wait` вернул `false` → `Stop(«Whisper не запускается: {последняя ошибка запуска}. Слушание остановлено.»)`.
4. **После удачного перезапуска** фраза расшифровывается ещё раз. Копия — нет: ответ `Nothing`, пометки нет.
5. **Второй сбой на той же фразе.** Снова п. 3: процесс Whisper после сбоя мёртв. Потом `Skipped` и `queue.mark_next(источник фразы)`. Если запуск после второго сбоя не удался, ответ — `Stop`.
6. **Пометка не теряется.** `Heard` фразы с пометкой и пустым текстом (после `trim`) передаёт пометку дальше: `queue.mark_next(источник)`.
7. **Журнал**, раздел `[whisper]`:
   - каждый сбой: `сбой задание=фраза|копия причина=…`;
   - каждая попытка запуска: `запуск попытка=N`; её неудача: `не запустился причина=…`;
   - пропуск: `фраза пропущена источник=… звук=…`;
   - остановка: `остановка причина=…`.

   Удачный запуск пишет `lib.rs` (задача 7): там известны устройство и время загрузки.

- [ ] **Шаг 1: Написать падающие тесты** в `listening.rs`.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    /// Whisper that answers from a script: each `transcribe` takes the next reply, each `restart` the next start.
    #[derive(Default)]
    struct Fake { replies: VecDeque<Result<&'static str, &'static str>>, starts: VecDeque<Result<(), &'static str>>,
                  processor: bool, closing: bool, calls: usize, restarts: usize, pauses: Vec<Duration> }
    impl Whisper for Fake {
        fn transcribe(&mut self, _: &[f32], _: &str, _: SpeechLanguage) -> Result<Transcription, String> {
            self.calls += 1;
            let reply = self.replies.pop_front().expect("an unexpected call of Whisper");
            reply.map(|text| Transcription { text: text.into(), seconds: 0.1, language: "ru".into() }).map_err(String::from)
        }
        fn on_graphics_card(&self) -> bool { !self.processor }
        fn restart(&mut self) -> Result<(), String> { self.restarts += 1; self.starts.pop_front().expect("an unexpected start").map_err(String::from) }
        fn wait(&mut self, pause: Duration) -> bool { self.pauses.push(pause); !self.closing }
    }
    fn phrase(source: AudioSource, unreliable: bool) -> AudioSegment {
        let now = Instant::now();
        AudioSegment { source, samples: vec![0.1; 6400], sample_rate: crate::audio::SAMPLE_RATE, started_at: now,
                       speech_end: now, ready_at: now, unreliable, early: None }
    }
    fn copy() -> EarlyCopy { EarlyCopy { id: 1, source: AudioSource::System, samples: vec![0.1; 3200], closes_at: Instant::now() + Duration::from_secs(1) } }
    fn decoder(fake: Fake) -> (Decoder<Fake>, Arc<WorkQueue>) { let queue = Arc::new(WorkQueue::default()); (Decoder::new(fake, queue.clone()), queue) }
    fn decode(decoder: &mut Decoder<Fake>, job: Job) -> Outcome { decoder.decode(job, "", SpeechLanguage::Ru) }
    /// Closes the queue and tells, for each phrase that waited, its source and whether it has the mark.
    fn marks(queue: &WorkQueue) -> Vec<(AudioSource, bool)> {
        queue.close();
        std::iter::from_fn(|| match queue.next() { Some(Job::Phrase(p)) => Some((p.source, p.unreliable)), _ => None }).collect()
    }
    fn text(outcome: Outcome) -> String { match outcome { Outcome::Heard(heard) => heard.result.text, _ => panic!("no phrase came") } }

    #[test]
    fn three_restarts_fit_in_the_window_and_the_fourth_waits_for_the_first_to_leave_it() {
        let (mut limit, t) = (RestartLimit::new(3, Duration::from_secs(600)), Instant::now());
        let at = |seconds| t + Duration::from_secs(seconds);
        assert!(limit.allow(at(0)) && limit.allow(at(1)) && limit.allow(at(2)));
        assert!(!limit.allow(at(3)), "the fourth within ten minutes");
        assert!(limit.allow(at(600)), "the first restart has left the window");
        assert!(!limit.allow(at(600)), "the refused one was not counted, the other three are");
    }
    #[test]
    fn a_phrase_whisper_failed_on_is_decoded_again_after_a_restart() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой"), Ok("Привет")].into(), starts: [Ok(())].into(), ..Fake::default() });
        assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false)))), "Привет");
        let fake = decoder.whisper();
        assert_eq!((fake.calls, fake.restarts, fake.pauses.len()), (2, 1, 0));
    }
    #[test]
    fn a_phrase_that_fails_twice_is_skipped_and_marks_the_next_phrase_of_its_source() {
        let (mut decoder, queue) = decoder(Fake { replies: [Err("сбой"), Err("снова")].into(), starts: [Ok(()), Ok(())].into(), ..Fake::default() });
        queue.push_phrase(phrase(AudioSource::Microphone, false));
        queue.push_phrase(phrase(AudioSource::System, false));
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Skipped { source, sound, error } => assert_eq!((source, sound, error.as_str()), (AudioSource::System, Duration::from_millis(400), "снова")),
            _ => panic!("the phrase is not skipped"),
        }
        assert_eq!(decoder.whisper().restarts, 2);
        assert_eq!(marks(&queue), [(AudioSource::Microphone, false), (AudioSource::System, true)]);
    }
    #[test]
    fn whisper_that_does_not_start_is_tried_three_times_then_listening_stops() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Err("нет CUDA"), Err("нет CUDA"), Err("нет памяти")].into(), ..Fake::default() });
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper не запускается: нет памяти. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().pauses, [Duration::from_secs(2), Duration::from_secs(5)]);
    }
    #[test]
    fn the_fourth_whisper_failure_in_ten_minutes_stops_listening() {
        let replies = [Err("сбой"), Ok("1"), Err("сбой"), Ok("2"), Err("сбой"), Ok("3"), Err("опять")];
        let (mut decoder, _) = decoder(Fake { replies: replies.into(), starts: [Ok(()), Ok(()), Ok(())].into(), ..Fake::default() });
        for expected in ["1", "2", "3"] { assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false)))), expected); }
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper падает снова и снова: опять. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 3);
    }
    #[test]
    fn a_failure_on_an_early_copy_restarts_whisper_but_is_neither_retried_nor_marked() {
        let (mut decoder, queue) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Ok(())].into(), ..Fake::default() });
        assert!(matches!(decode(&mut decoder, Job::Early(copy())), Outcome::Nothing));
        assert_eq!((decoder.whisper().calls, decoder.whisper().restarts), (1, 1));
        queue.push_phrase(phrase(AudioSource::System, false));
        assert_eq!(marks(&queue), [(AudioSource::System, false)]);
    }
    #[test]
    fn copies_are_skipped_while_whisper_runs_on_the_processor() {
        let (mut decoder, _) = decoder(Fake { processor: true, ..Fake::default() });
        assert!(matches!(decode(&mut decoder, Job::Early(copy())), Outcome::Nothing));
        assert_eq!(decoder.whisper().calls, 0);
    }
    #[test]
    fn a_marked_phrase_that_comes_out_empty_passes_its_mark_on() {
        let (mut decoder, queue) = decoder(Fake { replies: [Ok("  ")].into(), ..Fake::default() });
        assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, true)))).trim(), "");
        queue.push_phrase(phrase(AudioSource::Microphone, false));
        queue.push_phrase(phrase(AudioSource::System, false));
        assert_eq!(marks(&queue), [(AudioSource::Microphone, false), (AudioSource::System, true)]);
    }
    #[test]
    fn a_closing_app_gets_no_more_whisper_starts() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Err("Приложение закрывается")].into(), closing: true, ..Fake::default() });
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper не запускается: Приложение закрывается. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 1, "the pause refused at once: no second start");
    }
}
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `listening::`. Ожидание: ошибка сборки, нет `RestartLimit`, `Decoder`.

- [ ] **Шаг 3: Написать `listening.rs` по «Связям» и правилам.**
  - `RestartLimit`: момент считается, пока `now - момент < window`.
  - Замыкание для `early::decode` берёт поля `whisper` и `restarts` отдельно от `texts`. Перезапуск — свободная функция над этими полями, а не метод `&mut self`: иначе не пустит проверка заимствований.

- [ ] **Шаг 4: Запустить тесты.** Команда Rust с `listening::` и `early::`. Ожидание: `test result: ok`.

---

### Задача 5: Перезапуск захвата, текст под кнопкой, статус в конце слушания

**Файлы:**
- Изменить: `src-tauri/src/listening.rs`.

**Связи:**
- Берёт у задачи 3: `WorkQueue::mark_arriving`. Берёт у задачи 4: `RestartLimit`.
- Даёт задаче 7:

```rust
pub const CAPTURE_RESTARTS: usize = 3;
pub const CAPTURE_WINDOW: Duration = Duration::from_secs(60);
pub const CAPTURE_PAUSE: Duration = Duration::from_secs(1);
/// How long closing the window waits for the queue.
pub const CLOSE_WAIT: Duration = Duration::from_secs(20);

/// False for errors that come before any device opens: «Выбери микрофон или системный звук»
/// and «Некорректный идентификатор аудиоустройства».
pub fn mended_by_restart(error: &str) -> bool;

/// Runs one capture after another until listening ends.
/// `run` starts a capture and handles its events until it ends: Err is a failure of the capture.
/// Ok: listening ended because `stopped` said so. Err: the message listening stops with.
pub fn keep_capturing(sources: &[AudioSource], queue: &WorkQueue, stopped: impl Fn() -> bool,
    run: impl FnMut() -> Result<(), String>, restarting: impl FnMut(&str), wait: impl FnMut(Duration) -> bool) -> Result<(), String>;

pub const LAG_FROM: usize = 3;
/// What troubles listening now. Lives in `AppState`; `notice` is what the window shows instead of «Слушаю».
#[derive(Clone, Debug, Default)]
pub struct Issues { pub capture: bool, pub whisper: bool, pub stopping: bool, /* private: waiting, lagging */ }
impl Issues {
    /// The phrases waiting for Whisper now. Some(true) when a lag starts, Some(false) when it ends.
    pub fn waiting(&mut self, phrases: usize) -> Option<bool>;
    /// The most urgent first: capture, Whisper, stopping, lag. None: «Слушаю».
    pub fn notice(&self) -> Option<Notice>;
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Notice {
    pub text: String,
    /// Shown in the colour of errors. Finishing the queue at a stop is no trouble.
    pub trouble: bool,
}
/// «ждёт 1 фраза», «ждут 4 фразы», «ждут 5 фраз».
pub fn waiting_phrases(count: usize) -> String;
/// The status and the red bar once listening has ended. `error`: why it stopped, if not by the button.
/// `unsaved`: why the last save failed, if one more try failed too.
pub fn end_of_listening(error: Option<String>, unsaved: Option<String>) -> (String, Option<String>);
```

**Правила `keep_capturing`:**
1. Когда `run` кончился и `stopped()` истинно → `Ok(())`, что бы `run` ни вернул.
2. `Err(e)` и `!mended_by_restart(e)` → `Err(e)`.
3. `Err(e)` или `Ok(())` без остановки (захват кончился сам; причина «Захват звука остановился сам») — это сбой:
   - если `!limit.allow(Instant::now())` (`CAPTURE_RESTARTS` за `CAPTURE_WINDOW`) → `Err(«Звук прерывается снова и снова: {e}. Слушание остановлено.»)`;
   - иначе `restarting(e)`, затем `wait(CAPTURE_PAUSE)`. `false` → `Ok(())`;
   - потом `queue.mark_arriving` для каждого из `sources` и снова `run`.

**Правила `Issues`:**
- Отставание начинается при `phrases >= LAG_FROM` и кончается при `phrases == 0`. Между ними видно текущее число.
- Тексты `notice`:

| Неполадка | Текст | `trouble` |
| --- | --- | --- |
| `capture` | «Звук прервался, включаю снова…» | да |
| `whisper` | «Перезапускаю Whisper…» | да |
| `stopping`, ждут N > 0 | «Дорасшифровываю: {waiting_phrases(N)}» | нет |
| `stopping`, ждут 0 | «Сохраняю последнюю фразу…» | нет |
| отставание | «Распознавание отстаёт: {waiting_phrases(N)}» | да |

**`end_of_listening`:**

| `error` | `unsaved` | Статус | Красная полоса |
| --- | --- | --- | --- |
| нет | нет | «Расшифровка остановлена. Разговор сохранён.» | нет |
| нет | `e` | «Расшифровка остановлена. Последние фразы не сохранены на диск» | «Не удалось сохранить комнату: e» |
| `x` | нет | «Расшифровка прервалась» | `x` |
| `x` | `e` | «Расшифровка прервалась. Последние фразы не сохранены на диск» | `x` |

- [ ] **Шаг 1: Написать падающие тесты** в `mod tests` файла `listening.rs`. `phrase` и `marks` — помощники задачи 4.

```rust
/// What `keep_capturing` did with a script of captures: its result, the failures it showed, the pauses it took.
fn capture(script: Vec<Result<(), &'static str>>, stop_after: usize, waits: bool, queue: &WorkQueue) -> (Result<(), String>, Vec<String>, Vec<Duration>) {
    let (runs, stopped) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
    let mut script: VecDeque<_> = script.into();
    let (mut shown, mut pauses) = (vec![], vec![]);
    let result = keep_capturing(&[AudioSource::Microphone, AudioSource::System], queue, || stopped.get(),
        || { runs.set(runs.get() + 1); if runs.get() >= stop_after { stopped.set(true); } script.pop_front().expect("an unexpected capture").map_err(String::from) },
        |reason| shown.push(reason.to_owned()), |pause| { pauses.push(pause); waits });
    (result, shown, pauses)
}

#[test]
fn a_failed_capture_starts_again_after_a_second_and_marks_the_first_phrase_of_each_source() {
    let queue = WorkQueue::default();
    let (result, shown, pauses) = capture(vec![Err("Аудиоустройство не ответило при запуске"), Ok(())], 2, true, &queue);
    assert_eq!((result, shown, pauses), (Ok(()), vec!["Аудиоустройство не ответило при запуске".to_owned()], vec![CAPTURE_PAUSE]));
    for source in [AudioSource::System, AudioSource::System, AudioSource::Microphone, AudioSource::Microphone] { queue.push_phrase(phrase(source, false)); }
    assert_eq!(marks(&queue), [(AudioSource::System, true), (AudioSource::System, false), (AudioSource::Microphone, true), (AudioSource::Microphone, false)]);
}
#[test]
fn the_fourth_capture_failure_within_a_minute_stops_listening() {
    // A capture that ends by itself is a failure too.
    let script = vec![Ok(()), Err("Поток аудиоустройства аварийно завершился"), Err("Поток аудиоустройства аварийно завершился"), Err("Поток аудиоустройства аварийно завершился")];
    let (result, shown, pauses) = capture(script, usize::MAX, true, &WorkQueue::default());
    assert_eq!(result, Err("Звук прерывается снова и снова: Поток аудиоустройства аварийно завершился. Слушание остановлено.".to_owned()));
    assert_eq!((shown[0].as_str(), shown.len(), pauses.len()), ("Захват звука остановился сам", 3, 3));
}
#[test]
fn a_stop_during_the_pause_or_before_the_failure_ends_listening_without_a_restart() {
    let queue = WorkQueue::default();
    assert_eq!(capture(vec![Err("Получатель звука закрыт")], 1, true, &queue), (Ok(()), vec![], vec![]));
    let (result, _, pauses) = capture(vec![Err("Поток аудиоустройства аварийно завершился")], usize::MAX, false, &queue);
    assert_eq!((result, pauses), (Ok(()), vec![CAPTURE_PAUSE]));
    queue.push_phrase(phrase(AudioSource::System, false));
    assert_eq!(marks(&queue), [(AudioSource::System, false)], "no new capture, no mark");
}
#[test]
fn the_device_choice_and_a_bad_device_id_are_never_restarted() {
    for error in ["Выбери микрофон или системный звук", "Некорректный идентификатор аудиоустройства"] {
        assert_eq!(capture(vec![Err(error)], usize::MAX, true, &WorkQueue::default()), (Err(error.to_owned()), vec![], vec![]));
    }
}
#[test]
fn the_lag_shows_from_three_waiting_phrases_until_the_queue_is_empty() {
    let mut issues = Issues::default();
    assert_eq!((issues.waiting(2), issues.notice()), (None, None));
    assert_eq!(issues.waiting(3), Some(true));
    assert_eq!(issues.notice(), Some(Notice { text: "Распознавание отстаёт: ждут 3 фразы".into(), trouble: true }));
    assert_eq!(issues.waiting(1), None);
    assert_eq!(issues.notice().unwrap().text, "Распознавание отстаёт: ждёт 1 фраза");
    assert_eq!(issues.waiting(0), Some(false));
    assert_eq!(issues.notice(), None);
}
#[test]
fn the_most_urgent_notice_is_shown() {
    let mut issues = Issues { capture: true, whisper: true, ..Issues::default() };
    issues.waiting(5);
    assert_eq!(issues.notice().unwrap().text, "Звук прервался, включаю снова…");
    issues.capture = false;
    assert_eq!(issues.notice().unwrap().text, "Перезапускаю Whisper…");
    issues.whisper = false; issues.stopping = true;
    assert_eq!(issues.notice(), Some(Notice { text: "Дорасшифровываю: ждут 5 фраз".into(), trouble: false }));
    issues.waiting(0);
    assert_eq!(issues.notice(), Some(Notice { text: "Сохраняю последнюю фразу…".into(), trouble: false }));
}
#[test]
fn waiting_phrases_agree_with_their_number() {
    let said: Vec<String> = [1, 2, 4, 5, 11, 12, 21, 22, 25, 111].into_iter().map(waiting_phrases).collect();
    assert_eq!(said, ["ждёт 1 фраза", "ждут 2 фразы", "ждут 4 фразы", "ждут 5 фраз", "ждут 11 фраз", "ждут 12 фраз",
                      "ждёт 21 фраза", "ждут 22 фразы", "ждут 25 фраз", "ждут 111 фраз"]);
}
#[test]
fn the_end_of_listening_never_says_saved_when_the_last_save_failed() {
    let end = |error: Option<&str>, unsaved: Option<&str>| end_of_listening(error.map(String::from), unsaved.map(String::from));
    assert_eq!(end(None, None), ("Расшифровка остановлена. Разговор сохранён.".into(), None));
    assert_eq!(end(None, Some("Диск заполнен")), ("Расшифровка остановлена. Последние фразы не сохранены на диск".into(), Some("Не удалось сохранить комнату: Диск заполнен".into())));
    assert_eq!(end(Some("Whisper не запускается: x. Слушание остановлено."), None), ("Расшифровка прервалась".into(), Some("Whisper не запускается: x. Слушание остановлено.".into())));
    assert_eq!(end(Some("сбой"), Some("Диск заполнен")), ("Расшифровка прервалась. Последние фразы не сохранены на диск".into(), Some("сбой".into())));
}
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `listening::`. Ожидание: ошибка сборки, нет `keep_capturing`, `Issues`.

- [ ] **Шаг 3: Дописать `listening.rs` по «Связям» и правилам.**

- [ ] **Шаг 4: Запустить тесты.** Команда Rust с `listening::`. Ожидание: `test result: ok`, вместе с тестами задачи 4.

---

### Задача 6: Ошибка сохранения не останавливает, предупреждения не пропадают

**Файлы:**
- Изменить: `src-tauri/src/session.rs` — `add_speech_shown`, тест.
- Изменить: `src-tauri/src/core.rs` — `AppState`, тест.
- Изменить: `src-tauri/src/lib.rs`:
  - `begin_generation`: `view.error = None` становится `view.clear_error_for_request()`;
  - `AudioEvent::Warning`: `view.error = Some(message)` становится `view.warn_listening(message)`.

**Связи:**
- Ни от кого не зависит.
- Даёт задаче 7, в `core.rs`:

```rust
impl AppState {
    /// Shows a warning of listening in the red bar. A new answer or summary leaves it there.
    pub fn warn_listening(&mut self, message: String);
    /// Before an answer or a summary: clears the red bar unless it shows a warning of listening.
    pub fn clear_error_for_request(&mut self);
    /// The trouble behind `message` has passed: the red bar is cleared if it still shows this very message.
    pub fn withdraw_listening_warning(&mut self, message: &str);
}
```

- Новое закрытое поле `AppState`: `#[serde(skip)] listening_warning: Option<String>` — текст последнего предупреждения от `warn_listening`.
- `clear_error_for_request` очищает `error`, только если `error != listening_warning`.
- Подпись `add_speech_shown` не меняется.

- [ ] **Шаг 1: Написать падающие тесты.**
  - В `session.rs` тест `a_phrase_that_could_not_be_written_stays_shown_and_waits_for_the_next_save` переименовать в `a_phrase_that_could_not_be_written_stays_shown_and_translation_learns_of_it`. Его две проверки перевода с комментарием «As before this change…» заменить:

```rust
// The phrase is on screen and in memory, so translation is told of it as of any other: it is not missed.
assert!(session.translator.waiting());
assert_eq!(session.translation_view().missed, 0);
```

  - Остальное в этом тесте не меняется: возврат файла, `save()`, проверка текста.
  - В `core.rs`:

```rust
#[test]
fn a_new_request_keeps_a_listening_warning_and_clears_other_errors() {
    let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
    state.error = Some("Запрос не завершён".into());
    state.clear_error_for_request();
    assert_eq!(state.error, None);
    state.warn_listening("Распознавание не успевает: часть речи пропущена".into());
    state.clear_error_for_request();
    assert_eq!(state.error.as_deref(), Some("Распознавание не успевает: часть речи пропущена"));
    state.error = Some("Подключи ChatGPT и подтверди лимит подписки".into());
    state.clear_error_for_request();
    assert_eq!(state.error, None, "another message took the bar");
    assert!(serde_json::to_value(&state).unwrap().get("listeningWarning").is_none());
}
#[test]
fn a_save_that_works_again_takes_back_only_its_own_warning() {
    let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
    let warning = "Не удалось сохранить комнату: Диск заполнен. Запись продолжается, сохраню вместе со следующей фразой.";
    state.warn_listening(warning.into());
    state.withdraw_listening_warning(warning);
    assert_eq!(state.error, None);
    state.warn_listening(warning.into());
    state.warn_listening("Распознавание не успевает: часть речи пропущена".into());
    state.withdraw_listening_warning(warning);
    assert_eq!(state.error.as_deref(), Some("Распознавание не успевает: часть речи пропущена"), "the bar shows another message");
}
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `session::` и `core::`. Ожидание: тест сохранения падает на `waiting()`, тест `core` не собирается.

- [ ] **Шаг 3: Изменить код.**
  - `add_speech_shown`: при ошибке `write()` сначала `phrase_added`, если фраза ждёт перевода, потом вернуть ошибку.
  - `core.rs`: методы и поле по «Связям».
  - `lib.rs`: две строки из списка «Файлы».

- [ ] **Шаг 4: Запустить тесты.** Полная команда Rust. Ожидание: `test result: ok`.

---

### Задача 7: Слушание соединяет всё это

Самая большая задача. Её поведение целиком проверяет задача 12 в собранном приложении. Перед сдачей исполнитель сверяет код с правилами ниже, пункт за пунктом.

**Файлы:**
- Изменить: `src-tauri/src/lib.rs`:
  - `start_listening` (поток слушания и поток расшифровки);
  - `stop_listening`, закрытие окна в `on_window_event`;
  - `prepare_audio`;
  - новые помощники `Backend` и `LiveWhisper`.
- Изменить: `src-tauri/src/core.rs` — поля `AppState`.
- Изменить: `src/types.ts`, `src/ui-state.ts`, `src/ui-state.test.mjs`, `src/app.tsx`, `src/styles.css`.
- Изменить: `README.md` — пункт «Сбои» в разделе «Качество расшифровки».

**Связи:**
- Берёт у задачи 1: `journal::write`, `journal::phrase`, `PhraseLine`.
- Берёт у задачи 2: очередь от звука без «очередь заполнена».
- Берёт у задачи 3: `WorkQueue::{push_phrase, waiting, mark_arriving, drain}`, `Amount`, `early::length`.
- Берёт у задачи 4: `Decoder`, `Whisper`, `Outcome`.
- Берёт у задачи 5: `keep_capturing`, `Issues`, `Notice`, `end_of_listening`, `CLOSE_WAIT`.
- Берёт у задачи 6: `AppState::warn_listening`, `AppState::withdraw_listening_warning`.
- Даёт задачам 9 и 12:
  - поле `AppState::listening_notice: Option<listening::Notice>`, в окне `listeningNotice: { text: string; trouble: boolean } | null`;
  - поле `#[serde(skip)] pub listening_issues: listening::Issues`: окно его не получает;
  - в `src/ui-state.ts`:

```ts
/** The line under the listening button. `trouble`: shown in the colour of errors. */
export function soundStatus(state: AppState): { text: string; trouble: boolean }
```

- Новое в `lib.rs`:

```rust
impl Backend {
    /// Starts Whisper with the current settings, as `prepare_audio` did: the worker and what its warm-up said.
    fn launch_whisper(&self) -> Result<(Transcriber, transcription::WarmupResult), String>;
    /// Changes what troubles listening, puts the notice into the view and sends the view if the notice changed.
    fn change_issues(&self, app: &tauri::AppHandle, change: impl FnOnce(&mut listening::Issues));
    /// The phrases waiting for Whisper into the notice: reads the queue under the view lock. Writes the start and the end of a lag.
    fn track_waiting(&self, app: &tauri::AppHandle, queue: &early::WorkQueue);
    /// A warning of listening: the red bar, `[слушание] предупреждение текст=…`, emit.
    fn warn_listening(&self, app: &tauri::AppHandle, message: String);
}
/// The worker of `Backend` for `listening::Decoder`.
struct LiveWhisper { this: Arc<Backend>, app: tauri::AppHandle }
impl listening::Whisper for LiveWhisper { /* the rules below */ }
```

**Правила `LiveWhisper`:**
- `transcribe`: как замыкание сейчас; нет процесса — «Распознавание закрыто».
- `on_graphics_card`: как при включении слушания сейчас.
- `restart`:
  1. При `closing` или `close_requested` — отказ «Приложение закрывается».
  2. `issues.whisper = true`.
  3. Прежний процесс вынуть под блокировкой и закрыть вне её.
  4. `launch_whisper()` — без блокировки `transcriber`.
  5. Под блокировкой снова проверить `closing` и `close_requested`. Если окно уже закрывается, новый процесс сразу закрыть (drop) и вернуть отказ.
  6. Иначе положить его в `transcriber`, поставить `issues.whisper = false` и записать `[whisper] перезапущен модель=… устройство=… загрузка=…с`.
  - `audio_ready` остаётся `true`, `audio_initializing` не трогается. Иначе `update_settings` начал бы второй запуск Whisper.
- `wait`: спит шагами по 100 мс и сразу возвращает `false` при `closing` или `close_requested`. Кнопка «Остановить» перезапуск не прерывает: очередь должна дорасшифроваться.

**Правила потока слушания** — тело после выбора устройств:
1. **Начало.**
   - `listening_issues` и `listening_notice` сбросить, как и сейчас сбрасывается `error`.
   - Журнал: `[слушание] начато комната=<id> микрофон=да|нет звук_компьютера=да|нет`.
2. **Очередь и поток расшифровки.** Как сейчас, одна `Arc<WorkQueue>` и один поток расшифровки на всё слушание. `Closing` остаётся.
3. **Поток расшифровки** создаёт `Decoder::new(LiveWhisper { .. }, queue.clone())`. На каждое `queue.next()`:
   - **Пропуск.**
     - Сразу `track_waiting`.
     - Задания не расшифровываются при `closing` и после `Stop`. Их число и звук считать.
     - Когда очередь кончилась, записать посчитанное: `[слушание] не расшифровано фраз=N звук=S`.
   - **Расшифровка.** Подсказка и язык — как сейчас. Шаг `decode` замерить для `PhraseLine::whisper`.
   - **`Heard`.**
     - Показ, `add_speech_shown`, `sync_saved_room`, `turns.wake()`, `audio_diagnostic` — как сейчас.
     - Сохранение не удалось: `warn_listening(«Не удалось сохранить комнату: {e}. Запись продолжается, сохраню вместе со следующей фразой.»)`, журнал `[комната] сохранение не удалось комната=<id> причина=…`, запомнить `unsaved = Some(e)`. Слушание идёт дальше.
     - Удачное сохранение после неудачного: `withdraw_listening_warning` с текстом того предупреждения. Журнал `[комната] сохранение восстановлено комната=<id>`, `unsaved = None`.
     - Каждая фраза, и с пустым текстом тоже: `journal::phrase`.
   - **`Nothing`:** дальше.
   - **`Skipped`:** `warn_listening(«Whisper не смог расшифровать фразу: часть речи пропущена»)`.
   - **`Stop(message)`:** `audio_ready = false`, общий `failure = Some(message)`, `whisper_gave_up = true`, `this.stop_capture()`.
   - Поток возвращает `struct DecoderEnd { whisper_gave_up: bool, unsaved: Option<String> }`.
4. **Захват.** Поток слушания вызывает `keep_capturing(&sources, &queue, stopped, run, restarting, wait)`:
   - `sources` — источники, для которых выбрано устройство.
   - `stopped` — истинно, если поставлен `cancel` (кнопка или закрытие), идёт `closing` или поток расшифровки записал `failure`.
   - `run`:
     - `early_copies` читается у нынешнего Whisper при каждом запуске;
     - `audio::start_capture(mic.clone(), system.clone(), early_copies)?`;
     - `capture_stop` сохранить; если `cancel` уже стоит → `request_stop()`, как сейчас;
     - `issues.capture = false`;
     - при первом запуске `audio_status` «Слушаю. Нажми «Получить ответ»…», как сейчас;
     - журнал `[звук] захват начат копии=да|нет`.
   - События в `run` — как сейчас, кроме перечисленных:
     - `Segment` с неверной частотой или временем: в очередь не идёт. `queue.mark_arriving(segment.source)`, `warn_listening(«Звуковой фрагмент повреждён: часть речи пропущена»)`, журнал `[звук] некорректный фрагмент источник=… частота=…`.
     - `Segment`: `push_phrase`. Если что-то удалено: `warn_listening(«Распознавание не успевает: часть речи пропущена»)` и журнал `[слушание] пропуск фраз=N звук=S`. Затем `track_waiting`.
     - `Error(e)`: запомнить как ошибку этого захвата. Остановку не просить: после ошибки захват останавливается сам.
     - `Warning`: `warn_listening`.
     - `Route` (Windows): как сейчас, плюс журнал `[звук] устройства источник=… устройств=N`.
     - `Stopped`: конец цикла.
   - Затем `session.join()`. `run` возвращает ошибку захвата, иначе ошибку `join`, иначе `Ok(())`.
   - `restarting(reason)`: журнал `[звук] сбой захвата причина=…`, `issues.capture = true`.
   - `wait(pause)`: шаги по 100 мс; `false` сразу, как только `stopped()`.
   - `Err` из `keep_capturing` — ошибка конца слушания.
5. **Ожидание очереди.**
   - После `keep_capturing`: `queue.close()`, затем ждать поток расшифровки.
   - Если ставится `close_requested` — с первого раза, как это видно, — ждать не дольше `CLOSE_WAIT`. Потом `queue.drain()` и журнал `[слушание] не расшифровано при закрытии фраз=N звук=S`.
   - Затем `join`. Фраза, которая уже расшифровывается, дорасшифровывается. Зависший Whisper сам сдаётся через свои 60 с.
6. **Ещё одна попытка сохранить.** Если `unsaved` есть: ещё раз `session.save()` через `sync_saved_room`.
   - Удача: `unsaved = None`, `withdraw_listening_warning`, журнал «сохранение восстановлено».
   - Неудача: `unsaved = Some(новая причина)`.
7. **Конец.**
   - Как сейчас: `capture_stop`, `capture_cancel`, сжатие.
   - Потом `end_of_listening(ошибка, unsaved)` → `audio_status` и, если есть, `error`.
   - Сбросить `listening_issues` и `listening_notice`, `listening = false`.
   - Журнал: `[слушание] окончено причина=кнопка|закрытие|ошибка`, у ошибки ещё `ошибка=…`.
8. **Whisper сдался.** `whisper_gave_up` → `prepare_audio(app)`.
9. **Закрытие окна.** `close_requested` → `window.close()`, как сейчас.

**Остановка и закрытие:**
- `stop_listening` во время слушания ставит `issues.stopping = true` через `change_issues`. Строку «Сохраняю последнюю фразу…» в `audio_status` больше не пишет.
- Закрытие окна во время слушания (`on_window_event`) делает то же вместо «Сохраняю последнюю фразу перед закрытием…».

**`prepare_audio`:** запуск через `launch_whisper()`. Строки журнала задачи 1 остаются.

**Окно:**
- `types.ts`: `listeningNotice: { text: string; trouble: boolean } | null` в `AppState` и `listeningNotice: null` в `emptyState`.
- `ui-state.ts`: `soundStatus` переносится из `app.tsx`. Пока идёт слушание, текст — `listeningNotice` или «Слушаю». Без слушания всё как сейчас, старое `listeningNotice` не показывается.
- `app.tsx`:
  - строка под кнопкой берёт `soundStatus(state)`;
  - класс `listening-status`, плюс `active` во время слушания и `trouble` при `trouble`;
  - подсказка `title={state.audioStatus}` остаётся.
- `styles.css`: `.listening-status.trouble { color: var(--danger); }`.

- [ ] **Шаг 1: Написать падающий тест окна** в `src/ui-state.test.mjs`. Помощник `state()` — как в файле.

```js
test('the line under the button shows what troubles listening instead of «Слушаю»', () => {
  const s = (more) => ({ ...state(), listeningNotice: null, ...more });
  assert.deepEqual(ui.soundStatus(s({ listening: true })), { text: 'Слушаю', trouble: false });
  assert.deepEqual(ui.soundStatus(s({ listening: true, listeningNotice: { text: 'Перезапускаю Whisper…', trouble: true } })), { text: 'Перезапускаю Whisper…', trouble: true });
  assert.deepEqual(ui.soundStatus(s({ listening: true, listeningNotice: { text: 'Дорасшифровываю: ждут 3 фразы', trouble: false } })), { text: 'Дорасшифровываю: ждут 3 фразы', trouble: false });
  assert.equal(ui.soundStatus(s({ audioReady: false, audioStatus: 'Не удалось запустить распознавание' })).text, 'Не удалось включить распознавание');
  assert.equal(ui.soundStatus(s({ audioReady: false, audioStatus: 'Перезапуск Whisper…' })).text, 'Подготовка звука…');
  assert.equal(ui.soundStatus(s({ listeningNotice: { text: 'Перезапускаю Whisper…', trouble: true } })).text, 'Можно начинать');
  assert.equal(ui.soundStatus(s({ settings: { ...state().settings, micEnabled: false } })).text, 'Выбери источник звука');
});
```

- [ ] **Шаг 2: Убедиться, что тест падает.** `node --test src/ui-state.test.mjs`. Ожидание: `ui.soundStatus is not a function`.

- [ ] **Шаг 3: Сделать окно** по пунктам «Окно». Запустить `node --test src/*.test.mjs` → все `ok`.

- [ ] **Шаг 4: Сделать `core.rs` и `lib.rs`** по «Связям» и правилам.
  - Поток расшифровки по-прежнему вызывает `emit` только для передачи состояния. Он никогда не ждёт главный поток, пока держит `session`: об этом комментарий в нынешнем коде.

- [ ] **Шаг 5: Сверить код с правилами.**
  - Пройти правила `LiveWhisper`, потока слушания, остановки и закрытия по одному. У каждого найти место в коде.
  - `grep -n "WAITING_PHRASES\|Распознавание не успевает за звуком\|Некорректный звуковой фрагмент" src-tauri/src/*.rs` → пусто.
  - `grep -n "journal::write" src-tauri/src/lib.rs`: ни одно значение не берёт текст фразы, заметки, ответа, подготовки или название комнаты.

- [ ] **Шаг 6: README.** В разделе «Качество расшифровки», после пункта «Заевшие повторы», добавить:

```markdown
- **Сбои.** Расшифровка не выключается сама из-за одного сбоя. Если Whisper упал, приложение перезапускает его и расшифровывает фразу ещё раз. Если звук прервался, оно включает его снова через секунду. Пока это идёт, под кнопкой написано, что случилось, а звук ждёт в очереди. Если распознавание отстаёт, там же видно, сколько фраз ждёт. Где речь могла пропасть, фраза начинается с «[Возможен пропуск речи]». Расшифровка останавливается, только если сбой повторяется снова и снова: Whisper падает четвёртый раз за 10 минут или звук прерывается четвёртый раз за минуту. Если комнату не удалось сохранить, запись продолжается, а комната сохранится со следующей фразой. «Остановить» дорасшифровывает всё, что ждёт. Закрытие окна ждёт не дольше 20 секунд.
```

- [ ] **Шаг 7: Полный прогон.** Команды Rust и окна, `npm run build`. Ожидание: всё проходит, новых предупреждений компилятора нет.

---

### Задача 8: Быстрый и подробный ответ

**Файлы:**
- Изменить: `src-tauri/src/context.rs` — `BRIEF_ANSWER`, `answer_note`, тест.
- Изменить: `src-tauri/src/providers.rs` — `Providers::answer` и вызов в тесте.
- Изменить: `src-tauri/src/providers/claude.rs` — `Claude::answer`, вызовы в тестах, новый тест.
- Изменить: `src-tauri/src/lib.rs` — `request_answer`, `summarize_room`, `begin_generation`, строка журнала ответа.
- Создать: `src/hotkeys.ts`, `src/hotkeys.test.mjs`.
- Изменить: `src/answer-panel.tsx`, `src/app.tsx`, `src/styles.css`.
- Изменить: `README.md` — пункт в «Окно во время расшифровки», строки таблицы «Горячие клавиши».

**Связи:**
- Берёт у задачи 1: `journal::write`.
- Даёт задаче 11 `src/hotkeys.ts`:

```ts
export type KeyLike = { key: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; repeat: boolean; isComposing: boolean };
export type WindowShortcut = 'answer' | 'detailedAnswer';
/** Ctrl+Enter: a fast answer; Ctrl+Shift+Enter: a detailed one. Not with Alt or Meta, not a repeat, not while composing. */
export function windowShortcut(event: KeyLike): WindowShortcut | null;
```

- В Rust:

```rust
// context.rs
pub const BRIEF_ANSWER: &str = "Если в указаниях комнаты не сказано иначе, отвечай коротко: 2–5 предложений разговорным языком, без заголовков, списков и таблиц, чтобы ответ можно было сразу сказать вслух.";
/// What follows the task on the first line of an answer: the brief line for a fast answer, then the note about screenshots.
pub fn answer_note(detailed: bool, screenshots: &str) -> String;
// providers.rs
pub async fn answer(&self, provider: ProviderId, prompt: &str, images: &[String], on_delta: DeltaSink, cancel: Arc<AtomicBool>, think: bool) -> Result<Answer, String>;
// providers/claude.rs
pub async fn answer(&mut self, prompt: &str, images: &[String], delta: DeltaSink, cancel: &AtomicBool, closed: &AtomicBool, think: bool) -> Result<Answer, String>;
// lib.rs
#[tauri::command] fn request_answer(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>, detailed: Option<bool>) -> Result<(), String>;
fn begin_generation(app: tauri::AppHandle, this: Arc<Backend>, summary: bool, detailed: bool) -> Result<(), String>;
```

**Правила:**
- **Итог** (`summarize_room`) не меняется: `begin_generation(…, true, true)`, размышление есть, строки о краткости нет.
- **Ответ:**
  - `think = detailed`;
  - заметка к задаче — `answer_note(detailed, заметка о снимках)`;
  - бюджет вычитает всю заметку, как сейчас `note.len() + 1`.
- **ChatGPT и Antigravity** признак `think` не получают: их размышление не меняется.
- **Все прежние вызовы `answer` в тестах** передают `true`.
- **Журнал**, раздел `[ответ]`, одна строка на ответ или итог, когда он кончился:
  - событие `ответ` или `итог`;
  - `сервис=… модель=…`;
  - у ответа ещё `режим=быстрый|подробный`;
  - `запрос=<байт>Б снимков=N первые_слова=…с|нет всего=…с знаков=N`;
  - `исход=готов|отменён|ошибка`, у ошибки ещё `ошибка=…`;
  - модель — выбранная при начале запроса.

- [ ] **Шаг 1: Написать падающие тесты.**
  - `context.rs`:

```rust
#[test]
fn a_fast_answer_asks_for_brevity_right_after_the_task_and_a_detailed_one_does_not() {
    assert_eq!(answer_note(false, ""), BRIEF_ANSWER);
    assert_eq!(answer_note(false, "К запросу приложены снимки экрана."), format!("{BRIEF_ANSWER} К запросу приложены снимки экрана."));
    assert_eq!(answer_note(true, "К запросу приложены снимки экрана."), "К запросу приложены снимки экрана.");
    assert_eq!(answer_note(true, ""), "");
    let prompt = answer_prompt(&[entry(1, "Что такое SSR?")], "", 0, 5000, &RoomPrep::default()).unwrap();
    let noted = with_task_note(&prompt, &answer_note(false, ""));
    let first = noted.lines().next().unwrap();
    assert!(first.starts_with("Задача: ответь на последний вопрос") && first.ends_with(BRIEF_ANSWER), "{first}");
}
```

  - `providers/claude.rs`, только под Linux. Взять поддельный Claude Code из `a_compression_asks_without_thinking_and_the_window_is_remembered`. Общее начало можно вынести в помощник.

```rust
#[cfg(unix)]
#[tokio::test]
async fn a_fast_answer_asks_without_thinking_and_a_detailed_one_as_before() {
    // cli: the fake Claude Code that writes the arguments of each request to calls.txt
    assert_eq!(cli.answer("Вопрос", &[], Arc::new(|_| {}), &no, &no, false).await.unwrap().text, "Готово");
    assert_eq!(cli.answer("Вопрос", &[], Arc::new(|_| {}), &no, &no, true).await.unwrap().text, "Готово");
    let calls = std::fs::read_to_string(folder.join("calls.txt")).unwrap();
    let calls: Vec<&str> = calls.lines().collect();
    assert!(calls[0].contains("\"alwaysThinkingEnabled\":false"), "быстрый — без размышления");
    assert!(!calls[1].contains("alwaysThinkingEnabled"), "подробный — как раньше");
}
```

  - `src/hotkeys.test.mjs`:

```js
import test from 'node:test';
import assert from 'node:assert/strict';
import { windowShortcut } from './hotkeys.ts';
const key = (name, more = {}) => ({ key: name, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, repeat: false, isComposing: false, ...more });
test('Ctrl+Enter asks a fast answer and Ctrl+Shift+Enter a detailed one', () => {
  assert.equal(windowShortcut(key('Enter', { ctrlKey: true })), 'answer');
  assert.equal(windowShortcut(key('Enter', { ctrlKey: true, shiftKey: true })), 'detailedAnswer');
  for (const other of [key('Enter'), key('Enter', { ctrlKey: true, altKey: true }), key('Enter', { ctrlKey: true, metaKey: true }),
                       key('Enter', { ctrlKey: true, repeat: true }), key('Enter', { ctrlKey: true, isComposing: true })])
    assert.equal(windowShortcut(other), null);
});
```

- [ ] **Шаг 2: Убедиться, что тесты падают.**
  - Команда Rust с `context::`. Ожидание: ошибка сборки, нет `answer_note`.
  - `node --test src/hotkeys.test.mjs`. Ожидание: модуля `hotkeys.ts` нет.

- [ ] **Шаг 3: Сделать Rust** по «Связям» и правилам. `Claude::answer` передаёт `think` в `self.request(…)` вместо нынешнего `true`.

- [ ] **Шаг 4: Сделать окно.**
  - `src/hotkeys.ts` — по «Связям».
  - `answer-panel.tsx`:
    - новый обязательный параметр `onDetailed: () => void`;
    - рядом с главной кнопкой, в том же состоянии (не идёт ответ, не нужна настройка модели), кнопка `Подробно`: `className="button answer-detailed"`, `title="Подробный ответ с размышлением · Ctrl+Shift+Enter"`, `aria-keyshortcuts="Control+Shift+Enter"`, `disabled={!enabled}`;
    - главная кнопка получает `aria-keyshortcuts="Control+Enter"`;
    - свёрнутая полоса не меняется.
  - `app.tsx`:
    - `requestAnswer = useCallback((detailed = false) => { if (canAnswer) void run('request_answer', { detailed }); }, …)`;
    - обработчик клавиш берёт `windowShortcut(event)`, остальные условия прежние;
    - `onAnswer={() => requestAnswer()}`, `onDetailed={() => requestAnswer(true)}`.
  - `styles.css`: кнопка «Подробно» в одном ряду с главной, вторичного вида.

- [ ] **Шаг 5: README.**
  - В «Окно во время расшифровки», после пункта «Панель ответа»:

```markdown
- **Быстрый и подробный ответ.** «Получить ответ» и Ctrl+Enter дают быстрый ответ: Claude отвечает без размышления, а все модели — коротко, в 2–5 предложениях, чтобы ответ можно было сразу сказать вслух. Если в «Как отвечать» написано иначе, модель следует подготовке. Кнопка «Подробно» и Ctrl+Shift+Enter дают ответ как раньше: с размышлением и без просьбы о краткости.
```

  - В таблице «Горячие клавиши»: строку «Ctrl+Enter вне поля ввода | Получить ответ» заменить на «… | Получить быстрый ответ» и добавить «Ctrl+Shift+Enter вне поля ввода | Получить подробный ответ».

- [ ] **Шаг 6: Полный прогон.** Команды Rust и окна, `npm run build`. Ожидание: всё проходит. Тест Claude под Linux проверит задача 12.

---

### Задача 9: Слушание во время ответа

**Файлы:**
- Изменить: `src-tauri/src/core.rs` — `busy_beyond_answer`, тест.
- Изменить: `src-tauri/src/lib.rs` — проверка в `start_listening`.
- Изменить: `src/ui-state.ts`, `src/ui-state.test.mjs`, `src/app.tsx`.
- Изменить: `README.md` — пункт в «Окно во время расшифровки».

**Связи:**
- Ни от кого не зависит.
- Даёт:

```rust
impl AppState {
    /// Busy with what an answer is not: a summary, a change of room or of settings. Listening may start only when false.
    pub fn busy_beyond_answer(&self) -> bool;   // busy && !(answer.streaming && !summary_busy)
}
```

- `canStartListening(state)` в `ui-state.ts` вместо `!state.busy` проверяет `(!state.busy || (state.answer.streaming && !state.summaryBusy))`.

- [ ] **Шаг 1: Написать падающие тесты.**
  - `core.rs`:

```rust
#[test]
fn only_an_answer_lets_listening_start_while_the_app_is_busy() {
    let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
    assert!(!state.busy_beyond_answer());
    state.busy = true;
    assert!(state.busy_beyond_answer(), "a change of room or of settings");
    state.answer.streaming = true;
    assert!(!state.busy_beyond_answer(), "an answer");
    state.summary_busy = true;
    assert!(state.busy_beyond_answer(), "a summary");
}
```

  - `src/ui-state.test.mjs`:

```js
test('listening may start while an answer streams but not during a summary or a change', () => {
  const s = (more) => ({ ...state(), ...more });
  assert.equal(ui.canStartListening(s({ busy: true, answer: { text: '', streaming: true } })), true);
  assert.equal(ui.canStartListening(s({ busy: true, summaryBusy: true, answer: { text: '', streaming: false } })), false);
  assert.equal(ui.canStartListening(s({ busy: true, answer: { text: '', streaming: false } })), false);
});
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `core::`, `node --test src/ui-state.test.mjs`. Ожидание: ошибка сборки и `false !== true`.

- [ ] **Шаг 3: Изменить код.**
  - `core.rs`: метод.
  - `start_listening`: `view.busy` становится `view.busy_beyond_answer()`, остальное в отказе прежнее.
  - `ui-state.ts`: условие из «Связей».
  - `app.tsx`: у кнопки слушания из `disabled` убрать `answerBusy`. `summaryBusy` остаётся.

- [ ] **Шаг 4: README.** В «Окно во время расшифровки» добавить:

```markdown
- **Расшифровка во время ответа.** «Начать расшифровку» работает и пока модель пишет ответ. Во время итога, смены комнаты и сохранения настроек — нет.
```

- [ ] **Шаг 5: Полный прогон.** Команды Rust и окна. Ожидание: всё проходит.

---

### Задача 10: Ctrl+Alt+W выводит окно вперёд

**Файлы:**
- Изменить: `src-tauri/src/hotkeys.rs` — действие, сочетание, тесты.
- Изменить: `src-tauri/src/lib.rs` — `install_hotkeys`.
- Изменить: `README.md` — строка таблицы.

**Связи:**
- Ни от кого не зависит.
- Даёт задаче 11:
  - `HotkeyAction::ShowWindow`;
  - `bindings() -> [(Shortcut, HotkeyAction, &'static str); 4]`, первым — `(Shortcut::new(modifiers, Code::KeyW), HotkeyAction::ShowWindow, "Ctrl+Alt+W")`.

- [ ] **Шаг 1: Написать падающие тесты** в `hotkeys.rs`.

```rust
#[test]
fn ctrl_alt_w_shows_the_window() {
    let modifiers = Some(Modifiers::CONTROL | Modifiers::ALT);
    assert_eq!(action(&Shortcut::new(modifiers, Code::KeyW), ShortcutState::Pressed), Some(HotkeyAction::ShowWindow));
    assert_eq!(action(&Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyW), ShortcutState::Pressed), None);
}
#[test]
fn every_combination_action_and_label_is_its_own() {
    let all = bindings();
    for (i, (key, act, label)) in all.iter().enumerate() {
        for (other_key, other_act, other_label) in &all[i + 1..] { assert!(key != other_key && act != other_act && label != other_label); }
    }
}
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** Команда Rust с `hotkeys::`. Ожидание: нет `ShowWindow`.

- [ ] **Шаг 3: Изменить код.**
  - `hotkeys.rs` — по «Связям».
  - `install_hotkeys`: `HotkeyAction::ShowWindow => if let Err(error) = show_main_window(app) { listener.fail(app, error); }`. Больше ничего: не открывает окон и не трогает комнату.
  - Ошибку регистрации покажет и запишет в журнал прежний код (задача 1).

- [ ] **Шаг 4: README.** Первая строка таблицы «Горячие клавиши»: «Ctrl+Alt+W | Вывести окно приложения вперёд».

- [ ] **Шаг 5: Запустить тесты.** Команда Rust. Ожидание: `test result: ok`.

---

### Задача 11: Окно «Горячие клавиши»

**Файлы:**
- Изменить: `src/hotkeys.ts`, `src/hotkeys.test.mjs`.
- Создать: `src/hotkeys-dialog.tsx`.
- Изменить: `src/icons.tsx` — иконка `keyboard`.
- Изменить: `src/rooms-panel.tsx` — кнопка внизу списка комнат.
- Изменить: `src/controls-dialog.tsx` — кнопка вместо трёх строк.
- Изменить: `src/app.tsx` — окно, F1.
- Изменить: `src/styles.css`, `README.md`.

**Связи:**
- Берёт у задачи 8: `windowShortcut`, `KeyLike`.
- Берёт у задачи 10: четыре сочетания в `hotkeys.rs`.
- Даёт:

```ts
// src/hotkeys.ts
export type Hotkey = { keys: string; action: string };
export const GLOBAL_TITLE = 'Работают везде, даже когда окно свёрнуто или позади';
export const WINDOW_TITLE = 'Работают в окне приложения';
export const GLOBAL_HOTKEYS: readonly Hotkey[];
export const WINDOW_HOTKEYS: readonly Hotkey[];
export const HOTKEYS_NOTE = 'Сочетания с Ctrl+Alt работают, пока приложение запущено.';
export type WindowShortcut = 'answer' | 'detailedAnswer' | 'hotkeys';   // F1 without modifiers: 'hotkeys'
// src/hotkeys-dialog.tsx
export function HotkeysDialog({ open, hotkeyError, onClose }: { open: boolean; hotkeyError: string | null; onClose: () => void }): JSX.Element;
// src/rooms-panel.tsx and src/controls-dialog.tsx: a new prop onHotkeys: () => void
```

**Строки списка** — по замыслу, с заглавной буквы:

| `keys` | `action` |
| --- | --- |
| Ctrl+Alt+W | Показать окно |
| Ctrl+Alt+S | Снимок экрана в открытую комнату |
| Ctrl+Alt+N | Новая комната |
| Ctrl+Alt+M | Настройки |
| Ctrl+Enter | Быстрый ответ |
| Ctrl+Shift+Enter | Подробный ответ |
| Ctrl+Enter в поле заметки | Сохранить заметку |
| F1 | Этот список |
| Esc | Закрыть открытое окно |
| ← → Home End | Переключить «Разговор», «Итог», «Подготовку», когда выбрана вкладка |

- Первые четыре строки — `GLOBAL_HOTKEYS`, остальные — `WINDOW_HOTKEYS`.
- Строку «Ctrl+Enter в поле заметки» добавил Claude: README уже называет это сочетание, а список должен быть полным.

- [ ] **Шаг 1: Написать падающие тесты** в `src/hotkeys.test.mjs`. `key` — помощник задачи 8.

```js
import { readFileSync } from 'node:fs';
import { GLOBAL_HOTKEYS, WINDOW_HOTKEYS } from './hotkeys.ts';
test('the list has every global combination of hotkeys.rs and no other', () => {
  const source = readFileSync(new URL('../src-tauri/src/hotkeys.rs', import.meta.url), 'utf8');
  const registered = [...source.matchAll(/"(Ctrl\+Alt\+[A-Z])"/g)].map(match => match[1]).sort();
  assert.equal(registered.length, 4);
  assert.deepEqual(GLOBAL_HOTKEYS.map(hotkey => hotkey.keys).sort(), registered);
});
test('the window list names both answers, the list itself, Esc and the tab keys', () => {
  assert.deepEqual(WINDOW_HOTKEYS.map(hotkey => hotkey.keys), ['Ctrl+Enter', 'Ctrl+Shift+Enter', 'Ctrl+Enter в поле заметки', 'F1', 'Esc', '← → Home End']);
});
test('F1 opens the list', () => {
  assert.equal(windowShortcut(key('F1')), 'hotkeys');
  assert.equal(windowShortcut(key('F1', { ctrlKey: true })), null);
});
```

- [ ] **Шаг 2: Убедиться, что тесты падают.** `node --test src/hotkeys.test.mjs`. Ожидание: нет `GLOBAL_HOTKEYS`.

- [ ] **Шаг 3: Сделать список и окно.**
  - **`hotkeys.ts`** — по «Связям» и таблице.
  - **`hotkeys-dialog.tsx`:**
    - `<dialog>` как в `controls-dialog.tsx`: `showModal` при `open`, Esc и крестик закрывают;
    - заголовок «Горячие клавиши»;
    - две группы с заголовками `GLOBAL_TITLE` и `WINDOW_TITLE`, клавиши в `<kbd>`;
    - под ними `HOTKEYS_NOTE`, ниже `hotkeyError` с `role="alert"`, если ошибка есть.
  - **`icons.tsx`:** иконка `keyboard` — прямоугольник с клавишами, тем же штрихом, что у остальных.
  - **`rooms-panel.tsx`:** в `rooms-local-note`, рядом с «Настройками», кнопка с иконкой `keyboard` и подписью «Горячие клавиши» (`rail-caption`), `aria-keyshortcuts="F1"`, `title="Горячие клавиши · F1"`, вызывает `onHotkeys`.
  - **`controls-dialog.tsx`:** блок `hotkeys-help` вместо трёх строк и «Работают, пока приложение запущено.» показывает кнопку «Горячие клавиши» (`onHotkeys`) и, как сейчас, `hotkeyError`.
  - **`app.tsx`:**
    - состояние `hotkeysOpen`;
    - F1 (`windowShortcut` даёт `'hotkeys'`) → `preventDefault()` и открыть. Работает и в поле ввода, и поверх другого открытого окна; закрытие возвращает к нему;
    - условия Ctrl+Enter получают `!hotkeysOpen`;
    - смена комнаты закрывает и это окно, как остальные;
    - `onHotkeys` для `RoomsPanel` и `ControlsDialog`.
  - **`styles.css`:** окно в стиле прочих `settings-dialog`.

- [ ] **Шаг 4: README.** Таблица «Горячие клавиши» — строка «F1 | Открыть список горячих клавиш». Под таблицей первым предложением: «Список всех клавиш открывается клавишей F1 или кнопкой «Горячие клавиши» внизу списка комнат.»

- [ ] **Шаг 5: Полный прогон.** `node --test src/*.test.mjs`, `npm run build`. Ожидание: всё проходит.

---

### Задача 12: Проверка целиком

**Файлы:** вне git — `artifacts/real-app-check/` (сценарии и записи проверки).

- [ ] **Шаг 1: Полный прогон на Windows.** Команды Rust и окна, `npm run build`. Ожидание: всё проходит. Числа тестов привести в отчёте.

- [ ] **Шаг 2: Linux.** Команда Linux из общих требований. Ожидание: тесты Rust (с `a_fast_answer_asks_without_thinking_and_a_detailed_one_as_before`) и Python проходят.

- [ ] **Шаг 3: Личные данные.**
  - `git diff HEAD` и новые файлы: нет имён людей и путей `C:\Users\<имя>`.
  - Каждый вызов `journal::write` в `src-tauri/src`: ни одно значение не берёт текст разговора, заметки, ответа, итога, запроса, подготовки, название комнаты.

- [ ] **Шаг 4: Сборка.**
  - Из Bash: `powershell.exe -NoProfile -ExecutionPolicy Bypass -File Build.ps1 > artifacts/real-app-check/last-build.log 2>&1` → `desktop-dist\WhileWeTalk.exe` со свежим временем.
  - Пока идёт сборка, файлы в `src/` не править.

- [ ] **Шаг 5: Проверка в собранном приложении без модели. Только с согласия пользователя.**
  - **Условия.**
    - Приложение пользователя должно быть закрыто: процессы `while-we-talk.exe` и `WhileWeTalk.exe`. Закрывает его сам пользователь.
    - Проверка работает только в комнате, которую создала сама.
    - Включён только «Звук компьютера»: микрофон пользователя в комнату не пишется.
    - `settings.json` возвращается при любом выходе. Образец — `artifacts/real-app-check/audit.mjs`.
  - **Что проверить:**
    1. Ctrl+Alt+W, нажатое в другом окне, выводит приложение вперёд.
    2. F1 открывает список, Esc его закрывает. Кнопка внизу списка комнат и кнопка в настройках тоже открывают список. В нём 4 + 6 строк.
    3. «Открыть папку журнала» открывает `%APPDATA%\local.sobesednik.desktop\logs`. В файле дня есть строки `запуск` и `whisper готов`.
    4. Расшифровка с проигрыванием записи, как в `artifacts/real-app-check/speech-speed/early/live-check.mjs`:
       - фразы появляются;
       - в журнале строки `фраза` без текста.
    5. Во время расшифровки остановить процесс Whisper, по его id: `python.exe` с `whisper_worker.py` в командной строке, это дочерний процесс проверяемой сборки. Ожидание:
       - под кнопкой «Перезапускаю Whisper…»;
       - следующая фраза появляется;
       - в журнале `сбой` и `перезапущен`.
    6. «Остановить»: под кнопкой «Дорасшифровываю…» или «Сохраняю последнюю фразу…», затем статус «Расшифровка остановлена. Разговор сохранён.».
  - **Итог.** Записи сохранить в `artifacts/real-app-check/`. Если пользователь не разрешил проверку, написать в отчёте прямо: в собранном приложении не проверено.

- [ ] **Шаг 6: Живые ответы модели. Только с отдельного согласия: они тратят лимит подписки.** В своей комнате:
  1. «Получить ответ»: в журнале `режим=быстрый`, ответ — 2–5 предложений без заголовков и списков.
  2. «Подробно»: `режим=подробный`.
  3. Пока пишется ответ, «Начать расшифровку» работает.

  Без согласия написать в отчёте прямо: живые ответы не проверены.
