//! Chats of Codex: `rollout-<time>-<id>.jsonl` in `sessions/<year>/<month>/<day>` and `archived_sessions` of its folder.
//! Codex packs the old ones with zstd, and a chat may go on in a file of its own.

use super::{each_line, one_line, project_name, question_and_answer, time_label, valid_id, without_blocks, written, ChatInfo, Message, Program, Speaker};
use ruzstd::decoding::StreamingDecoder;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{borrow::Cow, collections::{HashMap, HashSet}, fs::{self, File}, io::{self, BufReader, Read}, path::{Path, PathBuf}};

/// How far from the beginning the first words of the person are looked for.
const FIRST_WORDS_WITHIN: usize = 8 * 1024 * 1024;
/// How many files are read at a time for the list.
const READERS: usize = 4;
/// The app of Codex puts the page open in its browser right before the words of the person.
const PAGE: &str = "in-app-browser-context";
/// What Codex itself writes as messages of the person: its notes, output of commands, a review. New files mark most of it, old ones nothing.
const BLOCKS: [&str; 14] = ["environment_context", "user_instructions", "agents-instructions", "turn_aborted", "heartbeat", "recommended_plugins", "user_shell_command",
    "user_action", "skill", "subagent_notification", "codex_internal_context", "goal_context", "hook_prompt", "agent_message_board_notification"];
/// Stands between the words of the person and what the app or an editor adds to them: names of files, open tabs, selected text.
const REQUEST: [&str; 2] = ["## My request:", "## My request for Codex:"];
const REPLY: (&str, &str) = ("<send_user_message_question_reply>", "</send_user_message_question_reply>");

/// A line of a chat. What may hold megabytes stays unread until it is needed.
#[derive(Deserialize)]
struct Record<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
}
/// The first line of every file.
#[derive(Deserialize)]
struct Meta {
    cwd: Option<String>,
    source: Option<Value>,
    thread_source: Option<Value>,
    history_base: Option<Value>,
}
impl Meta {
    /// Helpers name the chat they work for, and a run from a script has nobody to talk to.
    fn of_person(&self) -> bool {
        let helper = self.thread_source.as_ref().and_then(Value::as_str).is_some_and(|source| ["subagent", "guardian_review"].contains(&source));
        !helper && self.source.as_ref().is_none_or(|source| source.as_str().is_some_and(|source| source != "exec"))
    }
}
/// Where the chat begins: a file of another chat or an earlier one of this chat, read up to a place in its text. The name of the field is older than its meaning: it holds the number of the file.
#[derive(Deserialize)]
struct Base { thread_id: String, end_byte_offset: u64 }
#[derive(Deserialize)]
struct Item<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(rename = "internal_chat_message_metadata_passthrough", borrow)]
    about: Option<&'a RawValue>,
    #[serde(borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(borrow)]
    call_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    arguments: Option<&'a RawValue>,
    #[serde(borrow)]
    output: Option<&'a RawValue>,
}
/// Questions that wait for an answer, by the call that asked them.
type Asked = HashMap<String, Value>;
/// What each part of a message is, in the order of the parts.
#[derive(Deserialize)]
struct Kinds { content_item_kinds: Vec<Option<String>> }
#[derive(Deserialize)]
struct Part { text: Option<String> }
#[derive(Deserialize)]
struct Compacted { message: String }
#[derive(Deserialize)]
struct Reply { question: String, answer: String }
#[derive(Deserialize)]
struct Named { id: String, thread_name: String }

/// A file of a chat: `rollout-<time>-<id>.jsonl`, or `rollout-<time>-<id>_<number>.jsonl` where the chat went on in a new one.
/// The number of the first file is the id of the chat.
struct ChatFile { path: PathBuf, id: String, number: String, name: String, packed: bool }
impl ChatFile {
    fn of(path: PathBuf) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let (name, packed) = name.strip_suffix(".zst").map_or((name, false), |name| (name, true));
        let name = name.strip_suffix(".jsonl")?.to_owned();
        // The time takes 19 characters and a dash.
        let ids = name.strip_prefix("rollout-")?.get(20..)?;
        let (id, number) = ids.split_once('_').unwrap_or((ids, ids));
        if !valid_id(id) { return None; }
        let (id, number) = (id.to_owned(), number.to_owned());
        Some(Self { path, id, number, name, packed })
    }
    /// Names sort by time. While a file is being packed, the plain one is the whole one.
    fn age(&self) -> (&str, bool) { (&self.name, !self.packed) }
}

