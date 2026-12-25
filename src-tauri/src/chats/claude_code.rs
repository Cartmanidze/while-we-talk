//! Chats of Claude Code: `projects/<folder>/<id>.jsonl` in its folder, a record on a line, new records at the end.

use super::{each_line, one_line, project_name, question_and_answer, time_label, valid_id, without_blocks, written, ChatInfo, Message, Program, Speaker};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{borrow::Cow, fs::{self, File}, io::{self, BufRead, BufReader, Read, Seek, SeekFrom}, path::{Path, PathBuf}};

/// The list reads this much of the beginning and of the end of every chat.
const EDGE: u64 = 64 * 1024;
/// How far from the end the name of a chat is looked for when Claude Code did not repeat it at the very end.
const NAME_WITHIN: u64 = 4 * 1024 * 1024;
/// How far from the beginning the first words of the person are looked for.
const FIRST_WORDS_WITHIN: usize = 8 * 1024 * 1024;
/// What Claude Code puts beside the words of the person: notes for its model, events, pages it shows and output of its commands.
const ADDED: [&str; 13] = ["system-reminder", "artifact-view-context", "task-notification", "side-sessions-event", "ci-monitor-event",
    "local-command-stdout", "local-command-stderr", "local-command-caveat", "bash-input", "bash-stdout", "bash-stderr", "ide_opened_file", "ide_selection"];

/// A line of a chat, as far as it matters here. What may hold megabytes stays unread until it is needed.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    is_meta: Option<bool>,
    is_sidechain: Option<bool>,
    is_compact_summary: Option<bool>,
    cwd: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    #[serde(borrow)]
    entrypoint: Option<Cow<'a, str>>,
    #[serde(borrow)]
    origin: Option<&'a RawValue>,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    #[serde(borrow)]
    attachment: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_use_result: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Said<'a> {
    #[serde(borrow)]
    model: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: &'a RawValue,
}
#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    text: Option<String>,
}
#[derive(Deserialize)]
struct Origin<'a> {
    #[serde(borrow)]
    kind: Cow<'a, str>,
}
/// A message sent while Claude Code was working.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    command_mode: Option<Cow<'a, str>>,
    #[serde(borrow)]
    origin: Option<&'a RawValue>,
    #[serde(borrow)]
    prompt: Option<&'a RawValue>,
}

/// Every chat with words of a person.
pub fn list(home: &Path) -> Vec<ChatInfo> {
    let files = folders(home).into_iter().filter_map(|folder| fs::read_dir(folder).ok()).flatten().flatten().map(|entry| entry.path());
    files.filter(|file| file.extension().is_some_and(|extension| extension == "jsonl")).filter_map(|file| info(&file)).collect()
}

