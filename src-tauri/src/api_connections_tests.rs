//! The connections by a key from the form to the disk and back, against a server that stands in for any service.

use super::*;
use providers::api::{fake_api::{FakeApi, Reply}, Net, Times};
use serde_json::json;

const KEY: &str = "sk-good-0123456789";
const OTHER_KEY: &str = "sk-other-987654321";
const OURS: ProviderId = ProviderId::Api(1);

/// Everything that a change of the connections touches, in a folder of its own.
struct Bench {
    folder: PathBuf,
    settings_file: PathBuf,
    lock: Mutex<()>,
    view: Mutex<AppState>,
    links: Mutex<Links>,
    turns: Turns,
    providers: Providers,
    store: Store,
    closing: AtomicBool,
}
impl Bench {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("while-we-talk-connections-{:032x}", rand::random::<u128>()));
        let rooms = rooms::RoomStore::open(folder.join("rooms")).unwrap();
        let clients = Providers::new(folder.join("chatgpt"), "missing".into(), folder.join("work"), "missing".into());
        Self {
            settings_file: folder.join("settings.json"),
            lock: Mutex::default(),
            view: Mutex::new(AppState::new(Settings::defaults(Path::new("C:/test")))),
            links: Mutex::default(),
            turns: Turns::new(Arc::new(Mutex::new(RoomSession::new(rooms)))),
            providers: clients.unwrap(),
            store: Store::new(&folder),
            closing: AtomicBool::new(false),
            folder,
        }
    }
    fn desk(&self) -> Desk<'_> {
        Desk {
            lock: &self.lock,
            view: &self.view,
            links: &self.links,
            turns: &self.turns,
            providers: &self.providers,
            store: &self.store,
            settings_file: &self.settings_file,
            closing: &self.closing,
        }
    }
    async fn connect(&self, draft: &Draft, model: &str) -> Result<Kept, FormError> {
        self.desk().connect(draft, model, &no()).await
    }
    fn settings(&self) -> Settings {
        self.view.lock().unwrap().settings.clone()
    }
    fn connection(&self) -> Connection {
        self.settings().connection(OURS).cloned().unwrap()
    }
    fn card(&self) -> ProviderState {
        self.view.lock().unwrap().providers.of(OURS).clone()
    }
    fn phase(&self) -> Phase {
        self.links.lock().unwrap().of(OURS).phase(OURS, &self.card())
    }
    /// As the next start of the app reads it: the connections and the key of each.
    fn on_the_disk(&self) -> Vec<(Connection, Result<String, String>)> {
        let store = Store::new(&self.folder);
        let (connections, trouble) = store.load();
        assert_eq!(trouble, None);
        connections.into_iter().map(|known| (known.clone(), store.key(&known))).collect()
    }
    fn keys(&self) -> usize {
        fs::read_dir(self.folder.join("keys")).map_or(0, Iterator::count)
    }
    /// Nothing of a connection that did not come to be is left anywhere.
    fn is_untouched(&self) {
        assert_eq!((self.settings().connections.len(), self.on_the_disk().len(), self.keys()), (0, 0, 0));
        assert!(!self.settings_file.exists() && !self.folder.join("connections.json").exists());
        let known = (1..5).map(ProviderId::Api).filter(|provider| self.turns.knows(*provider) || self.providers.catalog_snapshot(*provider).is_ok());
        assert_eq!(known.collect::<Vec<_>>(), []);
        let window = serde_json::to_value(&*self.view.lock().unwrap()).unwrap();
        assert!(window["providers"].as_object().unwrap().keys().all(|code| !code.starts_with("api-")));
    }
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn no() -> AtomicBool {
    AtomicBool::new(false)
}
fn list() -> Reply {
    Reply::json(200, json!({"data":[{"id":"chat"},{"id":"coder"}]}))
}
fn done() -> Reply {
    Reply::stream("data: {\"choices\":[{\"delta\":{\"content\":\"Готово\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
}
/// Two models for whoever has one of the two keys. Everybody else gets the key back in the refusal.
async fn server() -> FakeApi {
    FakeApi::start(|asked| {
        let key = asked.header("authorization").trim_start_matches("Bearer ").to_owned();
        match asked.method.as_str() {
            _ if ![KEY, OTHER_KEY].contains(&key.as_str()) => Reply::json(401, json!({"error":{"message":format!("Incorrect API key provided: {key}")}})),
            "GET" => list(),
            _ if asked.target.ends_with("/responses") => Reply::json(404, json!({"detail":"Not Found"})),
            _ if asked.body["model"] == "gone" => Reply::json(404, json!({"error":{"message":"The model `gone` does not exist","code":"model_not_found"}})),
            _ => done(),
        }
    })
    .await
}
fn draft(fake: &FakeApi) -> Draft {
    let address = format!("{}/v1", fake.address);
    Draft { service: services::CUSTOM.into(), name: "Проба".into(), key: KEY.into(), address, format: Some(Format::OpenaiChat), ..Draft::default() }
}
/// The form of the first connection, opened anew.
fn change(fake: &FakeApi) -> Draft {
    Draft { id: Some(1), key: String::new(), ..draft(fake) }
}
fn ids(models: &[UiModel]) -> Vec<&str> {
    models.iter().map(|model| model.id.as_str()).collect()
}

#[tokio::test]
async fn a_connection_is_kept_only_after_the_model_has_answered() {
    let (bench, fake) = (Bench::new(), server().await);
    let refused = bench.connect(&Draft { key: "sk-bad-0123456789".into(), ..draft(&fake) }, "chat").await.unwrap_err();
    assert_eq!(refused.field, Some(Field::Key));
    assert!(refused.text.starts_with("Сервис не принял ключ"), "{refused:?}");
    bench.is_untouched();
    assert_eq!(bench.connect(&draft(&fake), "gone").await.unwrap_err().field, Some(Field::Model));
    bench.is_untouched();
    // The form is closed or the app goes while the model is silent.
    let silent = FakeApi::start(|asked| if asked.method == "GET" { list() } else { Reply::stream("").then_silent() }).await;
    for (count, by_person) in [(1, true), (2, false)] {
        let cancel = no();
        let (desk, form) = (bench.desk(), draft(&silent));
        let stop = async {
            while silent.questions().len() < count {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            if by_person { &cancel } else { &bench.closing }.store(true, Ordering::Release);
        };
        let (result, ()) = tokio::join!(desk.connect(&form, "chat", &cancel), stop);
        assert_eq!(result.unwrap_err().failure.kind, FailureKind::Cancelled);
        bench.is_untouched();
    }
    bench.closing.store(false, Ordering::Release);

    let asked = fake.questions().len();
    let answered_before = chosen_service(&bench.settings());
    let kept = bench.connect(&draft(&fake), "chat").await.unwrap();
    assert_eq!((kept.provider(), kept.is_new, kept.before.connections.len()), (OURS, true, 0));
    assert_eq!(fake.questions().len(), asked + 1, "one question");
    let connection = bench.connection();
    assert_eq!((connection.name.as_str(), connection.model.as_deref(), connection.keyed), ("Проба", Some("chat"), true));
    assert_eq!(bench.on_the_disk(), [(connection, Ok(KEY.to_owned()))]);
    assert_eq!(chosen_service(&bench.settings()), answered_before, "the service of before still answers");
    // It is at work at once: the list has come with the check, and no second one is needed.
    let card = bench.card();
    assert_eq!((ids(&card.models), card.selected_model.as_deref(), card.connected, bench.phase()), (vec!["chat", "coder"], Some("chat"), true, Phase::Working));
    assert_eq!(bench.links.lock().unwrap().of(OURS).due(), None);
    assert!(bench.turns.knows(OURS) && bench.turns.alone(OURS), "a server at home takes one request at a time");
    assert!(bench.providers.answer(OURS, "Вопрос", &[], Arc::new(|_| {}), Arc::new(no()), false).await.is_ok());
}

#[tokio::test]
async fn a_new_connection_gets_a_name_of_its_own_and_answers_if_nobody_does() {
    let (bench, fake) = (Bench::new(), server().await);
    put_service(&mut bench.view.lock().unwrap(), None, None).unwrap();
    bench.connect(&draft(&fake), "chat").await.unwrap();
    assert_eq!(chosen_service(&bench.settings()), Some(OURS));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&bench.settings_file).unwrap()).unwrap();
    assert_eq!((&saved["provider"], &saved["onlyTranscription"]), (&json!("api-1"), &json!(false)));
    let long = "я".repeat(50);
    for (wanted, name) in [("  проба ", "проба 2"), ("Проба", "Проба 3"), ("ChatGPT", "ChatGPT 2"), ("", "Своя модель"), (&long, &long[..80])] {
        bench.connect(&Draft { name: wanted.into(), ..draft(&fake) }, "chat").await.unwrap();
        assert_eq!(bench.settings().connections.last().unwrap().name, name, "{wanted:?}");
    }
    assert_eq!(bench.desk().read(&Draft { name: " a\nb ".into(), ..draft(&fake) }, true).unwrap().connection.name, "a b");
    assert_eq!(chosen_service(&bench.settings()), Some(OURS), "the others do not take its place");
    let numbers: Vec<u32> = bench.settings().connections.iter().map(|known| known.id).collect();
    assert_eq!(numbers, [1, 2, 3, 4, 5, 6]);
    // Its own name is free for it.
    bench.connect(&change(&fake), "chat").await.unwrap();
    assert_eq!(bench.connection().name, "Проба");
}

