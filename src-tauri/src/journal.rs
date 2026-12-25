//! The journal: one text file per day with what happened in the app. It never holds the text of the
//! conversation, notes, answers, summaries, requests or preparation, room titles or pictures.
//! It never stops the app: every error is skipped silently.
use crate::audio::AudioSource;
use chrono::{DateTime, Duration as Age, FixedOffset, NaiveDate};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};

pub const KEEP_DAYS: i64 = 14;
pub const DAY_LIMIT: u64 = 10 * 1024 * 1024;
pub const FULL: &str = "журнал за день заполнен";
/// Under this key stands what a program said about its own failure. It alone may be longer than the other values.
pub const RAW: &str = "подробности";
pub const RAW_LIMIT: usize = 2000;
const VALUE_LIMIT: usize = 300;
const FILE_PREFIX: &str = "while-we-talk-";
const FILE_SUFFIX: &str = ".log";

/// The part of the app a line belongs to. Written as: приложение, звук, whisper, слушание, комната, ответ, перевод, сжатие, подключение, клавиши, сбой.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part { App, Sound, Whisper, Listening, Room, Answer, Translation, Compression, Connection, Keys, Failure }

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::App => "приложение", Part::Sound => "звук", Part::Whisper => "whisper", Part::Listening => "слушание",
            Part::Room => "комната", Part::Answer => "ответ", Part::Translation => "перевод", Part::Compression => "сжатие",
            Part::Connection => "подключение", Part::Keys => "клавиши", Part::Failure => "сбой",
        }
    }
}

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

/// A duration as the journal writes it: `0.41с`.
pub fn seconds(duration: Duration) -> String { format!("{:.2}с", duration.as_secs_f64()) }

/// A source of sound as the journal writes it: `microphone`, `system`.
pub fn source(source: AudioSource) -> &'static str {
    match source { AudioSource::System => "system", AudioSource::Microphone => "microphone" }
}

/// A length of sound as the journal writes it: `4.8с`.
pub fn sound(length: Duration) -> String { format!("{:.1}с", length.as_secs_f64()) }

fn none_or(value: Option<String>) -> String { value.unwrap_or_else(|| "нет".to_string()) }

pub fn phrase_details(line: &PhraseLine) -> Vec<(&'static str, String)> {
    vec![
        ("источник", source(line.source).to_string()),
        ("звук", sound(line.sound)),
        ("ожидание", seconds(line.waited)),
        ("whisper", seconds(line.whisper)),
        ("проба", if line.early_text { "да" } else { "нет" }.to_string()),
        ("показана", none_or(line.shown_after.map(seconds))),
        ("знаков", line.letters.to_string()),
        ("сохранение", none_or(line.saving.map(|time| format!("{}мс", time.as_millis())))),
    ]
}

/// `поток=<name or «без имени»>`, `место=<file>:<line>`. The message of a panic is never taken.
pub fn panic_details(thread: Option<&str>, file: &str, line: u32) -> Vec<(&'static str, String)> {
    vec![("поток", thread.unwrap_or("без имени").to_string()), ("место", format!("{file}:{line}"))]
}

/// `[звук] фраза …`
pub fn phrase(line: &PhraseLine) { write(Part::Sound, "фраза", &phrase_details(line)); }

/// while-we-talk-2026-12-16.log
pub fn file_name(day: NaiveDate) -> String { format!("{FILE_PREFIX}{}{FILE_SUFFIX}", day.format("%Y-%m-%d")) }

/// The folder of the user, read once: `USERPROFILE` in Windows, `HOME` elsewhere.
fn home() -> Option<&'static str> {
    static HOME: OnceLock<Option<String>> = OnceLock::new();
    HOME.get_or_init(|| std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok()).as_deref()
}

/// `value` with the folder of the user `home` written as `~`, also where the folder is written with `/` or `\\` for `\`.
/// A folder shorter than 4 letters without its closing `\` and `/`, a root like `/` or `C:\`, is never replaced.
fn hide_home(value: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(|home| home.trim_end_matches(['\\', '/'])) else { return value.to_owned() };
    if home.chars().count() < 4 { return value.to_owned(); }
    // In Windows the same folder may come with `/`, and in the errors of Python with `\\`; elsewhere all are one and the same.
    value.replace(home, "~").replace(&home.replace('\\', "/"), "~").replace(&home.replace('\\', r"\\"), "~")
}