fn folders(home: &Path) -> Vec<PathBuf> {
    fs::read_dir(home.join("projects")).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// The chat in `file` for the list, from the beginning and the end of the file. None: nobody wrote anything there, or a script did.
pub fn info(file: &Path) -> Option<ChatInfo> {
    let id = file.file_stem()?.to_str().filter(|id| valid_id(id))?;
    let mut source = File::open(file).ok()?;
    let about = source.metadata().ok()?;
    let mut facts = Facts::default();
    let mut part = Vec::new();
    source.by_ref().take(EDGE).read_to_end(&mut part).ok()?;
    facts.learn(&part);
    let end = about.len().saturating_sub(EDGE).max(EDGE);
    if end < about.len() {
        part.clear();
        source.seek(SeekFrom::Start(end)).ok()?;
        source.by_ref().take(EDGE).read_to_end(&mut part).ok()?;
        if !facts.learn(&part) {
            source.seek(SeekFrom::Start(about.len().saturating_sub(NAME_WITHIN))).ok()?;
            facts.find_names(BufReader::with_capacity(1 << 20, source)).ok()?;
        }
    }
    if facts.from_script && !facts.from_window { return None; }
    let words = facts.first_words.or_else(|| first_words(file))?;
    let title = facts.named.or(facts.guessed).unwrap_or(words);
    Some(ChatInfo { program: Program::ClaudeCode, id: id.to_owned(), title: one_line(&title), project: project_name(&facts.cwd.unwrap_or_default()),
        updated_at: time_label(about.modified().ok()?) })
}

/// What a part of a chat says about it.
#[derive(Default)]
struct Facts {
    /// The name the person gave, and the one Claude Code came up with: the last of each.
    named: Option<String>,
    guessed: Option<String>,
    first_words: Option<String>,
    cwd: Option<String>,
    /// `claude -p` wrote there, and something that a person talks in. Claude Code leaves the runs of `-p` out of its own list too.
    from_script: bool,
    from_window: bool,
}
impl Facts {
    /// Tells whether the person named the chat in this part.
    fn learn(&mut self, part: &[u8]) -> bool {
        let mut named = false;
        let _ = each_line(part, |line| {
            if let Ok(mut record) = serde_json::from_slice::<Record>(line) {
                if self.first_words.is_none() { self.first_words = message(&record).filter(|said| said.speaker == Speaker::Person).map(|said| said.text); }
                if self.cwd.is_none() { self.cwd = record.cwd.take(); }
                match record.entrypoint.as_deref() {
                    Some("sdk-cli") => self.from_script = true,
                    Some(_) => self.from_window = true,
                    None => {}
                }
                named |= self.name(record);
            }
            true
        });
        named
    }

    /// Takes the name from a record and tells whether the person gave it.
    fn name(&mut self, record: Record) -> bool {
        match (&*record.kind, record.custom_title, record.ai_title) {
            ("custom-title", Some(name), _) => { self.named = Some(name); true }
            ("ai-title", _, Some(name)) => { self.guessed = Some(name); false }
            _ => false,
        }
    }

    /// Goes through a big part of a chat for its names only: they lie in short records of their own.
    fn find_names(&mut self, part: impl BufRead) -> io::Result<()> {
        each_line(part, |line| {
            if line.len() < EDGE as usize && line.windows(7).any(|piece| piece == b"-title\"") {
                if let Ok(record) = serde_json::from_slice(line) { self.name(record); }
            }
            true
        })
    }
}

fn first_words(file: &Path) -> Option<String> {
    let (mut words, mut read) = (None, 0);
    each_line(BufReader::new(File::open(file).ok()?), |line| {
        read += line.len();
        words = said(line).filter(|said| said.speaker == Speaker::Person).map(|said| said.text);
        words.is_none() && read < FIRST_WORDS_WITHIN
    }).ok()?;
    words
}

/// The file of the chat `id`. A chat may lie in the folders of two projects: the one written last counts.
pub fn file_of(home: &Path, id: &str) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    let files = folders(home).into_iter().map(|folder| folder.join(&name));
    files.filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file))).max().map(|(_, file)| file)
}

/// What was said in the chat, in the order of the file.
pub fn messages(file: &Path) -> io::Result<Vec<Message>> {
    let mut messages = Vec::new();
    each_line(BufReader::with_capacity(1 << 20, File::open(file)?), |line| {
        messages.extend(said(line));
        true
    })?;
    Ok(messages)
}

fn said(line: &[u8]) -> Option<Message> {
    message(&serde_json::from_slice(line).ok()?)
}

fn message(record: &Record) -> Option<Message> {
    // What helpers of Claude Code were told and answered is not this chat.
    if record.is_sidechain == Some(true) { return None; }
    match &*record.kind {
        "user" => {
            let content = serde_json::from_str::<Said>(record.message?.get()).ok()?.content;
            if let Some(said) = record.tool_use_result.and_then(outcome).or_else(|| refusal(content)) { return Some(said); }
            let texts = texts(content);
            if record.is_compact_summary == Some(true) { return written(Speaker::Summary, vec![retelling(&texts.join("\n\n")).to_owned()]); }
            if record.is_meta == Some(true) || !from_person(record.origin) { return None; }
            written(Speaker::Person, texts.iter().filter_map(|text| own_words(text)).collect())
        }
        "attachment" => {
            let queued: Attachment = serde_json::from_str(record.attachment?.get()).ok()?;
            if queued.kind != "queued_command" || queued.command_mode.as_deref() != Some("prompt") || !from_person(queued.origin) { return None; }
            written(Speaker::Person, texts(queued.prompt?).iter().filter_map(|text| own_words(text)).collect())
        }
        "assistant" => {
            let said: Said = serde_json::from_str(record.message?.get()).ok()?;
            // Claude Code itself wrote it: the limit is over, there is no login.
            if said.model.as_deref() == Some("<synthetic>") { return None; }
            written(Speaker::Program, texts(said.content))
        }
        _ => None,
    }
}