/// Every chat of a person: helpers and runs from scripts are left out.
pub fn list(home: &Path) -> Vec<ChatInfo> {
    let names = names(home);
    let mut files = files(home);
    files.sort_by(|a, b| b.age().cmp(&a.age()));
    let mut seen = HashSet::new();
    let newest: Vec<&ChatFile> = files.iter().filter(|file| seen.insert(file.id.as_str())).collect();
    // Unpacking takes time, and there are hundreds of files.
    std::thread::scope(|scope| {
        let parts: Vec<_> = newest.chunks(newest.len().div_ceil(READERS).max(1))
            .map(|part| scope.spawn(|| part.iter().filter_map(|file| described(&files, &names, file)).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
    })
}

fn files(home: &Path) -> Vec<ChatFile> {
    fn collect(folder: &Path, deeper: usize, found: &mut Vec<ChatFile>) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) { found.extend(ChatFile::of(entry.path())); }
            else if deeper > 0 { collect(&entry.path(), deeper - 1, found); }
        }
    }
    let mut found = Vec::new();
    // The year, the month and the day.
    collect(&home.join("sessions"), 3, &mut found);
    collect(&home.join("archived_sessions"), 0, &mut found);
    found
}

/// The names of the chats: the last one of each counts.
fn names(home: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    if let Ok(index) = File::open(home.join("session_index.jsonl")) {
        let _ = each_line(BufReader::new(index), |line| {
            if let Ok(Named { id, thread_name }) = serde_json::from_slice(line) { names.insert(id, thread_name); }
            true
        });
    }
    names
}

fn described(files: &[ChatFile], names: &HashMap<String, String>, file: &ChatFile) -> Option<ChatInfo> {
    let (meta, words) = head(&file.path, u64::MAX)?;
    if !meta.of_person() { return None; }
    let words = earlier(files, file, &meta).0.iter().rev().find_map(|(file, until)| head(file, *until)?.1).or(words)?;
    let title = names.get(&file.id).filter(|name| !name.trim().is_empty()).unwrap_or(&words);
    Some(ChatInfo { program: Program::Codex, id: file.id.clone(), title: one_line(title), project: project_name(&meta.cwd.unwrap_or_default()),
        updated_at: time_label(file.path.metadata().ok()?.modified().ok()?) })
}

/// What the first line of a file says, and the first words of the person up to the place `until`: nobody needs them in a chat of a helper.
fn head(file: &Path, until: u64) -> Option<(Meta, Option<String>)> {
    let (mut about, mut words, mut read) = (None, None, 0);
    each_line(BufReader::new(open(file).ok()?.take(until)), |line| {
        if about.is_none() {
            about = meta(line);
            return about.as_ref().is_some_and(Meta::of_person);
        }
        read += line.len();
        words = said(line, &mut Asked::new()).filter(|said| said.speaker == Speaker::Person).map(|said| said.text);
        words.is_none() && read < FIRST_WORDS_WITHIN
    }).ok()?;
    Some((about?, words))
}

fn meta(line: &[u8]) -> Option<Meta> {
    let record: Record = serde_json::from_slice(line).ok()?;
    if record.kind != "session_meta" { return None; }
    serde_json::from_str(record.payload?.get()).ok()
}

/// The text of a file, unpacked on the way.
fn open(file: &Path) -> io::Result<Box<dyn Read>> {
    let source = BufReader::with_capacity(1 << 18, File::open(file)?);
    if file.extension().is_none_or(|extension| extension != "zst") { return Ok(Box::new(source)); }
    Ok(Box::new(StreamingDecoder::new(source).map_err(io::Error::other)?))
}

/// The chat in `file` for the list. None: not a chat of a person.
pub fn info(home: &Path, file: &Path) -> Option<ChatInfo> {
    described(&files(home), &names(home), &ChatFile::of(file.to_path_buf())?)
}

/// The newest file of the chat `id`.
pub fn file_of(home: &Path, id: &str) -> Option<PathBuf> {
    files(home).into_iter().filter(|file| file.id == id).max_by(|a, b| a.age().cmp(&b.age())).map(|file| file.path)
}

/// What was said in the chat, in order, with the part that lies in its earlier files, and whether some of that part is lost.
pub fn messages(home: &Path, file: &Path) -> io::Result<(Vec<Message>, bool)> {
    let (newest, about) = part(file, u64::MAX)?;
    let went_on = ChatFile::of(file.to_path_buf()).zip(about.filter(|about| about.history_base.is_some()));
    let (earlier, mut lost) = went_on.map(|(file, about)| earlier(&files(home), &file, &about)).unwrap_or_default();
    let mut messages = Vec::new();
    for (file, until) in earlier.into_iter().rev() {
        // A lost beginning is no reason to lose the rest.
        match part(&file, until) { Ok((before, _)) => messages.extend(before), Err(_) => lost = true }
    }
    messages.extend(newest);
    Ok((messages, lost))
}

/// What was said in one file up to the place `until`, and what its first line says.
fn part(file: &Path, until: u64) -> io::Result<(Vec<Message>, Option<Meta>)> {
    let (mut messages, mut about, mut asked) = (Vec::new(), None, Asked::new());
    each_line(BufReader::with_capacity(1 << 20, open(file)?.take(until)), |line| {
        about.get_or_insert_with(|| meta(line));
        messages.extend(said(line, &mut asked));
        true
    })?;
    Ok((messages, about.flatten()))
}

