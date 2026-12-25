//! Chats of Claude Code and Codex on this computer that a room can be linked to: the list to choose from and what was
//! said in each. Their files are only read. Nothing here knows about rooms and services.

mod claude_code;
mod codex;
pub mod section;

use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, ffi::OsString, io::{self, BufRead}, path::PathBuf, sync::{Arc, Mutex}, time::SystemTime};

/// A title in the list and in a request is cut to this many characters.
const MAX_TITLE_CHARS: usize = 120;

/// A program that keeps its chats on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Program { ClaudeCode, Codex }
impl Program {
    pub fn title(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

/// A chat to choose from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo { pub program: Program, pub id: String, pub title: String, pub project: String, pub updated_at: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    Person,
    Program,
    /// The program retold everything before this place when the chat grew too long for its model.
    Summary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message { pub speaker: Speaker, pub text: String }

/// A chat linked to a room, with its name of that day. What was said stays in the file of its program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedChat { pub program: Program, pub id: String, pub title: String, pub project: String }

/// A line of the room about a linked chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRow {
    #[serde(flatten)]
    pub chat: LinkedChat,
    pub state: ChatState,
    /// How much the whole chat takes in a request.
    pub bytes: usize,
    pub beginning_lost: bool,
    /// How much of it goes with the next answer. None: nobody answers, or the window of the model is not known yet.
    pub room: Option<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatState { Reading, Ready, Missing }

/// What was said in a chat, and when its file was last written.
#[derive(Debug, PartialEq, Eq)]
pub struct ChatText {
    pub messages: Vec<Message>,
    pub updated_at: String,
    /// The chat began in another file, and that file is not there or cannot be read.
    pub beginning_lost: bool,
}

/// What the app knows about a linked chat without looking at the disk.
#[derive(Clone, Debug)]
pub enum Known {
    /// Nobody has read it yet.
    Unread,
    /// There is no such chat on this computer, or it cannot be read.
    Missing,
    Read(Arc<ChatText>),
}

/// The folders where both programs keep their chats. None: this computer has no folder of the user.
pub struct Homes { pub claude_code: Option<PathBuf>, pub codex: Option<PathBuf> }
impl Homes {
    /// Where the programs themselves look: a folder from their own variables, otherwise the usual one.
    pub fn of_user() -> Self { Self::of(|name| std::env::var_os(name)) }
    fn of(variable: impl Fn(&str) -> Option<OsString>) -> Self {
        let named = |name: &str| variable(name).filter(|path| !path.is_empty()).map(PathBuf::from);
        let user = named(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let usual = |folder: &str| user.as_ref().map(|user| user.join(folder));
        Self { claude_code: named("CLAUDE_CONFIG_DIR").or_else(|| usual(".claude")), codex: named("CODEX_HOME").or_else(|| usual(".codex")) }
    }
}

/// Reads the chats of both programs and remembers what it has read.
pub struct Chats {
    homes: Homes,
    /// The lock is held only to look at the map: reading a long chat must not hold up the window.
    read: Mutex<HashMap<(Program, String), Reading>>,
}
/// A chat as it was in the file of this stamp.
struct Reading { file: Option<Stamp>, chat: Known }
/// The place, the size and the time of a file: while they are the same, so is what was said in it.
#[derive(Clone, PartialEq)]
struct Stamp { path: PathBuf, size: u64, written: SystemTime }

impl Chats {
    pub fn new(homes: Homes) -> Self { Self { homes, read: Mutex::default() } }

    /// Every chat a person had with both programs, the newest first.
    pub fn list(&self) -> Vec<ChatInfo> {
        // The files of the two programs do not wait for each other.
        let mut chats = std::thread::scope(|scope| {
            let codex = scope.spawn(|| self.homes.codex.as_deref().map(codex::list).unwrap_or_default());
            let mut chats = self.homes.claude_code.as_deref().map(claude_code::list).unwrap_or_default();
            chats.extend(codex.join().unwrap_or_default());
            chats
        });
        chats.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        // A chat may lie in the folders of two projects: `file_of` takes the one written last too.
        let mut listed = HashSet::new();
        chats.retain(|chat| listed.insert((chat.program, chat.id.clone())));
        chats
    }

    /// The chat to link, with its name of now.
    pub fn find(&self, program: Program, id: &str) -> Option<LinkedChat> {
        let file = self.file_of(program, id)?;
        let ChatInfo { program, id, title, project, .. } = match program {
            Program::ClaudeCode => claude_code::info(&file)?,
            Program::Codex => codex::info(self.homes.codex.as_deref()?, &file)?,
        };
        Some(LinkedChat { program, id, title, project })
    }

    /// Reads the chats whose files have changed since the last time. A long chat takes a while: never in the thread of the window.
    pub fn refresh(&self, links: &[LinkedChat]) {
        for link in links {
            // The stamp goes first: what is written during the reading makes the next one read again.
            let file = self.file_of(link.program, &link.id).and_then(stamp);
            let key = (link.program, link.id.clone());
            if file.is_some() && self.read.lock().unwrap().get(&key).is_some_and(|reading| reading.file == file) { continue; }
            let chat = file.as_ref().and_then(|file| {
                let (messages, beginning_lost) = self.messages(link.program, &file.path)?;
                // Nothing to understand in the file: the program may write it in another way now.
                (!messages.is_empty()).then(|| Known::Read(Arc::new(ChatText { messages, updated_at: time_label(file.written), beginning_lost })))
            });
            self.read.lock().unwrap().insert(key, Reading { file, chat: chat.unwrap_or(Known::Missing) });
        }
    }

    pub fn known(&self, link: &LinkedChat) -> Known {
        self.read.lock().unwrap().get(&(link.program, link.id.clone())).map_or(Known::Unread, |reading| reading.chat.clone())
    }

    /// The line of the room about a linked chat. How much of it goes is not known here.
    pub fn row(&self, link: &LinkedChat) -> ChatRow {
        let (state, bytes, beginning_lost) = match self.known(link) {
            Known::Unread => (ChatState::Reading, 0, false),
            Known::Missing => (ChatState::Missing, 0, false),
            Known::Read(chat) => (ChatState::Ready, section::size(link, &chat), chat.beginning_lost),
        };
        ChatRow { chat: link.clone(), state, bytes, beginning_lost, room: None }
    }

    /// What the chats that have been read add to a request, no longer than `share`.
    pub fn section(&self, links: &[LinkedChat], share: usize) -> String {
        let read: Vec<(&LinkedChat, Arc<ChatText>)> = links.iter()
            .filter_map(|link| if let Known::Read(chat) = self.known(link) { Some((link, chat)) } else { None }).collect();
        section::render(&read.iter().map(|(link, chat)| (*link, &**chat)).collect::<Vec<_>>(), share)
    }

    fn file_of(&self, program: Program, id: &str) -> Option<PathBuf> {
        if !valid_id(id) { return None; }
        match program {
            Program::ClaudeCode => claude_code::file_of(self.homes.claude_code.as_deref()?, id),
            Program::Codex => codex::file_of(self.homes.codex.as_deref()?, id),
        }
    }

    /// What was said in the chat, and whether its beginning is lost: a chat of Claude Code always lies in one file.
    fn messages(&self, program: Program, file: &std::path::Path) -> Option<(Vec<Message>, bool)> {
        match program {
            Program::ClaudeCode => claude_code::messages(file).ok().map(|messages| (messages, false)),
            Program::Codex => codex::messages(self.homes.codex.as_deref()?, file).ok(),
        }
    }
}

fn stamp(path: PathBuf) -> Option<Stamp> {
    let about = path.metadata().ok()?;
    Some(Stamp { size: about.len(), written: about.modified().ok()?, path })
}

/// A message of these parts. None: nothing is left of them.
fn written(speaker: Speaker, texts: Vec<String>) -> Option<Message> {
    let texts: Vec<&str> = texts.iter().map(|text| text.trim()).filter(|text| !text.is_empty()).collect();
    (!texts.is_empty()).then(|| Message { speaker, text: texts.join("\n\n") })
}

/// The id of a chat as both programs write it. Only such an id is looked for on the disk.
fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(at, byte)| match at {
        8 | 13 | 18 | 23 => byte == b'-',
        _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
    })
}

/// The folder a chat works in, by its last name. A working copy that Claude Code made is named after its project.
fn project_name(cwd: &str) -> String {
    let parts: Vec<&str> = cwd.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let end = parts.windows(2).position(|pair| pair == [".claude", "worktrees"]).unwrap_or(parts.len());
    parts[..end].last().copied().unwrap_or_default().to_owned()
}

/// `text` in one line without control characters, no longer than a title.
fn one_line(text: &str) -> String {
    let mut line = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()) {
        if !line.is_empty() { line.push(' '); }
        line.push_str(word);
        // The rest of a long message would be cut anyway: a character takes no more than four bytes.
        if line.len() > MAX_TITLE_CHARS * 4 { break; }
    }
    if line.chars().count() <= MAX_TITLE_CHARS { return line; }
    let beginning: String = line.chars().take(MAX_TITLE_CHARS - 3).collect();
    format!("{}...", beginning.trim_end())
}

