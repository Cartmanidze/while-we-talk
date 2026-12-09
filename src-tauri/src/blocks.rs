//! Blocks of phrases: the history reads the same in the window, in the copied text and in a request to a model.

use crate::core::{TranscriptEntry, SCREENSHOT_TEXT};

/// A pause after which the same source starts a new block: the same as in the history on screen.
pub const BLOCK_PAUSE_MS: i64 = 120_000;
/// Long speech repeats its time on this grid of the clock. The window uses the same grid.
pub const TIME_MARK_MS: i64 = 300_000;
const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

pub fn local_time<Tz: chrono::TimeZone>(at: &str, zone: &Tz) -> Option<chrono::DateTime<Tz>> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|time| time.with_timezone(zone))
}
pub fn day_label<Tz: chrono::TimeZone>(time: &chrono::DateTime<Tz>) -> String {
    use chrono::Datelike;
    format!("{} {} {} г.", time.day(), MONTHS[time.month0() as usize], time.year())
}
pub fn clock_label<Tz: chrono::TimeZone>(time: &chrono::DateTime<Tz>) -> String {
    use chrono::Timelike;
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// The name of a source, as the window shows it.
pub fn source_label(source: &str) -> &'static str {
    match source {
        "microphone" => "Микрофон",
        "system" => "Звук компьютера",
        "assistant" => "Ответ модели",
        "screenshot" => SCREENSHOT_TEXT,
        _ => "Заметка",
    }
}

/// Where an entry stands among the blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The entry starts a block, so it needs a heading.
    pub heading: bool,
    /// The label of the day, when a new day starts with this entry.
    pub day: Option<String>,
    /// The time of the entry as «чч:мм», or its stored `at` when that cannot be read.
    pub clock: String,
}

/// Goes through the entries in their order and tells where each one stands.
/// A new block starts when another source speaks, after two minutes of silence,
/// on a new five minutes of the clock and on a new day. A model answer and a screenshot always stand alone.
pub struct Blocks<'z, Tz: chrono::TimeZone> {
    zone: &'z Tz,
    day: Option<chrono::NaiveDate>,
    previous: Option<(String, Option<i64>)>,
}
impl<'z, Tz: chrono::TimeZone> Blocks<'z, Tz> {
    pub fn new(zone: &'z Tz) -> Self {
        Self { zone, day: None, previous: None }
    }
    pub fn next(&mut self, entry: &TranscriptEntry) -> Place {
        let time = local_time(&entry.at, self.zone);
        let at = time.as_ref().map(chrono::DateTime::timestamp_millis);
        let mut heading = entry.source == "assistant" || entry.source == "screenshot" || match &self.previous {
            Some((source, Some(before))) => *source != entry.source
                || at.is_none_or(|at| at - before >= BLOCK_PAUSE_MS || at.div_euclid(TIME_MARK_MS) != before.div_euclid(TIME_MARK_MS)),
            _ => true,
        };
        let mut day = None;
        if let Some(time) = &time {
            if self.day != Some(time.date_naive()) {
                self.day = Some(time.date_naive());
                heading = true;
                day = Some(day_label(time));
            }
        }
        self.previous = Some((entry.source.clone(), at));
        Place { heading, day, clock: time.as_ref().map_or_else(|| entry.at.clone(), clock_label) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn said(source: &str, at: &str) -> TranscriptEntry {
        TranscriptEntry { source: source.into(), at: at.into(), text: "Фраза".into(), ..Default::default() }
    }
    #[test]
    fn blocks_follow_the_rules_of_the_window() {
        let omsk = chrono::FixedOffset::east_opt(6 * 3600).unwrap();
        let mut blocks = Blocks::new(&omsk);
        let day = |text: &str| Some(text.to_string());
        let steps = [
            ("system", "2026-12-04T09:01:00Z", true, day("4 декабря 2026 г."), "15:01"),
            ("system", "2026-12-04T09:02:59Z", false, None, "15:02"),     // 119 с — тот же блок
            ("system", "2026-12-04T09:04:30Z", false, None, "15:04"),
            ("system", "2026-12-04T09:05:10Z", true, None, "15:05"),      // новая пятиминутка
            ("microphone", "2026-12-04T09:05:20Z", true, None, "15:05"),  // другой источник
            ("microphone", "2026-12-04T09:07:20Z", true, None, "15:07"),  // 120 с тишины
            ("assistant", "2026-12-04T09:07:30Z", true, None, "15:07"),
            ("assistant", "2026-12-04T09:07:40Z", true, None, "15:07"),   // ответ модели всегда отдельно
            ("screenshot", "2026-12-04T09:07:50Z", true, None, "15:07"),
            ("screenshot", "2026-12-04T09:07:55Z", true, None, "15:07"),  // снимок тоже
            ("system", "2026-12-05T08:00:00Z", true, day("5 декабря 2026 г."), "14:00"),
            ("system", "вчера", true, None, "вчера"),
        ];
        for (source, at, heading, new_day, clock) in steps {
            assert_eq!(blocks.next(&said(source, at)), Place { heading, day: new_day, clock: clock.into() }, "{source} {at}");
        }
    }
    #[test]
    fn sources_are_named_as_in_the_window() {
        assert_eq!(["microphone", "system", "assistant", "screenshot", "user", "что-то"].map(source_label),
            ["Микрофон", "Звук компьютера", "Ответ модели", "Снимок экрана", "Заметка", "Заметка"]);
    }
}