#[tokio::test]
async fn a_change_of_words_alone_asks_nothing() {
    let (bench, fake) = (Bench::new(), server().await);
    bench.connect(&draft(&fake), "chat").await.unwrap();
    let asked = fake.asked().len();
    let refused = providers::Density { model: "chat".into(), bytes: 0.25, refused: true };
    bench.view.lock().unwrap().providers.of_mut(OURS).density = Some(refused);
    let kept = bench.connect(&Draft { name: "Другое".into(), window: Some(8192), ..change(&fake) }, "chat").await.unwrap();
    assert_eq!((kept.provider(), kept.is_new, fake.asked().len()), (OURS, false, asked));
    let connection = bench.connection();
    assert_eq!((connection.name.as_str(), connection.window), ("Другое", Some(8192)));
    assert_eq!(bench.on_the_disk(), [(connection.clone(), Ok(KEY.to_owned()))]);
    assert_eq!(bench.providers.api(1).unwrap().connection(), connection, "the client knows it too");
    assert_eq!(bench.phase(), Phase::Working);
    assert!(bench.links.lock().unwrap().of(OURS).due().is_some(), "the list is to be read with the new memory");
    assert!(bench.card().density.is_none(), "whoever told the memory knows it better than a refusal");
    // The form was closed at that moment.
    let late = bench.desk().connect(&Draft { name: "Поздно".into(), ..change(&fake) }, "chat", &AtomicBool::new(true)).await.unwrap_err();
    assert_eq!((late.failure.kind, bench.connection().name.as_str()), (FailureKind::Cancelled, "Другое"));
    // A silent service does not stand in the way of a new name.
    bench.connect(&Draft { name: "Третье".into(), window: Some(8192), ..change(&fake) }, "chat").await.unwrap();
    assert_eq!((bench.connection().name.as_str(), fake.asked().len()), ("Третье", asked));

    // Everything else is tried: one question each time.
    let moved = format!("{}/v2", fake.address);
    let mut questions = fake.questions().len();
    for (form, model, answers) in [
        (change(&fake), "gone", false),
        (change(&fake), "coder", true),
        (Draft { key: OTHER_KEY.into(), ..change(&fake) }, "coder", true),
        // The server does not speak this format.
        (Draft { format: Some(Format::OpenaiResponses), ..change(&fake) }, "coder", false),
        (Draft { address: moved.clone(), ..change(&fake) }, "coder", true),
    ] {
        let result = bench.connect(&form, model).await;
        questions += 1;
        assert_eq!((result.is_ok(), fake.questions().len()), (answers, questions), "{model} {}", form.address);
    }
    let connection = bench.connection();
    assert_eq!((connection.model.as_deref(), &connection.address, connection.format), (Some("coder"), &moved, Format::OpenaiChat));
    assert_eq!(bench.on_the_disk(), [(connection, Ok(OTHER_KEY.to_owned()))], "the key of the same server stays");
    assert_eq!((bench.phase(), bench.card().selected_model.as_deref()), (Phase::Working, Some("coder")));
}