/// The texts of a message: it is one text or a list of blocks.
fn texts(content: &RawValue) -> Vec<String> {
    if let Ok(text) = serde_json::from_str::<String>(content.get()) { return vec![text]; }
    let blocks: Vec<&RawValue> = serde_json::from_str(content.get()).unwrap_or_default();
    let blocks = blocks.into_iter().filter_map(|block| serde_json::from_str::<Block>(block.get()).ok());
    blocks.filter(|block| block.kind == "text").filter_map(|block| block.text).collect()
}

/// A record without an author is of the time when Claude Code did not name one.
fn from_person(origin: Option<&RawValue>) -> bool {
    origin.is_none_or(|origin| serde_json::from_str::<Origin>(origin.get()).is_ok_and(|origin| origin.kind == "human"))
}

/// What the person wrote, without what the program put beside it. None: nothing of theirs is there.
fn own_words(text: &str) -> Option<String> {
    let text = without_blocks(text, &ADDED);
    let text = text.trim();
    if text.is_empty() || text.starts_with("[Request interrupted by user") { return None; }
    if !text.starts_with("<command-") { return Some(text.to_owned()); }
    let between = |tag: &str| text.split_once(&format!("<{tag}>")).and_then(|(_, rest)| rest.split_once(&format!("</{tag}>"))).map(|(inside, _)| inside.trim());
    let words = between("command-args").filter(|words| !words.is_empty())?;
    Some(format!("{} {words}", between("command-name").unwrap_or_default()).trim().to_owned())
}

/// What came of the questions or the plan that Claude Code showed to the person: it lies beside the text of the record.
fn outcome(result: &RawValue) -> Option<Message> {
    let result = result.get();
    if !result.starts_with('{') || !(result.contains("\"answers\"") || result.contains("\"plan\"")) { return None; }
    let result: Value = serde_json::from_str(result).ok()?;
    // Another Claude may approve a plan too.
    let by_person = result["isAgent"] == false && result["awaitingLeaderApproval"] != true;
    if let Some(plan) = result["plan"].as_str().filter(|plan| by_person && !plan.trim().is_empty()) {
        return written(Speaker::Program, vec![format!("Одобренный план:\n\n{plan}")]);
    }
    let questions: Vec<&str> = result["questions"].as_array()?.iter().filter_map(|asked| asked["question"].as_str()).collect();
    // One reply in own words to all of the questions.
    if let Some(reply) = question_and_answer(&questions.join("\n"), &[result["response"].as_str().unwrap_or_default()]) { return written(Speaker::Person, vec![reply]); }
    let answered = questions.into_iter().filter_map(|question| {
        let about = &result["annotations"][question];
        let answer = match &result["answers"][question] {
            // The person left the question, and the program put its own words there.
            _ if !about["unanswered"].is_null() => String::new(),
            Value::Array(several) => several.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            one => one.as_str().unwrap_or_default().to_owned(),
        };
        question_and_answer(question, &[&answer, about["notes"].as_str().unwrap_or_default()])
    });
    written(Speaker::Person, answered.collect())
}

/// What the person said when they did not let Claude Code do something.
fn refusal(content: &RawValue) -> Option<Message> {
    // Results of commands may hold megabytes: only one with these words is looked into.
    if !content.get().contains("the user said:") { return None; }
    let blocks: Value = serde_json::from_str(content.get()).ok()?;
    let words = blocks.as_array()?.iter().filter(|block| block["type"] == "tool_result" && block["is_error"] == true).find_map(|block| {
        let (_, words) = block["content"].as_str()?.strip_prefix("The user doesn't want to proceed with this tool use")?.split_once("the user said:")?;
        Some(words.trim()).filter(|words| !words.is_empty())
    })?;
    written(Speaker::Person, vec![format!("Действие программы отклонено: {words}")])
}