fn clean_value(value: &str, limit: usize) -> String {
    // The folder of the user carries the name of the user, and a journal may be sent to get help.
    let value = hide_home(value, home());
    let flat: String = value.chars().map(|letter| match letter { '"' => '\'', '\r' | '\n' | '\t' => ' ', other => other }).collect();
    let flat = if flat.chars().count() > limit { format!("{}…", flat.chars().take(limit).collect::<String>()) } else { flat };
    if flat.is_empty() || flat.contains(' ') { format!("\"{flat}\"") } else { flat }
}

pub fn format_line(now: DateTime<FixedOffset>, part: Part, event: &str, details: &[(&str, String)]) -> String {
    let mut line = format!("{} [{}] {event}", now.format("%Y-%m-%d %H:%M:%S%.3f %:z"), part.name());
    for (key, value) in details {
        line.push(' ');
        line.push_str(key);
        line.push('=');
        line.push_str(&clean_value(value, if *key == RAW { RAW_LIMIT } else { VALUE_LIMIT }));
    }
    line.push('\n');
    line
}

/// The file of the day that is open.
struct Day {
    date: NaiveDate,
    file: File,
    bytes: u64,
    full: bool,
}

pub struct Journal {
    folder: PathBuf,
    limit: u64,
    day: Mutex<Option<Day>>,
}

impl Journal {
    /// Removes the day files of the journal older than KEEP_DAYS before `today`. Creates nothing.
    pub fn open(folder: PathBuf, today: NaiveDate, limit: u64) -> Journal {
        let oldest = today - Age::days(KEEP_DAYS);
        if let Ok(entries) = fs::read_dir(&folder) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let date = name.to_str()
                    .and_then(|name| name.strip_prefix(FILE_PREFIX))
                    .and_then(|name| name.strip_suffix(FILE_SUFFIX))
                    .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());
                if date.is_some_and(|date| date < oldest) { let _ = fs::remove_file(entry.path()); }
            }
        }
        Journal { folder, limit, day: Mutex::new(None) }
    }

    /// Appends one line to the file of the local date of `now`, creating the folder and the file when needed.
    pub fn line(&self, now: DateTime<FixedOffset>, part: Part, event: &str, details: &[(&str, String)]) {
        let Ok(mut guard) = self.day.lock() else { return };
        let date = now.date_naive();
        if guard.as_ref().map(|day| day.date) != Some(date) {
            *guard = open_day(&self.folder, date, self.limit);
        }
        let Some(day) = guard.as_mut() else { return };
        if day.full { return; }
        let line = format_line(now, part, event, details);
        let text = if day.bytes + line.len() as u64 > self.limit {
            day.full = true;
            format_line(now, Part::App, FULL, &[])
        } else { line };
        // A failed write is skipped like every other error: the journal never stops the app.
        if day.file.write_all(text.as_bytes()).is_ok() { day.bytes += text.len() as u64; }
    }
}

/// Opens the file of `date` for appending. A day is full when its file has reached the limit or already ends with `FULL`.
fn open_day(folder: &Path, date: NaiveDate, limit: u64) -> Option<Day> {
    fs::create_dir_all(folder).ok()?;
    let mut file = OpenOptions::new().read(true).append(true).create(true).open(folder.join(file_name(date))).ok()?;
    let bytes = file.metadata().ok()?.len();
    let marker = format!("{FULL}\n");
    let tail = (marker.len() as u64).min(bytes);
    let mut end = vec![0u8; tail as usize];
    file.seek(SeekFrom::Start(bytes - tail)).ok()?;
    file.read_exact(&mut end).ok()?;
    Some(Day { date, file, bytes, full: bytes >= limit || end.ends_with(marker.as_bytes()) })
}

static JOURNAL: OnceLock<Journal> = OnceLock::new();

/// The journal of the app, in a `OnceLock`: `Journal::open(folder, today, DAY_LIMIT)`, today by `chrono::Local`.
pub fn init(folder: PathBuf) {
    let _ = JOURNAL.set(Journal::open(folder, chrono::Local::now().date_naive(), DAY_LIMIT));
}