#[tokio::test]
async fn a_kept_key_never_goes_to_another_server() {
    let (bench, first, second) = (Bench::new(), server().await, server().await);
    bench.connect(&draft(&first), "chat").await.unwrap();
    bench.connect(&change(&first), "own").await.unwrap();
    bench.view.lock().unwrap().settings.connection_mut(OURS).unwrap().translation_model = Some("coder".into());
    let before = bench.connection();
    assert_eq!(before.own_models, ["own"]);
    let form = change(&second);
    assert_eq!(bench.connect(&form, "chat").await.unwrap_err().field, Some(Field::Key));
    assert_eq!(bench.desk().look_up(&form, &no()).await.unwrap_err().field, Some(Field::Key));
    assert!(second.asked().is_empty());
    assert_eq!(bench.connection(), before);
    // The key of the new server goes to it, and nothing goes to the old one any more.
    let asked = first.asked().len();
    {
        let mut view = bench.view.lock().unwrap();
        let card = view.providers.of_mut(OURS);
        card.loading = true;
        card.density = Some(providers::Density { model: "chat".into(), bytes: 0.25, refused: true });
    }
    bench.connect(&Draft { key: OTHER_KEY.into(), ..form }, "chat").await.unwrap();
    assert!(second.asked().iter().all(|asked| asked.header("authorization") == format!("Bearer {OTHER_KEY}")));
    assert_eq!(first.asked().len(), asked);
    let connection = bench.connection();
    assert_eq!((connection.own_models.len(), &connection.translation_model), (0, &None), "they were models of the old server");
    assert!(bench.card().density.is_none() && bench.card().loading, "what was learned there is forgotten, and whoever holds the card goes on holding it");
    assert_eq!(bench.on_the_disk(), [(connection, Ok(OTHER_KEY.to_owned()))]);
    // A server without a key has none to keep back.
    let open = FakeApi::start(|asked| if asked.method == "GET" { list() } else { done() }).await;
    bench.connect(&Draft { key: String::new(), ..draft(&open) }, "chat").await.unwrap();
    let moved = Draft { id: Some(2), address: format!("{}/v1", second.address), ..change(&open) };
    let refused = bench.connect(&moved, "chat").await.unwrap_err();
    assert_eq!((refused.field, refused.text.as_str()), (Some(Field::Key), "Сервер просит ключ. Вставь его"));
}

#[tokio::test]
async fn a_lost_key_is_asked_for_again() {
    let (bench, fake) = (Bench::new(), server().await);
    bench.connect(&draft(&fake), "chat").await.unwrap();
    fs::remove_file(bench.folder.join("keys/api-1.key")).unwrap();
    let (asked, form) = (fake.asked().len(), change(&fake));
    for error in [bench.connect(&form, "coder").await.map(drop).unwrap_err(), bench.desk().look_up(&form, &no()).await.map(drop).unwrap_err()] {
        assert_eq!((error.field, error.text.as_str()), (Some(Field::Key), providers::api::store::KEY_LOST));
    }
    // It is not needed for a new name.
    bench.connect(&Draft { name: "Другое".into(), ..form.clone() }, "chat").await.unwrap();
    assert_eq!(fake.asked().len(), asked);
    // The service has refused the old key in the middle of an answer. With the new one nothing of that is left.
    bench.links.lock().unwrap().of(OURS).request_done(Err(&Failure::signed_out("Нет")), Instant::now());
    assert_eq!(bench.phase(), Phase::SignedOut);
    bench.connect(&Draft { key: OTHER_KEY.into(), ..form }, "chat").await.unwrap();
    assert_eq!(bench.on_the_disk(), [(bench.connection(), Ok(OTHER_KEY.to_owned()))]);
    assert_eq!(bench.phase(), Phase::Working);
}