/// The retelling alone: the words around it are for the model of Claude Code.
fn retelling(text: &str) -> &str {
    let text = text.split_once("Summary:").map_or(text, |(_, summary)| summary);
    text.rsplit_once("If you need specific details from before compaction").map_or(text, |(summary, _)| summary).trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chats::{tests::{said, Folder}, Program, Speaker::{Person, Program as Agent, Summary}};
    use serde_json::{json, Value};

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    /// The records as Claude Code writes them: one on a line.
    fn lines(records: &[Value]) -> String { records.iter().map(|record| format!("{record}\n")).collect() }
    fn read(records: &[Value]) -> Vec<Message> {
        let folder = Folder::new();
        messages(&folder.write("chat.jsonl", lines(records))).unwrap()
    }
    fn person(content: impl Into<Value>) -> Value {
        json!({"parentUuid": null, "isSidechain": false, "type": "user", "message": {"role": "user", "content": content.into()}, "origin": {"kind": "human"}, "cwd": r"D:\projects\shop", "sessionId": ID})
    }
    fn agent(content: Value) -> Value {
        json!({"isSidechain": false, "message": {"model": "claude-test", "role": "assistant", "content": content}, "type": "assistant"})
    }
    fn with(mut record: Value, changes: Value) -> Value {
        for (key, value) in changes.as_object().unwrap() { record[key] = value.clone(); }
        record
    }

    #[test]
    fn reads_what_the_person_and_the_program_said() {
        assert_eq!(read(&[
            person("Почини оплату"),
            agent(json!([{"type": "thinking", "thinking": "подумаю"}, {"type": "text", "text": "Смотрю код."}])),
            agent(json!([{"type": "tool_use", "name": "Read", "input": {"file_path": "secret.rs"}}])),
            agent(json!([{"type": "text", "text": "Причина найдена."}, {"type": "text", "text": "Исправляю."}])),
            person(json!([{"type": "image", "source": {"data": "AAAA"}}, {"type": "text", "text": "Вот снимок"}, {"type": "text", "text": "и ещё слово"}])),
        ]), [
            said(Person, "Почини оплату"), said(Agent, "Смотрю код."), said(Agent, "Причина найдена.\n\nИсправляю."),
            said(Person, "Вот снимок\n\nи ещё слово"),
        ]);
    }

    #[test]
    fn a_message_sent_during_work_is_not_lost() {
        let queued = |attachment: Value| json!({"type": "attachment", "isSidechain": false, "attachment": attachment});
        assert_eq!(read(&[
            queued(json!({"type": "queued_command", "commandMode": "prompt", "origin": {"kind": "human"}, "prompt": "И возврат тоже"})),
            queued(json!({"type": "queued_command", "commandMode": "prompt", "prompt": [{"type": "text", "text": "Без пометки об авторе"}]})),
            queued(json!({"type": "queued_command", "commandMode": "prompt", "origin": {"kind": "peer"}, "prompt": "Письмо другой сессии"})),
            queued(json!({"type": "queued_command", "commandMode": "task-notification", "prompt": "Задача закончена"})),
            queued(json!({"type": "deferred_tools", "prompt": "Список"})),
        ]), [said(Person, "И возврат тоже"), said(Person, "Без пометки об авторе")]);
    }

    #[test]
    fn what_programs_add_is_left_out() {
        assert_eq!(read(&[
            with(person("Текст навыка"), json!({"isMeta": true})),
            with(person("Поручение помощнику"), json!({"isSidechain": true})),
            with(person("Помощник закончил"), json!({"origin": {"kind": "task-notification"}})),
            person(json!([{"type": "tool_result", "content": [{"type": "text", "text": "вывод команды"}]}])),
            with(agent(json!([{"type": "text", "text": "Лимит исчерпан"}])), json!({"message": {"model": "<synthetic>", "content": [{"type": "text", "text": "Лимит исчерпан"}]}})),
            with(agent(json!([{"type": "text", "text": "Ответ помощника"}])), json!({"isSidechain": true})),
            person("[Request interrupted by user]"),
            person("<local-command-stdout>вывод</local-command-stdout>"),
            person("<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args></command-args>"),
            person("<system-reminder>напоминание</system-reminder>"),
            person("<side-sessions-event>другая сессия закончила</side-sessions-event>"),
            person("<ci-monitor-event>проверка упала</ci-monitor-event>"),
            json!({"type": "system", "content": "Готово"}),
        ]), []);
    }

    #[test]
    fn the_words_beside_what_programs_add_stay() {
        assert_eq!(read(&[
            person("<system-reminder>напоминание</system-reminder>\nПоправь отчёт\n<system-reminder>ещё</system-reminder>"),
            person(json!([{"type": "text", "text": "<artifact-view-context>страница</artifact-view-context>"}, {"type": "text", "text": "Сделай шире"}])),
            person("<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>проверь оплату\nи возврат</command-args>"),
            person("<pasted_content id=\"7\">\nстрока журнала\n</pasted_content>\nчто это?"),
        ]), [
            said(Person, "Поправь отчёт"), said(Person, "Сделай шире"), said(Person, "/review проверь оплату\nи возврат"),
            said(Person, "<pasted_content id=\"7\">\nстрока журнала\n</pasted_content>\nчто это?"),
        ]);
    }

    #[test]
    fn answers_to_questions_are_kept() {
        let asked = |answers: Value| with(person(json!([{"type": "tool_result", "content": "User has answered"}])),
            json!({"toolUseResult": {"questions": [{"question": "Какой способ?", "options": []}, {"question": "Что проверить?", "options": []}, {"question": "Без ответа?"}], "answers": answers}}));
        assert_eq!(read(&[
            asked(json!({"Что проверить?": ["Оплату", "Возврат"], "Какой способ?": "Первый"})),
            asked(json!({})),
            with(person(json!([{"type": "tool_result", "content": "x"}])), json!({"toolUseResult": "Error: \"answers\" нет"})),
        ]), [said(Person, "Вопрос программы: Какой способ?\nОтвет: Первый\n\nВопрос программы: Что проверить?\nОтвет: Оплату, Возврат")]);
    }

    #[test]
    fn answers_in_own_words_are_kept() {
        let asked = |changes: Value| {
            let result = with(json!({"questions": [{"question": "Какой способ?"}, {"question": "Когда?"}], "answers": {"Какой способ?": "Первый", "Когда?": "Сегодня"}}), changes);
            with(person(json!([{"type": "tool_result", "content": "User has answered"}])), json!({"toolUseResult": result}))
        };
        assert_eq!(read(&[
            // One reply to all of the questions.
            asked(json!({"answers": {}, "response": "Сделай оба, начни сегодня"})),
            asked(json!({"annotations": {"Какой способ?": {"preview": "код", "notes": "только для карт"}}})),
            // Nobody chose these answers: the program put them there itself.
            asked(json!({"annotations": {"Какой способ?": {"unanswered": "skipped"}, "Когда?": {"unanswered": "dismissed", "notes": "решу потом"}}})),
        ]), [
            said(Person, "Вопрос программы: Какой способ?\nКогда?\nОтвет: Сделай оба, начни сегодня"),
            said(Person, "Вопрос программы: Какой способ?\nОтвет: Первый\nтолько для карт\n\nВопрос программы: Когда?\nОтвет: Сегодня"),
            said(Person, "Вопрос программы: Когда?\nОтвет: решу потом"),
        ]);
    }

    #[test]
    fn a_refusal_in_own_words_is_kept() {
        let refused = |said: &str, failed: bool| with(person(json!([{"type": "tool_result", "is_error": failed, "tool_use_id": "1", "content": format!("The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). {said}")}])),
            json!({"toolUseResult": "Error: The user doesn't want to proceed"}));
        assert_eq!(read(&[
            refused("To tell you how to proceed, the user said:\nсначала тесты,\nпотом код", true),
            refused("STOP what you are doing and wait for the user to tell you how to proceed.", true),
            refused("To tell you how to proceed, the user said:\nвывод команды", false),
            person(json!([{"type": "tool_result", "is_error": true, "content": "grep: the user said:\nвывод команды"}])),
        ]), [said(Person, "Действие программы отклонено: сначала тесты,\nпотом код")]);
    }

    #[test]
    fn an_approved_plan_is_kept() {
        let approved = |changes: Value| with(person(json!([{"type": "tool_result", "content": "User has approved your plan"}])), json!({"toolUseResult": with(json!({"plan": "# План\nСначала тесты", "isAgent": false, "filePath": "plan.md"}), changes)}));
        assert_eq!(read(&[
            person("Продумай оплату"), approved(json!({})),
            approved(json!({"plan": null})), approved(json!({"plan": " "})),
            // Another Claude approves these.
            approved(json!({"isAgent": true})), approved(json!({"awaitingLeaderApproval": true})),
            // And this is a result of another tool.
            approved(json!({"isAgent": null})),
        ]), [said(Person, "Продумай оплату"), said(Agent, "Одобренный план:\n\n# План\nСначала тесты")]);
    }

    #[test]
    fn a_summary_keeps_only_its_own_text() {
        let compact = |text: &str| with(person(text), json!({"isCompactSummary": true, "isVisibleInTranscriptOnly": true}));
        assert_eq!(read(&[
            person("Начало"),
            compact("This session is being continued from a previous conversation.\n\nSummary:\n1. Просьба: оплата\nSummary: слово внутри\n\nIf you need specific details from before compaction (like exact code), read the full transcript at: C:\\secret.jsonl\nContinue the conversation."),
            compact("Пересказ без пометок"),
        ]), [said(Person, "Начало"), said(Summary, "1. Просьба: оплата\nSummary: слово внутри"), said(Summary, "Пересказ без пометок")]);
    }

    #[test]
    fn an_unfinished_or_broken_line_is_skipped() {
        let folder = Folder::new();
        let mut bytes = lines(&[person("Первое")]).into_bytes();
        bytes.extend_from_slice(b"\n{\"type\":\"user\",\"message\":{\"content\":5}}\nnot json\n\xff\xfe\n");
        bytes.extend_from_slice(lines(&[agent(json!([{"type": "text", "text": "Второе"}]))]).as_bytes());
        bytes.extend_from_slice(&person("Пишется прямо сейчас").to_string().as_bytes()[..60]);
        assert_eq!(messages(&folder.write("chat.jsonl", bytes)).unwrap(), [said(Person, "Первое"), said(Agent, "Второе")]);
    }

    #[test]
    fn the_title_comes_from_the_last_name_given() {
        let folder = Folder::new();
        let title = |records: &[Value]| info(&folder.write(&format!("{ID}.jsonl"), lines(records))).map(|chat| chat.title);
        let named = |name: &str| json!({"type": "custom-title", "customTitle": name, "sessionId": ID});
        let guessed = json!({"type": "ai-title", "aiTitle": "Придумано программой", "sessionId": ID});
        let long = agent(json!([{"type": "text", "text": "строка ".repeat(40_000)}]));
        assert_eq!(title(&[named("Старое"), person("Почини"), long.clone(), named("Новое"), guessed.clone()]).as_deref(), Some("Новое"));
        assert_eq!(title(&[person("Почини"), long.clone(), guessed]).as_deref(), Some("Придумано программой"));
        assert_eq!(title(&[person("Почини\nоплату")]).as_deref(), Some("Почини оплату"));
        // The first words come after a big record, out of the beginning that is read for every chat.
        assert_eq!(title(&[long.clone(), person("Почини"), long]).as_deref(), Some("Почини"));
        // Nobody wrote a word there, whatever its name is.
        assert_eq!(title(&[named("Название"), with(person("Служебное"), json!({"isMeta": true}))]), None);
    }

    #[test]
    fn a_name_far_from_the_end_is_found() {
        let folder = Folder::new();
        let title = |records: &[Value]| info(&folder.write(&format!("{ID}.jsonl"), lines(records))).map(|chat| chat.title);
        let named = |name: &str| json!({"type": "custom-title", "customTitle": name, "sessionId": ID});
        let guessed = json!({"type": "ai-title", "aiTitle": "Придумано программой", "sessionId": ID});
        let long = agent(json!([{"type": "text", "text": "строка ".repeat(40_000)}]));
        assert_eq!(title(&[person("Почини"), long.clone(), named("Своё"), long.clone(), guessed.clone()]).as_deref(), Some("Своё"));
        // The one at the beginning was given before it.
        assert_eq!(title(&[named("Старое"), person("Почини"), long.clone(), named("Новое"), long.clone()]).as_deref(), Some("Новое"));
        // Without a name of the person the one of the program is found the same way.
        assert_eq!(title(&[person("Почини"), long.clone(), guessed, long.clone()]).as_deref(), Some("Придумано программой"));
        // They talked about names there. It is neither a name nor the first words.
        let about_names = with(person("Где искать custom-title"), json!({"customTitle": "Чужое"}));
        assert_eq!(title(&[long.clone(), person("Почини"), long.clone(), about_names, long]).as_deref(), Some("Почини"));
    }

    #[test]
    fn a_run_from_a_script_is_not_in_the_list() {
        let folder = Folder::new();
        let shown = |records: &[Value]| info(&folder.write(&format!("{ID}.jsonl"), lines(records))).is_some();
        let from = |start: &str, words: &str| with(person(words), json!({"entrypoint": start}));
        assert!(!shown(&[from("sdk-cli", "Напиши заметку о выпуске"), from("sdk-cli", "Ещё одну")]));
        // Someone went on with it by hand.
        assert!(shown(&[from("sdk-cli", "Напиши заметку о выпуске"), from("cli", "Короче")]));
        // Another window over Claude Code: a person may talk there.
        assert!(shown(&[from("sdk-ts", "Почини оплату")]));
        assert!(shown(&[from("claude-desktop", "Почини оплату")]));
    }

    #[test]
    fn a_chat_that_begins_with_a_big_picture_has_its_title() {
        let picture = json!([{"type": "image", "source": {"data": "A".repeat(FIRST_WORDS_WITHIN + 1)}}, {"type": "text", "text": "Что на снимке?"}]);
        let folder = Folder::new();
        assert_eq!(info(&folder.write(&format!("{ID}.jsonl"), lines(&[person(picture)]))).map(|chat| chat.title).as_deref(), Some("Что на снимке?"));
    }

    #[test]
    fn the_list_has_every_chat_with_its_project_and_time() {
        let folder = Folder::new();
        let first = folder.write(&format!("projects/D--projects-shop/{ID}.jsonl"), lines(&[person("Оплата")]));
        folder.write(&format!("projects/D--projects-shop/{ID}/subagents/agent-{OTHER}.jsonl"), lines(&[person("Помощник")]));
        folder.write("projects/D--projects-shop/notes.jsonl", lines(&[person("Не чат")]));
        folder.write(&format!("projects/-srv-site/{OTHER}.jsonl"), lines(&[with(person("Сайт"), json!({"cwd": "/srv/site"}))]));
        std::fs::File::options().write(true).open(&first).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)).unwrap();
        let mut chats = list(&folder.0);
        chats.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[0], ChatInfo { program: Program::ClaudeCode, id: ID.into(), title: "Оплата".into(), project: "shop".into(), updated_at: "2027-01-15T08:00:00Z".into() });
        assert_eq!((chats[1].id.as_str(), chats[1].project.as_str()), (OTHER, "site"));
        assert!(list(&folder.0.join("no-such-folder")).is_empty());
    }

    #[test]
    fn the_file_written_last_is_the_chat() {
        let folder = Folder::new();
        let old = folder.write(&format!("projects/a/{ID}.jsonl"), "");
        let new = folder.write(&format!("projects/b/{ID}.jsonl"), "");
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(file_of(&folder.0, ID), Some(new));
        assert_eq!(file_of(&folder.0, OTHER), None);
    }
}
