//! What is kept of the connections between the runs: all of them in one list, and the key of each in a file of its own.

use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU32;

/// What the person sees in place of a key that is lost.
pub const KEY_LOST: &str = "Сохранённый ключ не читается. Вставь его заново";
const KEY_NOT_KEPT: &str = "Не удалось сохранить ключ на диске";
const NOT_KEPT: &str = "Не удалось сохранить подключения на диске";
/// The list is whole, and the next start may read it.
const NOT_OPENED: &str =
    "Файл connections.json со списком подключений по API не открылся: похоже, его держит другая программа. Перезапусти приложение, и подключения вернутся";

/// The list as it lies on the disk.
#[derive(Default, Serialize, Deserialize)]
struct Listed<T> {
    /// The last number given. It never goes to another connection.
    last: u32,
    connections: T,
}

pub struct Store {
    /// Where the settings lie too.
    folder: PathBuf,
    last: AtomicU32,
    /// What the file has, or would have if there were one. The same is not written again. `None`: the file did not open, and nothing
    /// is written over the connections in it.
    written: std::sync::Mutex<Option<Vec<u8>>>,
}
impl Store {
    pub fn new(folder: &Path) -> Self {
        let nothing = serde_json::to_vec_pretty(&Listed::<[Connection; 0]>::default()).unwrap_or_default();
        Self { folder: folder.into(), last: AtomicU32::new(0), written: std::sync::Mutex::new(Some(nothing)) }
    }
    fn written(&self) -> std::sync::MutexGuard<'_, Option<Vec<u8>>> {
        self.written.lock().unwrap_or_else(|broken| broken.into_inner())
    }
    fn list(&self) -> PathBuf {
        self.folder.join("connections.json")
    }
    fn key_file(&self, id: u32) -> PathBuf {
        self.folder.join(format!("keys/api-{id}.key"))
    }
    /// The connections, and what to tell the person if some of them could not be read. Those stay in a file beside.
    pub fn load(&self) -> (Vec<Connection>, Option<String>) {
        let damaged = self.folder.join("connections.damaged.json");
        let mut warning = None;
        let mut listed = Listed::<Vec<Value>>::default();
        match read_file(&self.list()) {
            Ok(bytes) => {
                match serde_json::from_slice(&bytes) {
                    Ok(known) => listed = known,
                    Err(_) => {
                        let _ = std::fs::rename(self.list(), &damaged);
                        warning = Some("Список подключений по API не читается. Подключи сервисы заново. Прежний список остался в файле connections.damaged.json");
                    }
                }
                *self.written() = Some(bytes);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                warning = Some(NOT_OPENED);
                *self.written() = None;
            }
        }
        let mut connections: Vec<Connection> = Vec::new();
        for one in &listed.connections {
            let known = serde_json::from_value::<Connection>(one.clone()).ok().map(Connection::settled);
            match known.filter(|known| known.is_whole() && !connections.iter().any(|other| other.id == known.id)) {
                Some(known) => connections.push(known),
                None => warning = Some("Часть подключений по API не читается. Подключи эти сервисы заново. Прежний список остался в файле connections.damaged.json"),
            }
        }
        if connections.len() < listed.connections.len() {
            let _ = std::fs::copy(self.list(), &damaged);
        }
        let files = std::fs::read_dir(self.folder.join("keys")).into_iter().flatten().flatten();
        let left = files.filter_map(|file| file.file_name().to_str()?.strip_prefix("api-")?.strip_suffix(".key")?.parse().ok());
        let last = connections.iter().map(|known| known.id).chain(left).fold(listed.last, u32::max);
        self.last.store(last, Ordering::SeqCst);
        (connections, warning.map(Into::into))
    }
    pub fn save(&self, connections: &[Connection]) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&Listed { last: self.last.load(Ordering::SeqCst), connections }).map_err(|_| NOT_KEPT)?;
        let mut written = self.written();
        match &*written {
            // The settings are written with the list, and they need not wait for it.
            None if connections.is_empty() => return Ok(()),
            None => return Err(NOT_OPENED.into()),
            Some(same) if *same == bytes => return Ok(()),
            Some(_) => {}
        }
        std::fs::create_dir_all(&self.folder).and_then(|()| replace_file(&self.list(), &bytes)).map_err(|_| NOT_KEPT)?;
        *written = Some(bytes);
        Ok(())
    }
    /// A number for a new connection.
    pub fn next(&self) -> u32 {
        self.last.fetch_add(1, Ordering::SeqCst) + 1
    }
    /// The key of a connection. Empty: there is none, and the service answers without one.
    pub fn key(&self, connection: &Connection) -> Result<String, String> {
        match secret_file::read(&self.key_file(connection.id)) {
            Ok(Some(key)) => String::from_utf8(key).map_err(|_| KEY_LOST.into()),
            Ok(None) if !connection.keyed => Ok(String::new()),
            _ => Err(KEY_LOST.into()),
        }
    }
    pub fn keep_key(&self, id: u32, key: &str) -> Result<(), String> {
        if key.is_empty() {
            return self.forget_key(id);
        }
        let file = self.key_file(id);
        std::fs::create_dir_all(self.folder.join("keys")).and_then(|()| secret_file::write(&file, key.as_bytes())).map_err(|_| KEY_NOT_KEPT.into())
    }
    pub fn forget_key(&self, id: u32) -> Result<(), String> {
        match std::fs::remove_file(self.key_file(id)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err("Не удалось стереть ключ с диска".into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("wwt-connections-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }
    fn deepseek(id: u32) -> Connection {
        Connection {
            id,
            service: "deepseek".into(),
            name: "DeepSeek".into(),
            keyed: true,
            model: Some("deepseek-chat".into()),
            own_models: vec!["deepseek-chat".into()],
            window: Some(64_000),
            ..Connection::default()
        }
        .settled()
    }
    fn own(id: u32, address: &str) -> Connection {
        Connection { id, service: services::CUSTOM.into(), name: "Своя модель".into(), format: Format::Anthropic, address: address.into(), ..Connection::default() }
    }
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn connections_outlive_a_restart_and_the_key_is_in_neither_file() {
        let folder = folder();
        let store = Store::new(&folder);
        assert_eq!(store.load(), (vec![], None), "файлов ещё нет");
        let (first, second) = (store.next(), store.next());
        assert_eq!((first, second), (1, 2));
        let home = own(second, "http://192.168.1.5:8080/v1");
        store.keep_key(first, "sk-SECRET-KEY").unwrap();
        store.save(&[deepseek(first), home.clone()]).unwrap();

        let store = Store::new(&folder);
        assert_eq!(store.load(), (vec![deepseek(1), home.clone()], None));
        assert_eq!(store.key(&deepseek(1)).as_deref(), Ok("sk-SECRET-KEY"));
        assert_eq!(store.key(&home).as_deref(), Ok(""), "свой сервер отвечает и без ключа");
        let has_key = |file: &str| std::fs::read(folder.join(file)).unwrap().windows(10).any(|part| part == b"SECRET-KEY");
        assert!(!has_key("connections.json"));
        #[cfg(windows)]
        assert!(!has_key("keys/api-1.key"));
        #[cfg(unix)]
        for file in ["connections.json", "keys/api-1.key"] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(folder.join(file)).unwrap().permissions().mode() & 0o777, 0o600, "{file}");
        }

        // Another key takes the place of the first. An empty one means that there is none.
        store.keep_key(1, "sk-second").unwrap();
        assert_eq!(store.key(&deepseek(1)).as_deref(), Ok("sk-second"));
        store.keep_key(2, "sk-home").unwrap();
        store.keep_key(2, "").unwrap();
        assert_eq!((store.key(&home).as_deref(), names(&folder.join("keys"))), (Ok(""), vec!["api-1.key".into()]));
        // The key goes with the connection, and its number is never given again.
        store.forget_key(1).unwrap();
        store.forget_key(1).unwrap();
        store.save(&[]).unwrap();
        assert_eq!(names(&folder.join("keys")), Vec::<String>::new());
        let store = Store::new(&folder);
        assert_eq!((store.load(), store.next()), ((vec![], None), 3));
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[test]
    fn the_list_is_written_only_when_it_changes() {
        let folder = folder();
        let store = Store::new(&folder);
        store.save(&[]).unwrap();
        assert_eq!(names(&folder), Vec::<String>::new(), "у кого нет подключений, у того нет и файла");
        let mine = [deepseek(store.next())];
        store.save(&mine).unwrap();
        let written = || std::fs::metadata(folder.join("connections.json")).unwrap().modified().unwrap();
        let first = written();
        std::thread::sleep(Duration::from_millis(30));
        store.save(&mine).unwrap();
        let next = Store::new(&folder);
        next.save(&next.load().0).unwrap();
        assert_eq!(written(), first, "ни снова, ни после перезапуска");
        store.save(&[]).unwrap();
        assert_ne!(written(), first);
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[test]
    fn a_damaged_list_is_set_aside() {
        let folder = folder();
        let list = folder.join("connections.json");
        for damaged in ["{\"last\":1,\"connec", "", "[]", "{\"last\":1,\"connections\":7}"] {
            std::fs::write(&list, damaged).unwrap();
            let (connections, warning) = Store::new(&folder).load();
            assert!(connections.is_empty() && warning.unwrap().contains("connections.damaged.json"), "{damaged}");
            assert_eq!(names(&folder), ["connections.damaged.json"], "{damaged}");
            assert_eq!(std::fs::read_to_string(folder.join("connections.damaged.json")).unwrap(), damaged);
        }

        // One that this version does not understand takes no other with it, and the list stays whole beside.
        std::fs::remove_file(folder.join("connections.damaged.json")).unwrap();
        std::fs::create_dir_all(folder.join("keys")).unwrap();
        std::fs::write(folder.join("keys/api-9.key"), "left").unwrap();
        let strange = [
            json!({"id":2,"service":"newhub","format":"smoke","address":"https://new.hub/v1"}),
            json!({"id":3,"service":"custom","address":"http://far.example/v1"}),
            json!({"id":4,"service":"custom","address":"nowhere"}),
            json!({"id":5,"service":"azure","extra":"evil.example/?"}),
            json!({"id":1,"service":"deepseek"}),
            json!({"id":0,"service":"deepseek"}),
            json!("a word"),
        ];
        for one in strange {
            // A later version may write more about a connection than this one knows.
            let good = json!({"id":1,"service":"deepseek","name":"DeepSeek","model":"a","colour":"blue"});
            let text = json!({"last":5,"connections":[good, one, {"id":7,"service":"newhub","format":"anthropic","address":"https://new.hub"}]}).to_string();
            std::fs::write(&list, &text).unwrap();
            let store = Store::new(&folder);
            let (connections, warning) = store.load();
            assert_eq!(connections.iter().map(|known| (known.id, known.address.as_str())).collect::<Vec<_>>(), [(1, "https://api.deepseek.com"), (7, "https://new.hub")], "{one}");
            assert!(warning.is_some(), "{one}");
            assert_eq!(std::fs::read_to_string(folder.join("connections.damaged.json")).unwrap(), text);
            assert_eq!(std::fs::read_to_string(&list).unwrap(), text, "до первой записи список прежний");
            assert_eq!(store.next(), 10, "номер файла, который остался, не занят снова");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[test]
    fn a_list_that_did_not_open_is_not_written_over() {
        let folder = folder();
        // It is there and nobody can read it: a folder stands in its place.
        std::fs::create_dir(folder.join("connections.json")).unwrap();
        let store = Store::new(&folder);
        let (connections, warning) = store.load();
        assert!(connections.is_empty() && warning.as_deref().is_some_and(|told| !told.contains("damaged") && told.contains("Перезапусти")), "{warning:?}");
        assert_eq!(names(&folder), ["connections.json"], "список остался на месте");
        // The settings go on being written, but a new connection would take the place of those in the list.
        assert_eq!(store.save(&[]), Ok(()));
        assert_eq!(store.save(&[deepseek(store.next())]).unwrap_err(), warning.unwrap());
        assert_eq!(names(&folder), ["connections.json"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn a_file_that_another_program_holds_is_waited_for_and_never_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = folder();
        let store = Store::new(&folder);
        let mine = vec![deepseek(store.next())];
        store.save(&mine).unwrap();
        store.keep_key(1, "sk-SECRET-KEY").unwrap();
        let hold = |file: &str, share: u32| std::fs::OpenOptions::new().read(true).share_mode(share).open(folder.join(file)).unwrap();
        // For a moment, as an antivirus does.
        for file in ["connections.json", "keys/api-1.key"] {
            let held = hold(file, 0);
            let end = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                drop(held);
            });
            let store = Store::new(&folder);
            assert_eq!((store.load(), store.key(&mine[0]).as_deref()), ((mine.clone(), None), Ok("sk-SECRET-KEY")), "{file}");
            end.join().unwrap();
        }
        // For longer: nobody else may open the file, or they may only move it.
        let good = std::fs::read(folder.join("connections.json")).unwrap();
        for share in [0, 4] {
            let held = hold("connections.json", share);
            let store = Store::new(&folder);
            assert!(matches!(store.load(), (connections, Some(_)) if connections.is_empty()));
            drop(held);
            store.save(&[]).unwrap();
            store.save(&[own(store.next(), "https://my.example/v1")]).unwrap_err();
            assert_eq!((names(&folder), std::fs::read(folder.join("connections.json")).unwrap()), (vec!["connections.json".into(), "keys".into()], good.clone()), "{share}");
        }
        assert_eq!(Store::new(&folder).load(), (mine, None), "со следующего запуска всё на месте");
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[test]
    fn a_service_of_the_table_has_its_address_there() {
        let folder = folder();
        let moved = json!({"last":2,"connections":[
            {"id":1,"service":"deepseek","format":"anthropic","address":"https://old.example"},
            {"id":2,"service":"azure","extra":"my-models","address":"https://old.example"},
        ]});
        std::fs::write(folder.join("connections.json"), moved.to_string()).unwrap();
        let (connections, warning) = Store::new(&folder).load();
        assert_eq!(warning, None);
        assert_eq!((connections[0].format, connections[0].address.as_str()), (Format::OpenaiChat, "https://api.deepseek.com"));
        assert_eq!(connections[1].address, "https://my-models.openai.azure.com/openai/v1");
        std::fs::remove_dir_all(&folder).unwrap();
    }
    #[tokio::test]
    async fn a_key_that_cannot_be_read_does_not_drop_the_connection() {
        let folder = folder();
        let store = Store::new(&folder);
        assert_eq!(store.key(&deepseek(1)), Err(KEY_LOST.into()), "ключ был, а файла нет");
        assert_eq!(store.key(&Connection { keyed: true, ..own(1, "https://my.example/v1") }), Err(KEY_LOST.into()), "и у своего адреса");
        std::fs::create_dir_all(folder.join("keys/api-1.key")).unwrap();
        assert_eq!(store.key(&deepseek(1)), Err(KEY_LOST.into()));
        assert_eq!(store.key(&own(1, "https://my.example/v1")), Err(KEY_LOST.into()), "ключ был, без него спрашивать нельзя");
        #[cfg(windows)]
        {
            std::fs::write(folder.join("keys/api-2.key"), "of another person").unwrap();
            assert_eq!(store.key(&deepseek(2)), Err(KEY_LOST.into()));
        }
        let api = Api::new(Net::new().unwrap(), deepseek(1), store.key(&deepseek(1)));
        assert!(!api.catalog().connected && api.catalog().selected.as_deref() == Some("deepseek-chat"));
        assert_eq!(api.catalog().note.as_deref(), Some(KEY_LOST), "строка говорит об этом и без проверки");
        let (no, by_hand) = (AtomicBool::new(false), true);
        let failure = api.refresh(by_hand, &no, &no).await.unwrap_err();
        assert_eq!((failure.kind, failure.text.as_str()), (FailureKind::SignedOut, KEY_LOST), "сервис ни о чём не спрошен");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