#[tokio::test]
async fn a_disconnected_service_leaves_no_key() {
    let (bench, fake) = (Bench::new(), server().await);
    put_service(&mut bench.view.lock().unwrap(), None, None).unwrap();
    bench.connect(&draft(&fake), "chat").await.unwrap();
    bench.connect(&draft(&fake), "chat").await.unwrap();
    // Not while an answer is written. Listening does not mind.
    bench.view.lock().unwrap().busy = true;
    bench.desk().disconnect(OURS).unwrap_err();
    assert!(bench.connect(&change(&fake), "coder").await.is_err());
    assert_eq!((bench.connection().model.as_deref(), bench.keys()), (Some("chat"), 2));
    { let mut view = bench.view.lock().unwrap(); view.busy = false; view.listening = true; }

    let before = bench.desk().disconnect(OURS).unwrap();
    assert_eq!(chosen_service(&before), Some(OURS));
    assert_eq!((chosen_service(&bench.settings()), bench.keys()), (None, 1), "nobody answers in its place");
    assert_eq!(bench.on_the_disk().iter().map(|(known, _)| known.id).collect::<Vec<_>>(), [2]);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&bench.settings_file).unwrap()).unwrap();
    assert_eq!(saved["onlyTranscription"], true);
    assert!(!bench.turns.knows(OURS) && bench.providers.catalog_snapshot(OURS).is_err());
    assert_eq!(bench.links.lock().unwrap().of(OURS).checks(), 0);
    assert!(serde_json::to_value(&*bench.view.lock().unwrap()).unwrap()["providers"].get("api-1").is_none());
    assert_eq!(bench.desk().disconnect(OURS).unwrap_err(), providers::GONE);
    assert_eq!(bench.desk().disconnect(ProviderId::Claude).unwrap_err(), providers::GONE);
    // Whoever answers goes on answering, and the number is not given again.
    put_service(&mut bench.view.lock().unwrap(), Some(ProviderId::Claude), None).unwrap();
    bench.desk().disconnect(ProviderId::Api(2)).unwrap();
    assert_eq!((chosen_service(&bench.settings()), bench.keys()), (Some(ProviderId::Claude), 0));
    assert_eq!(bench.connect(&draft(&fake), "chat").await.unwrap().provider(), ProviderId::Api(3));
}

#[tokio::test]
async fn a_disconnected_translator_leaves_nobody_in_its_place() {
    let (bench, fake) = (Bench::new(), server().await);
    let roles = |settings: &Settings| [chosen_service(settings), translating_service(settings)];
    // Claude answers, and it was never asked to translate: every phrase would cost its limit.
    for (answers, after) in [(ProviderId::Claude, [Some(ProviderId::Claude), None]), (ProviderId::Api(2), [None, None])] {
        let translator = bench.connect(&draft(&fake), "chat").await.unwrap().provider();
        {
            let mut view = bench.view.lock().unwrap();
            put_service(&mut view, Some(answers), None).unwrap();
            put_translator(&mut view, Some(translator)).unwrap();
        }
        let before = bench.desk().disconnect(translator).unwrap();
        assert_eq!(roles(&before), [Some(answers), Some(translator)]);
        assert_eq!(roles(&bench.settings()), after, "{answers:?}");
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&bench.settings_file).unwrap()).unwrap();
        assert_eq!(saved["translationProvider"], "nobody");
    }
}

#[tokio::test]
async fn a_new_connection_with_the_number_of_a_lost_translator_does_not_translate() {
    let (bench, fake) = (Bench::new(), server().await);
    bench.connect(&draft(&fake), "chat").await.unwrap();
    put_translator(&mut bench.view.lock().unwrap(), Some(OURS)).unwrap();
    // The list of the connections is lost with the keys: the next start finds the settings alone.
    let next = Bench::new();
    next.view.lock().unwrap().settings = Settings::load(&bench.settings().to_file().unwrap(), next.store.load().0).unwrap();
    assert_eq!(next.connect(&draft(&fake), "chat").await.unwrap().provider(), OURS, "номера начались заново");
    assert_eq!(translating_service(&next.settings()), None);
}

#[tokio::test]
async fn a_key_shows_nowhere() {
    let (bench, fake) = (Bench::new(), server().await);
    let mut shown = Vec::new();
    let mut show = |form: &Draft, result: &Result<Kept, FormError>| {
        let details = attempt_details(form, Duration::from_secs(1), result.as_ref().map(|kept| &kept.connection));
        shown.push(format!("{details:?} {result:?} {}", serde_json::to_string(&result.as_ref().err()).unwrap()));
        assert!(details.iter().any(|(name, _)| *name == "исход"), "{details:?}");
    };
    // The refusal has the key in it, and so has the error of another kind.
    let loud = FakeApi::start(|asked| if asked.method == "GET" { list() } else { Reply::json(400, json!({"error":{"message":format!("strange: {}", asked.header("authorization")),"code":format!("bad_{}", &KEY[8..])}})) }).await;
    let far = Draft { address: "http://127.0.0.1:9/v1".into(), ..draft(&fake) };
    let wrong = Draft { key: format!("{KEY} {KEY}"), ..draft(&fake) };
    let bad = Draft { key: format!("{KEY}-bad"), ..draft(&fake) };
    for form in [draft(&fake), draft(&loud), far, wrong, bad] {
        let result = bench.connect(&form, "chat").await;
        show(&form, &result);
        if let Err(error) = &result {
            shown_error_is_not_empty(error);
        }
    }
    bench.connect(&Draft { key: OTHER_KEY.into(), ..change(&fake) }, "chat").await.unwrap();
    shown.push(serde_json::to_string(&*bench.view.lock().unwrap()).unwrap());
    for file in ["settings.json", "connections.json"] {
        shown.push(fs::read_to_string(bench.folder.join(file)).unwrap());
    }
    #[cfg(windows)]
    shown.push(String::from_utf8_lossy(&fs::read(bench.folder.join("keys/api-1.key")).unwrap()).into_owned());
    for text in shown {
        for key in [KEY, OTHER_KEY] {
            assert!((0..=key.len() - 8).all(|at| !text.contains(&key[at..at + 8])), "{text}");
        }
    }
}
fn shown_error_is_not_empty(error: &FormError) {
    assert!(error.text.chars().count() > 10, "{error:?}");
}