/// The files from which a chat went on in `file`, the newest first, each with the place in its text up to which it counts.
/// And whether the way to the beginning is lost: some file is not there or cannot be read.
fn earlier(files: &[ChatFile], file: &ChatFile, about: &Meta) -> (Vec<(PathBuf, u64)>, bool) {
    let mut found = Vec::new();
    let Some(mut base) = about.history_base.clone() else { return (found, false) };
    // A chat that names itself does not go round in a circle.
    let mut seen = vec![file.number.as_str()];
    loop {
        let next = serde_json::from_value::<Base>(base).ok().and_then(|base| {
            let next = files.iter().filter(|other| other.number == base.thread_id && !seen.contains(&other.number.as_str())).max_by(|a, b| a.age().cmp(&b.age()))?;
            Some((next, base.end_byte_offset, head(&next.path, u64::MAX)?.0))
        });
        let Some((next, until, about)) = next else { return (found, true) };
        seen.push(&next.number);
        found.push((next.path.clone(), until));
        let Some(earlier) = about.history_base else { return (found, false) };
        base = earlier;
    }
}

fn said(line: &[u8], asked: &mut Asked) -> Option<Message> {
    let record: Record = serde_json::from_slice(line).ok()?;
    let payload = record.payload?.get();
    match &*record.kind {
        "response_item" => {
            let item: Item = serde_json::from_str(payload).ok()?;
            match &*item.kind {
                "message" => message(&item),
                "function_call" => called(&item, asked),
                "function_call_output" => answered(&item, asked),
                _ => None,
            }
        }
        // The retelling of a new Codex is encrypted, and its text is empty.
        "compacted" => written(Speaker::Summary, vec![serde_json::from_str::<Compacted>(payload).ok()?.message]),
        _ => None,
    }
}

fn message(item: &Item) -> Option<Message> {
    let parts: Vec<Part> = serde_json::from_str(item.content?.get()).ok()?;
    match item.role.as_deref()? {
        "user" => {
            let kinds = item.about.and_then(|about| serde_json::from_str::<Kinds>(about.get()).ok()).map(|kinds| kinds.content_item_kinds);
            let of_person = |index: usize| kinds.as_ref().is_none_or(|kinds| matches!(kinds.get(index), Some(Some(kind)) if ["user.text", "user.answered_question"].contains(&kind.as_str())));
            let words = parts.into_iter().enumerate().filter(|(index, _)| of_person(*index)).filter_map(|(_, part)| own_words(&part.text?));
            written(Speaker::Person, words.collect())
        }
        "assistant" => written(Speaker::Program, parts.into_iter().filter_map(|part| part.text).collect()),
        _ => None,
    }
}

/// What the program told or asked by a call.
fn called(item: &Item, asked: &mut Asked) -> Option<Message> {
    match item.name.as_deref()? {
        "send_message_to_user_async" => written(Speaker::Program, vec![unpacked(item.arguments?)?["message"].as_str()?.to_owned()]),
        // The program goes on without an answer, and the person may answer with a usual message.
        "request_user_input_async" => {
            let questions = unpacked(item.arguments?)?["questions"].as_array()?.iter().filter_map(|question| {
                let options = question["options"].as_array().into_iter().flatten().filter_map(Value::as_str);
                Some(options.fold(question["title"].as_str()?.to_owned(), |text, option| text + "\n- " + option))
            }).collect();
            written(Speaker::Program, questions)
        }
        // These questions go together with their answers.
        "request_user_input" => {
            asked.insert(item.call_id.as_deref()?.to_owned(), unpacked(item.arguments?)?);
            None
        }
        _ => None,
    }
}

/// What the person answered to the questions that waited.
fn answered(item: &Item, asked: &mut Asked) -> Option<Message> {
    let asked = asked.remove(item.call_id.as_deref()?)?;
    let answers = unpacked(item.output?)?;
    // A secret is not for another model.
    let answered = asked["questions"].as_array()?.iter().filter(|question| question["isSecret"] != true).filter_map(|question| {
        let said = answers["answers"][question["id"].as_str()?]["answers"].as_array()?.iter().filter_map(Value::as_str);
        question_and_answer(question["question"].as_str()?, &said.map(|said| said.strip_prefix("user_note: ").unwrap_or(said)).collect::<Vec<_>>())
    });
    written(Speaker::Person, answered.collect())
}

/// The arguments and the output of a call are texts with JSON inside.
fn unpacked(text: &RawValue) -> Option<Value> {
    serde_json::from_str(&serde_json::from_str::<String>(text.get()).ok()?).ok()
}