/// `text` without the blocks a program added to the words of the person: `<tag ...>...</tag>` for each of `tags`.
fn without_blocks(text: &str, tags: &[&str]) -> String {
    let mut left = text.to_owned();
    for tag in tags {
        let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
        let mut from = 0;
        while let Some(start) = left[from..].find(&open).map(|at| from + at) {
            let after = start + open.len();
            if !left[after..].starts_with(['>', ' ']) {
                from = after;
                continue;
            }
            let Some(end) = left[after..].find(&close).map(|at| after + at + close.len()) else { break };
            left.replace_range(start..end, "");
            from = start;
        }
    }
    left
}

/// A question of the program with what the person said to it. None: they said nothing.
fn question_and_answer(question: &str, said: &[&str]) -> Option<String> {
    let said: Vec<&str> = said.iter().map(|text| text.trim()).filter(|text| !text.is_empty()).collect();
    (!said.is_empty()).then(|| format!("Вопрос программы: {question}\nОтвет: {}", said.join("\n")))
}

/// When a file was last written, as the window reads it.
fn time_label(time: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Shows `see` every line of a chat until it returns false. A half written last line is a line too: it does not parse.
fn each_line(mut reader: impl BufRead, mut see: impl FnMut(&[u8]) -> bool) -> io::Result<()> {
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        if !see(&line) { break; }
        line.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for a test, removed after it.
    pub struct Folder(pub std::path::PathBuf);
    impl Folder {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!("while-we-talk-chats-{:032x}", rand::random::<u128>()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        /// Writes a file with its folders and gives its path.
        pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    pub fn said(speaker: Speaker, text: &str) -> Message { Message { speaker, text: text.into() } }

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const CODEX: &str = "22222222-2222-7222-8222-222222222222";
    fn claude_line(text: &str) -> String { format!("{}\n", serde_json::json!({"type": "user", "cwd": "/srv/shop", "message": {"content": text}})) }
    fn codex_lines(text: &str) -> String {
        format!("{}\n{}\n", serde_json::json!({"type": "session_meta", "payload": {"id": CODEX, "cwd": "/srv/site", "source": "cli"}}),
            serde_json::json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}}))
    }
    fn chats(folder: &Folder) -> Chats { Chats::new(Homes { claude_code: Some(folder.0.join("claude")), codex: Some(folder.0.join("codex")) }) }
    fn link(program: Program, id: &str) -> LinkedChat { LinkedChat { program, id: id.into(), title: "Чат".into(), project: "shop".into() } }
    fn written_at(file: &std::path::Path, seconds: u64) {
        std::fs::File::options().write(true).open(file).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
    }
    fn text(chats: &Chats, link: &LinkedChat) -> Arc<ChatText> {
        match chats.known(link) { Known::Read(text) => text, other => panic!("чат не прочитан: {other:?}") }
    }

    #[test]
    fn the_folders_are_those_the_programs_use() {
        let homes = |variables: &[(&str, &str)]| {
            let homes = Homes::of(|name| variables.iter().find(|(known, _)| *known == name).map(|(_, value)| value.into()));
            [homes.claude_code, homes.codex].map(|home| home.map(|path| path.to_str().unwrap().replace('\\', "/")))
        };
        let user = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        assert_eq!(homes(&[(user, "/home/user")]), [Some("/home/user/.claude".into()), Some("/home/user/.codex".into())]);
        assert_eq!(homes(&[(user, "/home/user"), ("CLAUDE_CONFIG_DIR", "/data/claude"), ("CODEX_HOME", "")]), [Some("/data/claude".into()), Some("/home/user/.codex".into())]);
        assert_eq!(homes(&[]), [None, None]);
    }

    #[test]
    fn the_newest_chat_comes_first_whoever_wrote_it() {
        let folder = Folder::new();
        written_at(&folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Старый")), 1_800_000_000);
        written_at(&folder.write(&format!("codex/sessions/2026/10/14/rollout-2026-10-14T13-55-46-{CODEX}.jsonl"), codex_lines("Новый")), 1_800_000_060);
        assert_eq!(chats(&folder).list().iter().map(|chat| (chat.program, chat.title.as_str())).collect::<Vec<_>>(), [(Program::Codex, "Новый"), (Program::ClaudeCode, "Старый")]);
        assert!(Chats::new(Homes { claude_code: None, codex: None }).list().is_empty());
    }

    #[test]
    fn a_chat_that_lies_in_two_folders_is_listed_once() {
        let folder = Folder::new();
        written_at(&folder.write(&format!("claude/projects/new/{ID}.jsonl"), claude_line("Новая копия")), 200);
        written_at(&folder.write(&format!("claude/projects/old/{ID}.jsonl"), claude_line("Старая копия")), 100);
        let titles: Vec<String> = chats(&folder).list().into_iter().map(|chat| chat.title).collect();
        assert_eq!(titles, ["Новая копия"]);
    }

    #[test]
    fn a_chat_to_link_is_found_by_its_id_alone() {
        let folder = Folder::new();
        folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Оплата"));
        folder.write(&format!("codex/sessions/2026/10/14/rollout-2026-10-14T13-55-46-{CODEX}.jsonl"), codex_lines("Сайт"));
        folder.write("claude/secret.jsonl", claude_line("Не чат"));
        let chats = chats(&folder);
        assert_eq!(chats.find(Program::ClaudeCode, ID), Some(LinkedChat { program: Program::ClaudeCode, id: ID.into(), title: "Оплата".into(), project: "shop".into() }));
        assert_eq!(chats.find(Program::Codex, CODEX), Some(LinkedChat { program: Program::Codex, id: CODEX.into(), title: "Сайт".into(), project: "site".into() }));
        for made_up in ["", "../../secret", CODEX] { assert_eq!(chats.find(Program::ClaudeCode, made_up), None, "{made_up}"); }
    }

    #[test]
    fn a_chat_is_read_again_only_after_it_changed() {
        let folder = Folder::new();
        let file = folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Первое"));
        written_at(&file, 1_800_000_000);
        let (chats, link) = (chats(&folder), link(Program::ClaudeCode, ID));
        assert!(matches!(chats.known(&link), Known::Unread));
        chats.refresh(std::slice::from_ref(&link));
        let first = text(&chats, &link);
        assert_eq!((first.messages.as_slice(), first.updated_at.as_str()), ([said(Speaker::Person, "Первое")].as_slice(), "2027-01-15T08:00:00Z"));
        chats.refresh(std::slice::from_ref(&link));
        assert!(Arc::ptr_eq(&first, &text(&chats, &link)));
        folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Первое") + &claude_line("Второе"));
        chats.refresh(std::slice::from_ref(&link));
        assert_eq!(text(&chats, &link).messages, [said(Speaker::Person, "Первое"), said(Speaker::Person, "Второе")]);
    }

    #[test]
    fn a_row_says_what_is_known_about_its_chat() {
        let folder = Folder::new();
        folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Почини оплату"));
        let (chats, here, gone) = (chats(&folder), link(Program::ClaudeCode, ID), link(Program::Codex, CODEX));
        assert_eq!(chats.row(&here), ChatRow { chat: here.clone(), state: ChatState::Reading, bytes: 0, beginning_lost: false, room: None });
        assert_eq!(chats.section(&[here.clone()], 100_000), "");
        chats.refresh(&[here.clone(), gone.clone()]);
        let row = chats.row(&here);
        // The name of the chat takes a line, and the message another one.
        assert_eq!((row.state, (100..400).contains(&row.bytes)), (ChatState::Ready, true), "{}", row.bytes);
        assert_eq!(chats.row(&gone), ChatRow { chat: gone.clone(), state: ChatState::Missing, bytes: 0, beginning_lost: false, room: None });
        // The window reads these names.
        assert_eq!(serde_json::to_value(chats.row(&gone)).unwrap(),
            serde_json::json!({"program": "codex", "id": CODEX, "title": "Чат", "project": "shop", "state": "missing", "bytes": 0, "beginningLost": false, "room": null}));
        let section = chats.section(&[gone, here], 100_000);
        assert!(section.contains("--- ЧАТ 1: Claude Code, \"Чат\"") && section.contains("Пользователь: Почини оплату") && !section.contains("ЧАТ 2"), "{section}");
    }

    #[test]
    fn a_row_tells_that_the_beginning_of_the_chat_is_lost() {
        let folder = Folder::new();
        let meta = |base: serde_json::Value| serde_json::json!({"type": "session_meta", "payload": {"id": CODEX, "cwd": "/srv/shop", "source": "vscode", "history_base": base}});
        let words = serde_json::json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Дальше"}]}});
        let (chats, link) = (chats(&folder), link(Program::Codex, CODEX));
        for (day, base, lost) in [(14, serde_json::Value::Null, false), (15, serde_json::json!({"thread_id": ID, "end_byte_offset": 9}), true)] {
            folder.write(&format!("codex/sessions/2026/10/{day}/rollout-2026-10-{day}T13-55-46-{CODEX}.jsonl"), format!("{}\n{words}\n", meta(base)));
            chats.refresh(std::slice::from_ref(&link));
            let row = chats.row(&link);
            assert_eq!((row.state, row.beginning_lost), (ChatState::Ready, lost), "{day}");
        }
    }

    #[test]
    fn a_chat_that_is_gone_is_missing_until_it_comes_back() {
        let folder = Folder::new();
        let (chats, link) = (chats(&folder), link(Program::ClaudeCode, ID));
        let name = format!("claude/projects/a/{ID}.jsonl");
        chats.refresh(std::slice::from_ref(&link));
        assert!(matches!(chats.known(&link), Known::Missing));
        let file = folder.write(&name, claude_line("Здесь"));
        chats.refresh(std::slice::from_ref(&link));
        assert_eq!(text(&chats, &link).messages.len(), 1);
        std::fs::remove_file(file).unwrap();
        chats.refresh(std::slice::from_ref(&link));
        assert!(matches!(chats.known(&link), Known::Missing));
        // A file where nothing can be understood is not a chat either: the program may write it in another way now.
        folder.write(&name, "{\"kind\":\"other\"}\n");
        chats.refresh(std::slice::from_ref(&link));
        assert!(matches!(chats.known(&link), Known::Missing));
    }

    #[test]
    fn a_link_written_by_hand_opens_no_other_file() {
        let folder = Folder::new();
        folder.write(&format!("claude/projects/a/{ID}.jsonl"), claude_line("Чат"));
        folder.write("claude/secret.jsonl", claude_line("Не чат"));
        let (chats, link) = (chats(&folder), link(Program::ClaudeCode, "../../secret"));
        chats.refresh(std::slice::from_ref(&link));
        assert!(matches!(chats.known(&link), Known::Missing));
    }

    #[test]
    fn only_an_id_of_a_chat_is_looked_for() {
        assert!(valid_id("01234567-89ab-4cde-8f01-23456789abcd"));
        for made_up in ["", "..", "../../../secret", "01234567-89ab-4cde-8f01-23456789abc", "01234567-89ab-4cde-8f01-23456789abcg", "0123456789ab-4cde-8f01-23456789abcd-", "01234567-89AB-4CDE-8F01-23456789ABCD"] {
            assert!(!valid_id(made_up), "{made_up}");
        }
    }

    #[test]
    fn the_project_is_the_folder_of_the_work() {
        for (cwd, name) in [
            (r"D:\projects\shop", "shop"), ("/home/user/projects/shop/", "shop"),
            (r"D:\projects\shop\.claude\worktrees\busy-hopper-1a2b", "shop"), ("/srv/shop/.claude/worktrees/busy/src", "shop"),
            ("", ""), ("/", ""),
        ] { assert_eq!(project_name(cwd), name, "{cwd}"); }
    }

    #[test]
    fn a_title_is_one_line_of_a_readable_length() {
        assert_eq!(one_line("  Оплата\n\nкартой\t \u{7}сегодня "), "Оплата картой сегодня");
        let long = one_line(&"слово ".repeat(200));
        assert_eq!((long.chars().count(), long.ends_with("...")), (MAX_TITLE_CHARS, true));
        assert_eq!(one_line(&"ы".repeat(MAX_TITLE_CHARS)).chars().count(), MAX_TITLE_CHARS);
        assert!(!one_line(&"ы".repeat(MAX_TITLE_CHARS)).ends_with('.'));
    }

    #[test]
    fn blocks_of_the_program_leave_the_words_of_the_person() {
        let tags = ["note", "page-context"];
        assert_eq!(without_blocks("до <note>служебное</note>после<page-context id=\"1\">ещё</page-context>", &tags), "до после");
        assert_eq!(without_blocks("<note>раз</note><note>два</note>три", &tags), "три");
        // Not a block of the program: another tag, a tag nobody closed, a longer name.
        for text in ["<b>важно</b>", "что значит <note> в начале?", "<notebook>тетрадь</notebook>"] { assert_eq!(without_blocks(text, &tags), text); }
    }
}