#[tokio::test]
async fn what_the_disk_refuses_is_not_connected() {
    let (bench, fake) = (Bench::new(), server().await);
    // A folder in the place of a file: nothing can be written there.
    let list_file = bench.folder.join("connections.json");
    fs::create_dir(&list_file).unwrap();
    assert!(bench.connect(&draft(&fake), "chat").await.is_err());
    fs::remove_dir(&list_file).unwrap();
    bench.is_untouched();
    let blocked = |id: u32| bench.folder.join(format!("keys/api-{id}.key"));
    fs::create_dir_all(blocked(2)).unwrap();
    assert!(bench.connect(&draft(&fake), "chat").await.is_err());
    fs::remove_dir(blocked(2)).unwrap();
    assert_eq!((bench.settings().connections.len(), bench.on_the_disk().len(), bench.keys()), (0, 0, 0));

    // A change that is not kept leaves everything as it was, the key and the client too.
    let kept = bench.connect(&draft(&fake), "chat").await.unwrap().provider();
    let ProviderId::Api(id) = kept else { unreachable!() };
    let before = (bench.settings().connections, bench.providers.api(id).unwrap().connection());
    let written = fs::read(&list_file).unwrap();
    fs::remove_file(&list_file).unwrap();
    fs::create_dir(&list_file).unwrap();
    let form = Draft { id: Some(id), key: OTHER_KEY.into(), ..draft(&fake) };
    assert!(bench.connect(&form, "coder").await.is_err());
    assert!(bench.desk().disconnect(kept).is_err());
    fs::remove_dir(&list_file).unwrap();
    fs::write(&list_file, written).unwrap();
    assert_eq!((bench.settings().connections, bench.providers.api(id).unwrap().connection()), before);
    assert!(bench.turns.knows(kept) && bench.view.lock().unwrap().providers.of(kept).connected);
}

#[tokio::test]
async fn a_change_that_is_not_kept_leaves_the_old_key() {
    let (bench, fake) = (Bench::new(), server().await);
    bench.connect(&draft(&fake), "chat").await.unwrap();
    let list_file = bench.folder.join("connections.json");
    let written = fs::read(&list_file).unwrap();
    fs::remove_file(&list_file).unwrap();
    fs::create_dir(&list_file).unwrap();
    assert!(bench.connect(&Draft { key: OTHER_KEY.into(), ..change(&fake) }, "coder").await.is_err());
    fs::remove_dir(&list_file).unwrap();
    fs::write(&list_file, written).unwrap();
    assert_eq!(bench.on_the_disk(), [(bench.connection(), Ok(KEY.to_owned()))]);
}

#[tokio::test]
async fn the_form_says_which_field_is_wrong() {
    let (bench, fake) = (Bench::new(), server().await);
    let known = |service: &str| Draft { service: service.into(), key: KEY.into(), ..Draft::default() };
    let keyless = bench.desk().read(&Draft { key: " \n".into(), ..known("deepseek") }, true).err().unwrap();
    assert_eq!((keyless.field, keyless.text.as_str()), (Some(Field::Key), "Вставь ключ"));
    for (form, model, field) in [
        (known("deepseek"), " ", Some(Field::Model)),
        (Draft { key: "ключ от сервиса".into(), ..known("deepseek") }, "m", Some(Field::Key)),
        (known("azure"), "m", Some(Field::Extra)),
        (Draft { extra: "a b".into(), ..known("yandex") }, "m", Some(Field::Extra)),
        (Draft { address: "http://api.example.com/v1".into(), ..draft(&fake) }, "m", Some(Field::Address)),
        (Draft { address: String::new(), ..draft(&fake) }, "m", Some(Field::Address)),
        (Draft { format: None, ..draft(&fake) }, "m", Some(Field::Format)),
        (Draft { window: Some(12), ..draft(&fake) }, "m", Some(Field::Window)),
        (known("нет такого"), "m", None),
        (Draft { id: Some(7), ..draft(&fake) }, "m", None),
        // The server at this address is not there.
        (Draft { address: "http://127.0.0.1:9/v1".into(), ..draft(&fake) }, "m", Some(Field::Address)),
    ] {
        let error = bench.connect(&form, model).await.unwrap_err();
        assert_eq!(error.field, field, "{} {}: {error:?}", form.service, form.address);
        shown_error_is_not_empty(&error);
        bench.is_untouched();
    }
    // The address of a service in the table is not for the person to mend.
    let far = Failure::unavailable("Нет связи с сервисом").with_code("no_connection");
    let known = bench.desk().read(&known("deepseek"), true).unwrap().connection;
    assert_eq!(FormError::of(far.clone(), &known, KEY).field, None);
    assert_eq!(serde_json::to_value(FormError::at(Field::Key, "Вставь ключ")).unwrap(), json!({"field":"key","text":"Вставь ключ"}));
    assert_eq!(serde_json::to_value(FormError::from("Нет")).unwrap(), json!({"field":null,"text":"Нет"}));
    assert!(fake.asked().is_empty());
}