/// What the person wrote, without what the program put beside it. None: nothing of theirs is there.
fn own_words(text: &str) -> Option<String> {
    let text = without_blocks(text, &[PAGE]);
    let text = text.trim();
    // One tag and nothing else marks the place of a picture.
    let lone_tag = text.starts_with('<') && text.find('>') == Some(text.len() - 1);
    if text.is_empty() || lone_tag || of_program(text) { return None; }
    let text = request(text);
    // The person sent a file and not a word.
    if text.is_empty() { return Some("[Вложение без слов]".to_owned()); }
    let Some((reply, rest)) = text.strip_prefix(REPLY.0).and_then(|text| text.split_once(REPLY.1)) else { return Some(text.to_owned()) };
    let reply = match serde_json::from_str::<Vec<Reply>>(reply) {
        Ok(replies) => replies.iter().filter_map(|reply| question_and_answer(&reply.question, &[&reply.answer])).collect::<Vec<_>>().join("\n\n"),
        Err(_) => reply.trim().to_owned(),
    };
    Some(format!("{reply}\n\n{}", rest.trim()).trim().to_owned())
}

/// Whether the program wrote all of `text`, one block from the beginning to the end. In their own words a person may write the same tag.
fn of_program(text: &str) -> bool {
    let Some(inside) = text.strip_prefix('<') else { return text.starts_with("# AGENTS.md instructions") };
    let tag = inside.split(['>', ' ']).next().unwrap_or_default();
    (BLOCKS.contains(&tag) || tag.starts_with("external_")) && text.ends_with(&format!("</{tag}>"))
}