/// The folder given to `init`.
pub fn folder() -> Option<PathBuf> { JOURNAL.get().map(|journal| journal.folder.clone()) }

/// One line in today's file. Does nothing before `init` and on any error: the journal never stops the app.
/// Never pass the text of the conversation, notes, answers, summaries, requests or preparation, room titles or pictures.
/// A room is named by its id.
pub fn write(part: Part, event: &str, details: &[(&str, String)]) {
    if let Some(journal) = JOURNAL.get() { journal.line(chrono::Local::now().fixed_offset(), part, event, details); }
}

/// `std::panic::set_hook`: a line `[сбой] паника поток=… место=…`, then the hook that was there before.
pub fn catch_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info: &std::panic::PanicHookInfo<'_>| {
        let thread = std::thread::current();
        let (file, line) = info.location().map_or(("?", 0), |place| (place.file(), place.line()));
        write(Part::Failure, "паника", &panic_details(thread.name(), file, line));
        previous(info);
    }));
}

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
    fn connections_have_a_part_of_their_own() {
        let line = format_line(at("2026-12-23 20:42:09.418 +06:00"), Part::Connection, "проверка", &[("сервис", "claude".into())]);
        assert_eq!(line, "2026-12-23 20:42:09.418 +06:00 [подключение] проверка сервис=claude\n");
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
    fn only_the_raw_text_may_be_long() {
        let line = format_line(at("2026-12-24 20:42:09.418 +06:00"), Part::Whisper, "не запустился", &[("причина", "ж".repeat(400)), (RAW, "щ".repeat(2500))]);
        assert_eq!((line.matches('ж').count(), line.matches('щ').count()), (300, 2000));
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
    fn the_user_folder_is_written_as_a_tilde() {
        let windows = Some(r"X:\Profiles\person");
        assert_eq!(hide_home(r"нет доступа к X:\Profiles\person\AppData\room.json", windows), r"нет доступа к ~\AppData\room.json");
        assert_eq!(hide_home("нет доступа к X:/Profiles/person/AppData/room.json", windows), "нет доступа к ~/AppData/room.json");
        // Python doubles the slashes of a path in its errors.
        assert_eq!(hide_home(r"[Errno 2] No such file or directory: 'X:\\Profiles\\person\\AppData\\model.bin'", windows),
            r"[Errno 2] No such file or directory: '~\\AppData\\model.bin'");
        assert_eq!(hide_home("/srv/person/.config/room.json", Some("/srv/person")), "~/.config/room.json");
        assert_eq!(hide_home("/srv/person/.config/room.json", Some("/srv/person/")), "~/.config/room.json", "the folder without its closing /");
    }
    #[test]
    fn a_root_or_no_folder_leaves_the_value_as_it_is() {
        for home in [Some("/"), Some("C:\\"), None] {
            assert_eq!(hide_home("/srv/person/.config/room.json", home), "/srv/person/.config/room.json");
            assert_eq!(hide_home(r"C:\Profiles\person\room.json", home), r"C:\Profiles\person\room.json");
        }
    }
    #[test]
    fn a_path_in_the_user_folder_reaches_the_journal_with_a_tilde() {
        // The folder of whoever runs the tests is only read here: the tests run side by side, the environment never changes.
        let Some(folder) = home().map(|home| home.trim_end_matches(['\\', '/'])).filter(|home| home.chars().count() >= 4) else { return };
        let line = format_line(at("2026-12-16 20:42:09.418 +06:00"), Part::Room, "сохранение не удалось", &[("причина", format!("{folder}/room.json"))]);
        assert!(line.ends_with(" причина=~/room.json\n"), "{line}");
    }
    #[test]
    fn a_panic_line_names_the_thread_and_the_place_but_never_the_message() {
        assert_eq!(panic_details(Some("listening"), "src/lib.rs", 812), vec![("поток", "listening".to_string()), ("место", "src/lib.rs:812".to_string())]);
        assert_eq!(panic_details(None, "src/early.rs", 7)[0], ("поток", "без имени".to_string()));
    }
}