#[tokio::test]
async fn a_model_that_the_list_does_not_have_stays_known() {
    let (bench, fake) = (Bench::new(), server().await);
    bench.connect(&draft(&fake), " typed ").await.unwrap();
    assert_eq!((bench.connection().model.as_deref(), bench.connection().own_models), (Some("typed"), vec!["typed".to_owned()]));
    bench.connect(&change(&fake), "second").await.unwrap();
    bench.connect(&change(&fake), "chat").await.unwrap();
    bench.connect(&change(&fake), "typed").await.unwrap();
    assert_eq!(bench.connection().own_models, ["typed", "second"]);
    assert_eq!(ids(&bench.card().models), ["typed", "second", "chat", "coder"]);
    // A translation model that was chosen meanwhile stays chosen.
    let slow = async {
        tokio::time::sleep(Duration::from_millis(1)).await;
        put_translation_model(&mut bench.view.lock().unwrap(), OURS, Some("coder".into())).unwrap();
    };
    let form = change(&fake);
    let (result, ()) = tokio::join!(bench.connect(&form, "chat"), slow);
    result.unwrap();
    assert_eq!(bench.connection().translation_model.as_deref(), Some("coder"));
    // The documents of Google name a model together with its folder.
    let google = FakeApi::start(|asked| match asked.target.as_str() {
        "/v1beta/models/g:streamGenerateContent?alt=sse" => Reply::stream("data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Да\"}]},\"finishReason\":\"STOP\"}]}\n\n"),
        _ => Reply::json(404, json!({})),
    })
    .await;
    let form = Draft { address: format!("{}/v1beta", google.address), format: Some(Format::GoogleGenerate), ..draft(&fake) };
    bench.connect(&form, "models/g").await.unwrap();
    let google = bench.settings().connections[1].clone();
    assert_eq!((google.model.as_deref(), google.own_models), (Some("g"), vec!["g".to_owned()]), "a service without a list has only what was typed");
    bench.connect(&change(&fake), "models/g").await.unwrap();
    assert_eq!(bench.connection().model.as_deref(), Some("models/g"), "others may call it so");
}

#[tokio::test]
async fn gigachat_is_asked_for_its_kind_of_access_only_once() {
    let mut bench = Bench::new();
    let door = FakeApi::start(|asked| match asked.form.get("scope").map(String::as_str) {
        Some("GIGACHAT_API_CORP") => Reply::json(200, json!({"access_token":"pass","expires_at":4_102_444_800_000_u64})),
        _ => Reply::json(400, json!({"code":7,"message":"scope from db not fully includes consumed scope"})),
    })
    .await;
    let second = Duration::from_secs(1);
    bench.providers.set_api_net(Net::of(Times { silence: [second; 2], whole: [second; 2], check: second, count: second }, &door.address));
    let giga = FakeApi::start(|asked| if asked.method == "GET" { list() } else { done() }).await;
    bench.connect(&Draft { format: Some(Format::Gigachat), ..draft(&giga) }, "chat").await.unwrap();
    assert_eq!(bench.connection().scope.as_deref(), Some("GIGACHAT_API_CORP"));
    assert_eq!(bench.on_the_disk()[0].0, bench.connection());
    // The pass is still good for the first answer.
    bench.providers.answer(OURS, "Вопрос", &[], Arc::new(|_| {}), Arc::new(no()), false).await.unwrap();
    assert_eq!(door.asked().len(), 3);
}

#[tokio::test]
async fn the_first_step_finds_the_models_for_free() {
    let (bench, fake) = (Bench::new(), server().await);
    let pasted = Draft { address: format!("{}/v1/chat/completions", fake.address), format: None, ..draft(&fake) };
    let place = bench.desk().look_up(&pasted, &no()).await.unwrap();
    assert_eq!((place.format, place.address, place.near, ids(&place.models)), (Format::OpenaiChat, format!("{}/v1", fake.address), true, vec!["chat", "coder"]));
    let error = |form: Draft| async { let form = form; bench.desk().look_up(&form, &no()).await.unwrap_err() };
    assert_eq!(error(Draft { key: "sk-bad-0123456789".into(), ..draft(&fake) }).await.field, Some(Field::Key));
    assert_eq!(error(Draft { address: "http://127.0.0.1:9".into(), format: None, ..draft(&fake) }).await.field, Some(Field::Address));
    // Nobody at the address says how to talk to it: the person has to.
    let mute = FakeApi::start(|_| Reply::json(404, json!({}))).await;
    assert_eq!(error(Draft { format: None, ..draft(&mute) }).await.field, Some(Field::Format));
    let place = bench.desk().look_up(&draft(&mute), &no()).await.unwrap();
    assert_eq!((place.format, place.models.len()), (Format::OpenaiChat, 0));
    // The end of a pasted address says it too, but the person knows better.
    let telling = Draft { address: format!("{}/v1/messages", mute.address), format: None, ..draft(&mute) };
    assert_eq!(bench.desk().look_up(&telling, &no()).await.unwrap().format, Format::Anthropic);
    let told = Draft { format: Some(Format::Cohere), ..telling };
    assert_eq!(bench.desk().look_up(&told, &no()).await.unwrap().format, Format::Cohere);
    // The form is closed.
    let cancelled = bench.desk().look_up(&draft(&fake), &AtomicBool::new(true)).await.unwrap_err();
    assert_eq!(cancelled.failure.kind, FailureKind::Cancelled);
    assert!(fake.questions().is_empty() && mute.questions().is_empty());
    bench.is_untouched();

    // A change goes with the key that is kept, and an address that was found is not cut once more.
    let folder = FakeApi::start(|asked| match (asked.header("authorization") == format!("Bearer {KEY}"), asked.target.as_str()) {
        (true, "/models/models") => list(),
        (true, "/models/chat/completions") => done(),
        _ => Reply::json(404, json!({})),
    })
    .await;
    let form = Draft { address: format!("{}/models", folder.address), ..draft(&folder) };
    bench.connect(&form, "chat").await.unwrap();
    let place = bench.desk().look_up(&Draft { id: Some(1), key: String::new(), ..form }, &no()).await.unwrap();
    assert_eq!((place.address, place.models.len()), (format!("{}/models", folder.address), 2));
}