/// `text` without what the app or an editor put before the request.
fn request(text: &str) -> &str {
    if !text.starts_with('#') { return text; }
    // The last heading counts: the selected text may have the same one.
    let after = |heading: &str| text.rmatch_indices(heading).find(|(at, _)| *at == 0 || text[..*at].ends_with('\n')).map(|(at, _)| at + heading.len());
    REQUEST.iter().filter_map(|heading| after(heading)).max().map_or(text, |start| text[start..].trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chats::{tests::{said, Folder}, Program, Speaker::{Person, Program as Agent, Summary}};
    use ruzstd::encoding::{compress_to_vec, CompressionLevel};
    use serde_json::{json, Value};

    const ID: &str = "11111111-1111-7111-8111-111111111111";
    const OTHER: &str = "22222222-2222-7222-8222-222222222222";
    const PIECE: &str = "33333333-3333-7333-8333-333333333333";
    const LAST: &str = "44444444-4444-7444-8444-444444444444";

    fn lines(records: &[Value]) -> String { records.iter().map(|record| format!("{record}\n")).collect() }
    fn packed(text: &str) -> Vec<u8> { compress_to_vec(text.as_bytes(), CompressionLevel::Fastest) }
    fn meta(id: &str, changes: Value) -> Value {
        let mut payload = json!({"id": id, "cwd": r"D:\projects\shop", "source": "vscode", "thread_source": "user", "base_instructions": {"text": "Указания"}});
        for (key, value) in changes.as_object().unwrap() { payload[key] = value.clone(); }
        json!({"timestamp": "2026-10-14T13:55:46.000Z", "type": "session_meta", "payload": payload})
    }
    fn item(payload: Value) -> Value { json!({"timestamp": "2026-10-14T13:56:00.000Z", "type": "response_item", "payload": payload}) }
    /// Parts of one message of the person, each with its kind.
    fn person(parts: &[(&str, &str)]) -> Value {
        let content: Vec<Value> = parts.iter().map(|(_, text)| json!({"type": "input_text", "text": text})).collect();
        let kinds: Vec<&str> = parts.iter().map(|(kind, _)| *kind).collect();
        item(json!({"type": "message", "role": "user", "content": content, "internal_chat_message_metadata_passthrough": {"content_item_kinds": kinds}}))
    }
    /// A message of an old file: nothing says what its parts are.
    fn old(text: &str) -> Value { item(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]})) }
    fn agent(text: &str) -> Value { item(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}], "phase": "commentary"})) }
    fn read(records: &[Value]) -> Vec<Message> {
        let folder = Folder::new();
        let file = folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), lines(records));
        whole(&folder, &file)
    }
    /// What was said in a chat whose beginning is there.
    fn whole(folder: &Folder, file: &Path) -> Vec<Message> {
        let (messages, lost) = messages(&folder.0, file).unwrap();
        assert!(!lost);
        messages
    }

    #[test]
    fn reads_a_plain_and_a_packed_file_alike() {
        let folder = Folder::new();
        let mut records = vec![meta(ID, json!({})), person(&[("user.text", "Почини оплату")]), agent("Смотрю код.")];
        // Big enough for more than one block of the packed file.
        records.extend((0..40).map(|index| agent(&format!("{index} {}", "подробности ".repeat(1_000)))));
        records.push(agent("Готово."));
        let text = lines(&records);
        let plain = whole(&folder, &folder.write("plain/rollout.jsonl", &text));
        assert_eq!((plain.len(), &plain[0], &plain[42]), (43, &said(Person, "Почини оплату"), &said(Agent, "Готово.")));
        assert_eq!(whole(&folder, &folder.write("packed/rollout.jsonl.zst", packed(&text))), plain);
    }

    #[test]
    fn only_the_words_of_the_person_are_taken() {
        assert_eq!(read(&[
            meta(ID, json!({})),
            item(json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "Правила"}]})),
            person(&[("agents_md.instructions", "# AGENTS.md instructions for shop"), ("environments.environment_context", "<environment_context>папка</environment_context>")]),
            person(&[("user.text", "<image name=[Image #1]>"), ("user.image", ""), ("user.text", "</image>"), ("user.text", "Что на снимке?"), ("user.heartbeat", "Проверь ещё раз")]),
            person(&[("user.text", "<in-app-browser-context>страница</in-app-browser-context>\nПоправь кнопку")]),
            old("<environment_context>\n  <cwd>x</cwd>\n</environment_context>"), old("# AGENTS.md instructions for shop\n<INSTRUCTIONS>\nправила\n</INSTRUCTIONS>"),
            old("<agents-instructions>правила</agents-instructions>"), old("<turn_aborted>прервано</turn_aborted>"), old("Старый вопрос"),
            item(json!({"type": "function_call_output", "call_id": "1", "output": "вывод команды"})),
            item(json!({"type": "reasoning", "summary": [], "encrypted_content": "AAAA"})),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Повтор вопроса"}}),
            agent("Готово."),
        ]), [said(Person, "Что на снимке?"), said(Person, "Поправь кнопку"), said(Person, "Старый вопрос"), said(Agent, "Готово.")]);
    }

    #[test]
    fn what_stands_before_the_request_is_left_out() {
        assert_eq!(read(&[
            meta(ID, json!({})),
            person(&[("user.text", "# Files mentioned by the user:\n\n## plan.md: C:/Users/someone/plan.md\nThe file is a text.\n\n## My request:\nПрочитай план\n")]),
            // A file and not a word: what the program answered is about it.
            person(&[("user.text", "# Files pasted by the user:\n\n## note.txt: C:/Users/someone/note.txt\n\n## My request:\n")]),
            person(&[("user.text", "<in-app-browser-context source=\"tab\">\n# In app browser:\n- страница\n</in-app-browser-context>\n\n## My request:\nПоправь кнопку")]),
            // The selected text has the same heading.
            old("# Context from my IDE setup:\n\n## Active file: src/pay.rs\n\n## Active selection of the file:\nlet key = 1;\n## My request for Codex:\nчужое\n## Open tabs:\n- pay.rs: src/pay.rs\n\n## My request for Codex:\nПочини оплату"),
            // The person writes with headings too.
            person(&[("user.text", "# Задача\nсписок `## My request:` не трогай")]), person(&[("user.text", "Напиши так:\n## My request:\nтекст")]),
        ]), [
            said(Person, "Прочитай план"), said(Person, "[Вложение без слов]"), said(Person, "Поправь кнопку"), said(Person, "Почини оплату"),
            said(Person, "# Задача\nсписок `## My request:` не трогай"), said(Person, "Напиши так:\n## My request:\nтекст"),
        ]);
    }

    #[test]
    fn a_block_of_the_program_is_not_the_words_of_the_person() {
        let folder = Folder::new();
        let blocks = [
            "<user_shell_command>\n<command>\nenv\n</command>\n<result>\nвывод команды\n</result>\n</user_shell_command>",
            "<user_action>\n  <context>User initiated a review task.</context>\n  <results>\n  замечания модели\n  </results>\n  </user_action>\n",
            "<skill>\n<name>pay</name>\nтекст навыка\n</skill>", "<subagent_notification>\n{}\n</subagent_notification>",
            "<codex_internal_context source=\"goal\">\nпродолжай\n</codex_internal_context>", "<goal_context>\nпродолжай\n</goal_context>",
            "<hook_prompt hook_run_id=\"1\">проверь тесты</hook_prompt>", "<external_codex_apps_open_page>страница</external_codex_apps_open_page>",
            "<agent_message_board_notification>\nписьмо\n</agent_message_board_notification>",
        ];
        for block in blocks { assert_eq!(read(&[meta(ID, json!({})), old(block), agent("Ответ")]), [said(Agent, "Ответ")], "{block}"); }
        // Such a chat is named after the words of the person.
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), lines(&[meta(ID, json!({})), old(blocks[1]), old("Почини оплату")]));
        assert_eq!(list(&folder.0).iter().map(|chat| chat.title.as_str()).collect::<Vec<_>>(), ["Почини оплату"]);
        // In their own words a person may write the same tags.
        let own = ["Что делает <skill>pay</skill> в этом файле?", "<skill>a</skill> или <skill>b</skill>, что лучше?"];
        assert_eq!(read(&[meta(ID, json!({})), old(own[0]), old(own[1])]), own.map(|text| said(Person, text)));
    }

    #[test]
    fn a_reply_to_a_question_keeps_both() {
        let reply = json!([{"questionItemId": "[\"1\"]", "question": "Какой способ?", "answer": "Первый"}, {"question": "Когда?", "answer": "Сегодня"}]);
        assert_eq!(read(&[
            meta(ID, json!({})),
            person(&[("user.text", &format!("<send_user_message_question_reply>{reply}</send_user_message_question_reply>"))]),
            person(&[("user.answered_question", "<send_user_message_question_reply>просто слова</send_user_message_question_reply>")]),
        ]), [said(Person, "Вопрос программы: Какой способ?\nОтвет: Первый\n\nВопрос программы: Когда?\nОтвет: Сегодня"), said(Person, "просто слова")]);
    }

    fn call(name: &str, id: &str, arguments: Value) -> Value { item(json!({"type": "function_call", "name": name, "call_id": id, "arguments": arguments.to_string()})) }
    fn output(id: &str, output: &str) -> Value { item(json!({"type": "function_call_output", "call_id": id, "output": output})) }

    #[test]
    fn what_the_program_says_and_asks_by_calls_is_kept() {
        assert_eq!(read(&[
            meta(ID, json!({})),
            call("send_message_to_user_async", "1", json!({"message": "Начал проверку"})), output("1", "{\"accepted\":true}"),
            // The person may answer with a usual message, and it says nothing without the question.
            call("request_user_input_async", "2", json!({"questions": [{"title": "Какой способ?", "options": ["Первый", "Второй"]}, {"title": "Когда?"}]})), output("2", "{\"accepted\":true}"),
            person(&[("user.text", "Второй, завтра")]),
            call("shell", "3", json!({"message": "ls", "questions": [{"title": "Не вопрос"}]})), output("3", "вывод команды"),
            call("request_user_input_async", "4", json!({"question": "Записано по-другому"})),
        ]), [said(Agent, "Начал проверку"), said(Agent, "Какой способ?\n- Первый\n- Второй\n\nКогда?"), said(Person, "Второй, завтра")]);
    }

    #[test]
    fn answers_to_questions_of_a_plan_are_kept() {
        let question = |id: &str, question: &str| json!({"id": id, "header": "Выбор", "question": question, "options": [{"label": "Да", "description": "Так и сделать"}]});
        let mut secret = question("key", "Какой ключ?");
        secret["isSecret"] = json!(true);
        let asked = json!({"questions": [question("way", "Какой способ?"), question("day", "Когда?"), question("skip", "Без ответа?"), secret]});
        let answers = json!({"answers": {"way": {"answers": ["Первый", "user_note: только для карт"]}, "day": {"answers": ["user_note: завтра"]}, "skip": {"answers": []}, "key": {"answers": ["user_note: 12345"]}}});
        assert_eq!(read(&[
            meta(ID, json!({})),
            call("request_user_input", "1", asked.clone()), agent("Жду."), output("1", &answers.to_string()),
            // The person closed the question, and another call answers with the same words.
            call("request_user_input", "2", asked), output("2", "request_user_input was cancelled before receiving a response"), output("3", &answers.to_string()),
        ]), [said(Agent, "Жду."), said(Person, "Вопрос программы: Какой способ?\nОтвет: Первый\nтолько для карт\n\nВопрос программы: Когда?\nОтвет: завтра")]);
    }

    #[test]
    fn a_retelling_that_can_be_read_is_kept() {
        let compacted = |message: &str| json!({"type": "compacted", "payload": {"message": message, "replacement_history": []}});
        assert_eq!(read(&[meta(ID, json!({})), person(&[("user.text", "Начало")]), compacted(""), compacted("Сделали оплату")]), [said(Person, "Начало"), said(Summary, "Сделали оплату")]);
    }

    #[test]
    fn a_chat_continued_in_a_new_file_starts_in_the_old_one() {
        let folder = Folder::new();
        let kept = lines(&[meta(ID, json!({})), person(&[("user.text", "Первое")]), agent("Второе")]);
        let old = kept.clone() + &lines(&[agent("Отброшено")]);
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl.zst"), packed(&old));
        let base = json!({"history_base": {"thread_id": ID, "end_ordinal_exclusive": 3, "end_byte_offset": kept.len()}});
        let new = folder.write(&format!("sessions/2026/10/15/rollout-2026-10-15T09-00-00-{ID}_{PIECE}.jsonl"), lines(&[meta(ID, base.clone()), agent("Третье"), agent("Четвёртое"), agent("Пятое")]));
        assert_eq!(whole(&folder, &new), [said(Person, "Первое"), said(Agent, "Второе"), said(Agent, "Третье"), said(Agent, "Четвёртое"), said(Agent, "Пятое")]);
        assert_eq!(file_of(&folder.0, ID), Some(new));
        // A copy of the chat with an id of its own begins the same way, though the newer file is long enough too.
        let copy = folder.write(&format!("sessions/2026/10/16/rollout-2026-10-16T09-00-00-{OTHER}.jsonl"), lines(&[meta(OTHER, base), agent("Иначе")]));
        assert_eq!(whole(&folder, &copy), [said(Person, "Первое"), said(Agent, "Второе"), said(Agent, "Иначе")]);
    }

    /// The first file of a chat has the number of the chat, every later one a number of its own, and a chat goes on from a file.
    #[test]
    fn a_chat_edited_twice_and_a_copy_of_it_start_in_the_first_file() {
        let folder = Folder::new();
        let write = |day: u8, name: &str, text: String| folder.write(&format!("sessions/2026/10/{day}/rollout-2026-10-{day}T09-00-00-{name}.jsonl"), text);
        let from = |file: &str, kept: &str| json!({"history_base": {"thread_id": file, "end_ordinal_exclusive": 3, "end_byte_offset": kept.len()}});
        let first = lines(&[meta(ID, json!({})), person(&[("user.text", "Первое")]), agent("Второе")]);
        write(14, ID, first.clone() + &lines(&[agent("Отброшено")]));
        let second = lines(&[meta(ID, from(ID, &first)), person(&[("user.text", "Третье")])]);
        write(15, &format!("{ID}_{PIECE}"), second.clone() + &lines(&[agent("Отброшено тоже")]));
        let third = lines(&[meta(ID, from(PIECE, &second)), agent("Четвёртое")]);
        let newest = write(16, &format!("{ID}_{LAST}"), third.clone());
        let mut all = vec![said(Person, "Первое"), said(Agent, "Второе"), said(Person, "Третье"), said(Agent, "Четвёртое")];
        assert_eq!(whole(&folder, &newest), all);
        assert_eq!(info(&folder.0, &newest).unwrap().title, "Первое");
        let copy = write(17, OTHER, lines(&[meta(OTHER, from(LAST, &third)), agent("Иначе")]));
        all.push(said(Agent, "Иначе"));
        assert_eq!(whole(&folder, &copy), all);
    }

    #[test]
    fn a_chat_whose_first_words_were_edited_is_named_by_the_new_ones() {
        let folder = Folder::new();
        let kept = lines(&[meta(ID, json!({}))]);
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), kept.clone() + &lines(&[person(&[("user.text", "Старые слова")])]));
        let base = json!({"history_base": {"thread_id": ID, "end_ordinal_exclusive": 1, "end_byte_offset": kept.len()}});
        folder.write(&format!("sessions/2026/10/15/rollout-2026-10-15T09-00-00-{ID}_{PIECE}.jsonl"), lines(&[meta(ID, base), person(&[("user.text", "Новые слова")])]));
        assert_eq!(list(&folder.0).iter().map(|chat| chat.title.as_str()).collect::<Vec<_>>(), ["Новые слова"]);
    }

    #[test]
    fn a_lost_beginning_leaves_the_rest_and_is_told() {
        let folder = Folder::new();
        let base = |file: &str| json!({"history_base": {"thread_id": file, "end_ordinal_exclusive": 3, "end_byte_offset": 1_000_000}});
        let went_on = |base: Value| folder.write(&format!("sessions/2026/10/15/rollout-2026-10-15T09-00-00-{ID}_{PIECE}.jsonl"), lines(&[meta(ID, base), agent("Продолжение")]));
        let rest = (vec![said(Agent, "Продолжение")], true);
        // There is no such file; the chat names itself, and must not go round in a circle; Codex names the beginning in another way now.
        for base in [base(OTHER), base(PIECE), json!({"history_base": {"file": "new"}})] { assert_eq!(messages(&folder.0, &went_on(base)).unwrap(), rest); }
        // The file is there and cannot be read: from its first line, or from the middle.
        let text = lines(&[meta(OTHER, json!({})), person(&[("user.text", "Начало")]), agent(&"слово ".repeat(100_000))]);
        for length in [3, packed(&text).len() / 2] {
            folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{OTHER}.jsonl.zst"), &packed(&text)[..length]);
            assert_eq!(messages(&folder.0, &went_on(base(OTHER))).unwrap(), rest, "{length}");
        }
        // The beginning is there, and the beginning of the beginning is not.
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{OTHER}.jsonl.zst"), packed(&lines(&[meta(OTHER, base(LAST)), agent("Середина")])));
        assert_eq!(messages(&folder.0, &went_on(base(OTHER))).unwrap(), (vec![said(Agent, "Середина"), said(Agent, "Продолжение")], true));
    }

    #[test]
    fn the_list_shows_only_chats_of_the_person() {
        let folder = Folder::new();
        let mut number = 0;
        let mut chat = |changes: Value| {
            number += 1;
            let id = format!("{number:08}-0000-7000-8000-000000000000");
            folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-{number:02}-{id}.jsonl"), lines(&[meta(&id, changes), person(&[("user.text", "Первые слова\nчата")])]));
            id
        };
        let (named, unnamed) = (chat(json!({})), chat(json!({"source": "cli", "thread_source": null})));
        chat(json!({"thread_source": "subagent", "source": {"subagent": {"thread_spawn": {}}}}));
        chat(json!({"thread_source": "guardian_review"}));
        chat(json!({"source": "exec"}));
        // Someone turned the voice on and off without a word.
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T14-00-00-{OTHER}.jsonl"), lines(&[meta(OTHER, json!({})), json!({"type": "realtime_item", "payload": {"type": "realtime_session_started"}})]));
        folder.write("session_index.jsonl", [(&named[..], "Старое имя"), (&named[..], "Оплата картой"), (OTHER, "Голос")].map(|(id, name)| format!("{}\n", json!({"id": id, "thread_name": name}))).concat());
        folder.write(&format!("archived_sessions/rollout-2026-09-01T10-00-00-{ID}.jsonl.zst"), packed(&lines(&[meta(ID, json!({"cwd": "/srv/site"})), person(&[("user.text", "Сайт")])])));
        let mut chats = list(&folder.0);
        chats.sort_by(|a, b| a.id.cmp(&b.id));
        let rows: Vec<_> = chats.iter().map(|chat| (chat.program, chat.id.as_str(), chat.title.as_str(), chat.project.as_str())).collect();
        assert_eq!(rows, [
            (Program::Codex, named.as_str(), "Оплата картой", "shop"), (Program::Codex, unnamed.as_str(), "Первые слова чата", "shop"), (Program::Codex, ID, "Сайт", "site"),
        ]);
        assert!(list(&folder.0.join("no-such-folder")).is_empty());
    }

    #[test]
    fn a_chat_of_two_files_is_one_row_with_the_time_of_the_new_one() {
        let folder = Folder::new();
        let old = folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), lines(&[meta(ID, json!({})), person(&[("user.text", "Первое")])]));
        let new = folder.write(&format!("sessions/2026/10/15/rollout-2026-10-15T09-00-00-{ID}_{PIECE}.jsonl"), lines(&[meta(ID, json!({})), person(&[("user.text", "Второе")])]));
        for (file, seconds) in [(&old, 0), (&new, 1_800_000_000)] {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
        }
        let chats = list(&folder.0);
        assert_eq!(chats.iter().map(|chat| (chat.id.as_str(), chat.updated_at.as_str())).collect::<Vec<_>>(), [(ID, "2027-01-15T08:00:00Z")]);
        assert_eq!(info(&folder.0, &new).as_ref(), chats.first());
    }

    #[test]
    fn a_chat_that_begins_with_a_big_picture_has_its_title() {
        let folder = Folder::new();
        let content = json!([{"type": "input_image", "image_url": "A".repeat(FIRST_WORDS_WITHIN + 1)}, {"type": "input_text", "text": "Что на снимке?"}]);
        let kinds = json!({"content_item_kinds": ["user.image", "user.text"]});
        let first = item(json!({"type": "message", "role": "user", "content": content, "internal_chat_message_metadata_passthrough": kinds}));
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), lines(&[meta(ID, json!({})), first]));
        assert_eq!(list(&folder.0).iter().map(|chat| chat.title.as_str()).collect::<Vec<_>>(), ["Что на снимке?"]);
    }

    #[test]
    fn a_continued_chat_is_named_by_its_first_words() {
        let folder = Folder::new();
        let kept = lines(&[meta(ID, json!({})), person(&[("user.text", "Первые слова")])]);
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), &kept);
        let base = json!({"history_base": {"thread_id": ID, "end_ordinal_exclusive": 2, "end_byte_offset": kept.len()}});
        // Nobody has written a word in the new file yet.
        folder.write(&format!("sessions/2026/10/15/rollout-2026-10-15T09-00-00-{ID}_{PIECE}.jsonl"), lines(&[meta(ID, base), agent("Продолжаю")]));
        assert_eq!(list(&folder.0).iter().map(|chat| chat.title.as_str()).collect::<Vec<_>>(), ["Первые слова"]);
    }

    #[test]
    fn a_file_being_packed_is_read_as_it_was() {
        let folder = Folder::new();
        let plain = folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl"), lines(&[meta(ID, json!({})), person(&[("user.text", "Целый")])]));
        folder.write(&format!("sessions/2026/10/14/rollout-2026-10-14T13-55-46-{ID}.jsonl.zst"), [0x28, 0xb5, 0x2f]);
        assert_eq!(file_of(&folder.0, ID), Some(plain));
        assert_eq!(list(&folder.0).len(), 1);
    }
}