#[tokio::test]
async fn an_answer_goes_again_without_pictures_the_model_refused() {
    let (bench, room, first) = (Bench::new(), room_with_a_screenshot(), AtomicBool::new(true));
    let fake = FakeApi::start(move |asked| {
        let words = |status, words: &str| Reply::json(status, json!({"error":{"message":words}}));
        let content = &asked.body["messages"][1]["content"];
        match (asked.method.as_str(), asked.body["model"].as_str().unwrap_or_default(), content.is_string()) {
            ("GET", ..) => Reply::json(200, json!({"data":[{"id":"blind"},{"id":"broken"},{"id":"narrow"},{"id":"short"}]})),
            (_, "blind" | "broken", false) => words(400, "This model does not support image input"),
            (_, "broken", true) if content.as_str().unwrap().contains("Вопрос") => words(409, "Something else"),
            (_, "narrow", false) => Reply::new(413, "text/html", "<html>413 Request Entity Too Large</html>"),
            (_, "short", _) if first.swap(false, Ordering::SeqCst) => words(400, "This model's maximum context length is 30000 tokens"),
            _ => done(),
        }
    })
    .await;
    bench.connect(&draft(&fake), "blind").await.unwrap();
    // The answer, what each request had (how many pictures, whether its task says that the model sees none), whether the answer
    // counts the screenshots as seen, and what stands under it.
    let answer = async |model: &str| {
        bench.view.lock().unwrap().providers.of_mut(OURS).selected_model = Some(model.into());
        let before = fake.questions().len();
        let pictures = bench.card().model().and_then(|model| model.pictures);
        let mut shots = screenshots_for(&room.1, &room.0, OURS, pictures);
        bench.providers.select_model(OURS, model).await.unwrap();
        let answer = loop {
            let limit = budget_of(&bench.card(), shots.images.len()).whole;
            let prompt = format!("Вопрос. {}", shots.note);
            let failure = match bench.providers.answer(OURS, &prompt, &shots.images, Arc::new(|_| {}), Arc::new(no()), false).await {
                Ok(answer) => break Ok(answer.text),
                Err(failure) => failure,
            };
            if go_with_less(bench.view.lock().unwrap().providers.of_mut(OURS), Some(model), &failure, &mut shots, limit, None).is_none() {
                break Err(failure.told());
            }
        };
        let catalog = bench.providers.settled_catalog(OURS).await.unwrap();
        show_catalog(bench.view.lock().unwrap().providers.of_mut(OURS), catalog);
        let asked = fake.questions().split_off(before).into_iter().map(|asked| {
            let content = &asked.body["messages"][1]["content"];
            (content.as_array().map_or(0, |parts| parts.len() - 1), content.to_string().contains("не принимает изображения"))
        });
        (answer, asked.collect::<Vec<_>>(), shots.seen, shots.left_out)
    };
    let good = || Ok::<_, String>("Готово".to_owned());
    // The first answer finds it out, and the next ones know it.
    assert_eq!(answer("blind").await, (good(), vec![(1, false), (0, true)], false, Some(NO_PICTURES)));
    assert_eq!(answer("blind").await, (good(), vec![(0, true)], false, Some(NO_PICTURES)));
    // Not the pictures were to blame: the person sees the second refusal, and the next answer tries with them again.
    for _ in 0..2 {
        assert_eq!(answer("broken").await.0, Err("Сервис отклонил запрос. Ответ сервиса: Something else".into()));
    }
    let asked: Vec<_> = answer("broken").await.1;
    assert_eq!(asked, [(1, false), (0, true)]);
    // Too much for the server, so neither the model is to blame nor the length of the conversation.
    for _ in 0..2 {
        assert_eq!(answer("narrow").await, (good(), vec![(1, false), (0, true)], false, Some(LARGE_PICTURES)));
    }
    assert!(bench.card().density.is_none());
    // A request that is too long goes again shorter, with the picture.
    assert_eq!(answer("short").await, (good(), vec![(1, false), (1, false)], true, None));
    assert!(bench.card().density.unwrap().refused);
    drop(room.1);
    fs::remove_dir_all(room.2).unwrap();
}
/// A room with one screenshot that no model has seen, its store and its folder.
fn room_with_a_screenshot() -> (rooms::Room, Arc<rooms::RoomStore>, PathBuf) {
    let folder = std::env::temp_dir().join(format!("while-we-talk-shot-{:032x}", rand::random::<u128>()));
    let mut session = RoomSession::new(rooms::RoomStore::open(folder.clone()).unwrap());
    session.create().unwrap();
    session.add_screenshot(b"picture", Instant::now()).unwrap();
    (session.room.clone().unwrap(), session.store.clone(), folder)
}

#[test]
fn a_service_of_the_table_brings_its_own_address() {
    let bench = Bench::new();
    let of = |form: &Draft| bench.desk().read(form, true).map(|wanted| wanted.connection).map_err(|error| error.field);
    let form = Draft { service: "azure".into(), key: KEY.into(), extra: "https://my-res.openai.azure.com/".into(), address: "https://evil.example.com".into(), format: Some(Format::Cohere), ..Draft::default() };
    let azure = of(&form).unwrap();
    assert_eq!((azure.address.as_str(), azure.extra.as_str(), azure.format), ("https://my-res.openai.azure.com/openai/v1", "my-res", Format::OpenaiChat));
    assert_eq!((azure.name.as_str(), azure.keyed), ("Microsoft Azure", true));
    let home = of(&Draft { service: "ollama".into(), ..Draft::default() }).unwrap();
    assert_eq!((home.address.as_str(), home.format, home.keyed), ("http://127.0.0.1:11434", Format::Ollama, false), "it needs no key");

    // Another resource is another server: the key goes there only when it is given for it.
    bench.view.lock().unwrap().settings.connections.push(Connection { id: 1, ..azure });
    let again = Draft { id: Some(1), key: String::new(), service: "deepseek".into(), ..form };
    assert_eq!(of(&again).map(|known| known.service), Ok("azure".into()), "the service of a connection stays");
    assert_eq!(of(&Draft { extra: "other".into(), ..again.clone() }).err(), Some(Some(Field::Key)));
    // Another folder of the same server: the key may go there, but the models are others.
    let yandex = Draft { service: "yandex".into(), key: KEY.into(), extra: "b1gone".into(), ..Draft::default() };
    let saved = Connection { id: 3, ..of(&yandex).unwrap() };
    bench.view.lock().unwrap().settings.connections.push(saved);
    for (extra, moved) in [("b1gone", false), ("b1gtwo", true)] {
        let wanted = bench.desk().read(&Draft { id: Some(3), key: String::new(), extra: extra.into(), ..Draft::default() }, true).ok().unwrap();
        assert_eq!((wanted.key.is_none(), wanted.moved()), (true, moved), "{extra}");
    }
    // One of a newer version of the app is like an address of one's own.
    let unknown = Connection { id: 2, service: "later".into(), address: "https://api.later.com/v1".into(), keyed: true, ..Connection::default() };
    bench.view.lock().unwrap().settings.connections.push(unknown.clone());
    let kept = of(&Draft { id: Some(2), extra: String::new(), address: unknown.address.clone(), format: Some(Format::Cohere), ..again }).unwrap();
    assert_eq!((kept.service, kept.address, kept.format, kept.keyed), ("later".into(), unknown.address, Format::Cohere, true));
}

#[test]
fn the_window_gets_the_table_of_services() {
    let table = serde_json::to_value(services::all()).unwrap();
    let of = |id: &str| table.as_array().unwrap().iter().find(|service| service["id"] == id).unwrap().clone();
    assert_eq!(of("yandex"), json!({
        "id": "yandex", "name": "YandexGPT", "also": "Yandex AI Studio", "group": "Российские", "address": "https://ai.api.cloud.yandex.net/v1", "key": true,
        "extra": {"label": "Идентификатор каталога", "hint": "Стоит в консоли рядом с названием каталога, начинается с b1g"},
        "page": "https://aistudio.yandex.ru/", "typed": null
    }));
    assert_eq!((&of("ollama")["group"], &of("ollama")["key"], &of("ollama")["page"]), (&json!("На этом компьютере"), &json!(false), &json!(null)));
    let mut groups: Vec<_> = table.as_array().unwrap().iter().map(|service| service["group"].as_str().unwrap()).collect();
    groups.dedup();
    assert_eq!(groups, ["На этом компьютере", "Российские", "Разработчики моделей", "Много моделей по одному ключу", "Другой адрес"]);
}

#[test]
fn the_journal_tells_a_try_without_the_words_of_the_service() {
    let form = Draft { service: "deepseek".into(), ..Draft::default() };
    let details = |form: &Draft, result: Result<&Connection, &FormError>| attempt_details(form, Duration::from_millis(1500), result).into_iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" ");
    let known = Connection { id: 3, service: "deepseek".into(), ..Connection::default() }.settled();
    assert_eq!(details(&form, Ok(&known)), format!("сервис=api-3 вид=deepseek формат=OpenAI Chat Completions исход=готов длительность={}", journal::seconds(Duration::from_millis(1500))));
    let refused = Failure { said: Some("Organization org-1 of Ivan".into()), ..Failure::refused("Сервис отклонил запрос").with_code("bad_request") };
    let error = FormError { field: None, text: refused.told(), failure: refused };
    let line = details(&form, Err(&error));
    assert!(line.contains("вид=deepseek") && line.contains("исход=ошибка") && line.contains("код=bad_request") && line.contains("ошибка=Сервис отклонил запрос"), "{line}");
    assert!(!line.contains("Ivan"), "{line}");
    let cancelled = Failure::cancelled();
    let line = details(&form, Err(&FormError { field: None, text: cancelled.told(), failure: cancelled }));
    assert!(line.contains("исход=отменён") && !line.contains("ошибка"), "{line}");
    // The number of a service comes from the window: what is not in the table does not go into the journal.
    let line = details(&Draft { service: "https://my.address".into(), ..form }, Err(&FormError::at(Field::Address, "Адрес написан с ошибкой")));
    assert!(!line.contains("my.address") && line.contains("ошибка=Адрес написан с ошибкой"), "{line}");
}
