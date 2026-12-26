//! A connection at work: the list of its models, the questions to them and what has been learned on the way.

use super::gigachat::Pass;
use super::models::Details;
use super::net::{lost, secret, silent, too_slow};
use super::stream::Reader;
use super::*;
use futures_util::{future::join_all, StreamExt};
use std::collections::{HashMap, HashSet};
use std::sync::MutexGuard;

/// The memory that Ollama is asked for when nobody has told how much: half an hour of a conversation. It is that of the video
/// card, so no more of it is taken without asking.
const OLLAMA_WINDOW: usize = 16_384;
/// About how many models a program at home is asked at once.
const AT_ONCE: usize = 4;
/// Their own servers take the key in one place only. Those who stand between often know no other place than `Authorization`.
const MAKERS: [&str; 2] = ["api.anthropic.com", "generativelanguage.googleapis.com"];

pub struct Question<'a> {
    /// `None`: the model for answers.
    pub model: Option<&'a str>,
    pub instructions: &'a str,
    pub prompt: &'a str,
    /// Screenshots: PNG files in base64.
    pub images: &'a [String],
    pub delta: DeltaSink,
}

/// What the form learns about a service before it is connected.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// `None`: nobody at this address has a list in a format that the app knows.
    pub format: Option<Format>,
    pub address: String,
    pub models: Vec<ModelOption>,
    /// GigaChat: the kind of access that the key gives.
    pub scope: Option<String>,
}

type Listed = Option<(Format, Vec<ModelOption>)>;

#[derive(Default)]
struct State {
    connection: Connection,
    /// The models of the last list. `None`: there has been none.
    listed: Option<Vec<ModelOption>>,
    /// A question has found the key to be bad.
    refused: bool,
    /// Which of the attempts suits a model.
    fits: HashMap<String, usize>,
    /// The models that take no pictures.
    blind: HashSet<String>,
    /// The model that has just turned a picture down. If it answers without one, the picture was to blame.
    doubted: Option<String>,
    pass: Option<Pass>,
    /// What Ollama has told about a model, and the sum of the model then.
    details: HashMap<String, (String, Details)>,
}

/// A clone goes beside the others and shares with them all that is learned.
#[derive(Clone)]
pub struct Api {
    net: Net,
    /// Empty: the service needs none. An error: there was one, but it cannot be read.
    key: Result<String, String>,
    state: Arc<std::sync::Mutex<State>>,
}
impl Api {
    pub fn new(net: Net, connection: Connection, key: Result<String, String>) -> Self {
        Self { net, key, state: Arc::new(std::sync::Mutex::new(State { connection, ..State::default() })) }
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|broken| broken.into_inner())
    }
    /// With what has been learned about it since the start.
    pub fn connection(&self) -> Connection {
        self.state().connection.clone()
    }
    /// The person has changed it without another place or key.
    pub fn set(&self, connection: Connection) {
        self.state().connection = connection;
    }
    fn key(&self) -> Result<&str, Failure> {
        self.key.as_deref().map_err(|text| Failure::signed_out(text.clone()).with_code("key_unreadable"))
    }
    pub fn catalog(&self) -> Catalog {
        let state = self.state();
        let connection = &state.connection;
        let listed = state.listed.as_deref().unwrap_or_default();
        // Without a list only the chosen models are known.
        let chosen = [&connection.model, &connection.translation_model].into_iter().flatten().filter(|_| state.listed.is_none());
        let mut models: Vec<ModelOption> = Vec::new();
        for id in connection.own_models.iter().chain(chosen) {
            if !listed.iter().chain(&models).any(|known| known.id == *id) {
                models.push(ModelOption { id: id.clone(), name: id.clone(), context_window: window_of(connection, None, &Details::default()), pictures: None });
            }
        }
        models.extend_from_slice(listed);
        // GigaChat takes pictures only as files.
        for model in models.iter_mut().filter(|model| connection.format == Format::Gigachat || state.blind.contains(&model.id)) {
            model.pictures = Some(false);
        }
        let selected = connection.model.clone().filter(|id| models.iter().any(|model| model.id == *id));
        let note = self.key.clone().err();
        Catalog { models, selected, connected: note.is_none() && !state.refused, budget_confirmed: true, note, ..Catalog::default() }
    }
    pub fn select(&self, model: &str) -> Result<Catalog, Failure> {
        select_catalog(&mut self.catalog(), model)?;
        self.state().connection.model = Some(model.into());
        Ok(self.catalog())
    }

    /// Loads the list of models: it costs nothing. The list does not prove the key, many show it to anybody. So once a question
    /// has found the key to be bad, only the person has it tried again, and that is one more question.
    pub async fn refresh(&self, by_hand: bool, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Catalog, Failure> {
        check_cancel(cancel, closed)?;
        self.key()?;
        let (refused, format) = { let state = self.state(); (state.refused, state.connection.format) };
        if refused && !by_hand {
            return Err(Failure::signed_out(refusal::KEY_REFUSED));
        }
        let listed = tokio::select! {
            _ = cancelled(cancel, closed) => return Err(Failure::cancelled()),
            listed = self.list(Some(format)) => listed?,
        };
        if let Some((_, models)) = listed {
            self.state().listed = Some(models);
        }
        let catalog = self.catalog();
        if let Some(model) = catalog.selected.or(catalog.models.into_iter().next().map(|model| model.id)).filter(|_| refused) {
            self.prove(&model, cancel, closed).await?;
        }
        Ok(self.catalog())
    }
    /// The models of the service. `None`: it has no list and works without one. `known`: the format, if it is known.
    async fn list(&self, known: Option<Format>) -> Result<Listed, Failure> {
        let connection = self.connection();
        let lists = connection.service().map(|service| service.lists).filter(|lists| !lists.is_empty()).unwrap_or(connection.format.lists());
        let mut page = false;
        for path in lists {
            let path = path.replace("{}", &connection.extra);
            let url = if path.starts_with('/') { connection.url().and_then(|url| url.join(&path).ok()) } else { Url::parse(&format!("{}/{path}", connection.address)).ok() };
            let (status, body) = self.free(&url.or_unavailable(NO_ADDRESS)?, None).await?;
            let told: Option<Value> = serde_json::from_slice(&body).ok();
            let failure = if (200..300).contains(&status) {
                page |= told.is_none();
                // One at home answers any request with a good code and an error in it.
                told.as_ref().and_then(|told| refusal::inside(told, self.key().ok()?, "")).filter(|failure| failure.kind == FailureKind::SignedOut)
            } else {
                Some(refusal::read(status, &body, self.key()?, None)).filter(|failure| !works_without(status, failure))
            };
            if let Some(failure) = failure {
                return Err(failure);
            }
            if let Some((format, models)) = told.as_ref().and_then(|told| models::read(known, told)) {
                return Ok(Some((format, self.look_closer(&connection, format, &told.unwrap_or_default(), models).await)));
            }
        }
        if page { Err(Failure::unavailable(stream::NO_API).with_code("not_an_api")) } else { Ok(None) }
    }
    /// What a list does not tell: Ollama and llama.cpp have it for each model apart.
    async fn look_closer(&self, connection: &Connection, format: Format, told: &Value, models: Vec<ModelOption>) -> Vec<ModelOption> {
        let connection = &Connection { format, ..connection.clone() };
        let rows = || ["data", "models"].iter().filter_map(|name| told[*name].as_array()).flatten();
        let is_llama = format == Format::OpenaiChat && rows().any(|row| row["owned_by"] == "llamacpp");
        let ask = |model: ModelOption| {
            let sum = rows().find(|row| row["model"] == model.id.as_str()).and_then(|row| row["digest"].as_str()).unwrap_or_default().to_owned();
            async move {
                let details = match format {
                    Format::Ollama => self.ollama_details(connection, &model.id, sum).await,
                    _ if is_llama => self.llama_details(connection, &model.id).await,
                    _ => Details::default(),
                };
                let listed = model.context_window;
                (!details.wordless).then(|| ModelOption { context_window: window_of(connection, listed, &details), pictures: details.pictures.or(model.pictures), ..model })
            }
        };
        futures_util::stream::iter(models.into_iter().map(ask)).buffered(AT_ONCE).filter_map(std::future::ready).collect().await
    }
    async fn ollama_details(&self, connection: &Connection, model: &str, sum: String) -> Details {
        if let Some((_, details)) = self.state().details.get(model).filter(|(then, _)| *then == sum) {
            return details.clone();
        }
        let Ok(url) = Url::parse(&format!("{}/api/show", connection.address)) else { return Details::default() };
        let Ok((200, body)) = self.free(&url, Some(&json!({"model":model}))).await else { return Details::default() };
        let details = models::ollama_details(&serde_json::from_slice(&body).unwrap_or(Value::Null));
        self.state().details.insert(model.into(), (sum, details.clone()));
        details
    }
    /// The memory that llama.cpp was started with. It need not load a model to tell that.
    async fn llama_details(&self, connection: &Connection, model: &str) -> Details {
        let root = connection.address.strip_suffix("/v1").unwrap_or(&connection.address);
        let Ok(mut url) = Url::parse(&format!("{root}/props")) else { return Details::default() };
        url.query_pairs_mut().append_pair("model", model).append_pair("autoload", "false");
        match self.free(&url, None).await {
            Ok((200, body)) => models::llama_details(&serde_json::from_slice(&body).unwrap_or(Value::Null)),
            _ => Details::default(),
        }
    }

    pub async fn ask(&self, question: Question<'_>, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Answer, Failure> {
        let catalog = self.catalog();
        let model = match question.model {
            Some(model) if catalog.models.iter().any(|known| known.id == model) => model.to_owned(),
            Some(_) => return Err(missing_translation_model(&self.connection().name)),
            None => catalog.selected.ok_or_else(|| Failure::refused("Выбери модель"))?,
        };
        self.question(&model, &question, cancel, closed).await
    }
    /// Whether the service takes the key and knows the model. It is a question like any other, only the shortest one.
    pub async fn prove(&self, model: &str, cancel: &AtomicBool, closed: &AtomicBool) -> Result<(), Failure> {
        let question = Question { model: None, instructions: "Ответь одним словом.", prompt: "Скажи: готово.", images: &[], delta: no_delta() };
        match self.question(model, &question, cancel, closed).await {
            Err(failure) if !matches!(failure.code.as_deref(), Some(stream::CUT_CODE | stream::EMPTY_CODE)) => Err(failure),
            _ => Ok(()),
        }
    }
    async fn question(&self, model: &str, question: &Question<'_>, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Answer, Failure> {
        check_cancel(cancel, closed)?;
        self.key()?;
        let connection = self.connection();
        let whole = self.net.times.whole[usize::from(connection.near())];
        let mut ear = Ear { delta: &question.delta, started: Instant::now(), first: None };
        let result = tokio::select! {
            _ = cancelled(cancel, closed) => return Err(Failure::cancelled()),
            result = tokio::time::timeout(whole, self.attempts(&connection, model, question, &mut ear)) => result.unwrap_or_else(|_| Err(too_slow(whole))),
        };
        let mut state = self.state();
        match result {
            Ok((text, usage)) => {
                state.refused = false;
                if state.doubted.take_if(|doubted| doubted == model).is_some() && question.images.is_empty() {
                    state.blind.insert(model.into());
                }
                let total_seconds = ear.started.elapsed().as_secs_f64();
                Ok(Answer { text, model: model.into(), first_text_seconds: ear.first.unwrap_or(total_seconds), total_seconds, usage })
            }
            Err(mut failure) => {
                match failure.kind {
                    FailureKind::SignedOut => state.refused = true,
                    // The service has looked further than the key.
                    FailureKind::Refused => state.refused = false,
                    _ => {}
                }
                failure.pictures &= !question.images.is_empty();
                if failure.pictures {
                    state.doubted = (!refusal::is_about_size(&failure)).then(|| model.to_owned());
                } else if failure.kind == FailureKind::Refused {
                    state.doubted = None;
                }
                Err(failure)
            }
        }
    }
    /// Asks, and asks simpler when the service does not understand the request. What it has understood is remembered.
    async fn attempts(&self, connection: &Connection, model: &str, question: &Question<'_>, ear: &mut Ear<'_>) -> Result<(String, Value), Failure> {
        let known = self.catalog().models.into_iter().find(|known| known.id == model);
        let window = known.map_or_else(|| window_of(connection, None, &Details::default()), |known| known.context_window);
        let away = self.state().details.get(model).is_some_and(|(_, details)| details.away);
        // As much as the question leaves (`input_budget`).
        let room = window.map_or(u32::MAX, |window| u32::try_from(window / 5).unwrap_or(u32::MAX));
        let service = connection.service();
        let longest = service.and_then(|service| service.longest).or((connection.format == Format::Anthropic).then_some(anthropic::LONGEST));
        let folder = (connection.service == "yandex" && !model.starts_with("gpt://")).then(|| format!("gpt://{}/{model}", connection.extra));
        let ask = Ask {
            model: folder.as_deref().unwrap_or(model),
            instructions: question.instructions,
            prompt: question.prompt,
            images: question.images,
            window: window.filter(|_| connection.format == Format::Ollama && !away && !in_cloud(connection)),
            longest: longest.map(|longest| longest.min(room)),
            usage: service.is_none_or(|service| service.usage),
            plain: false,
        };
        let first = self.state().fits.get(model).copied().unwrap_or(0);
        let mut refused: Option<Failure> = None;
        for number in first.. {
            let Some((path, body)) = attempt(connection, &ask, number) else { break };
            let url = Url::parse(&format!("{}{path}", connection.address)).or_unavailable(NO_ADDRESS)?;
            match self.exchange(connection, model, &url, &body, ear).await {
                Err(failure) if failure.simpler && !(failure.pictures && !ask.images.is_empty()) => {
                    refused.get_or_insert(failure);
                }
                Err(failure) => return Err(failure),
                Ok(answer) => {
                    self.state().fits.insert(model.into(), number);
                    return Ok(answer);
                }
            }
        }
        Err(refused.unwrap_or_else(|| Failure::unavailable(NO_ADDRESS)))
    }
    /// One request and the answer to it.
    async fn exchange(&self, connection: &Connection, model: &str, url: &Url, body: &Value, ear: &mut Ear<'_>) -> Result<(String, Value), Failure> {
        let near = connection.near();
        let silence = self.net.times.silence[usize::from(near)];
        let response = tokio::time::timeout(silence, self.send(url, Some(body))).await.unwrap_or_else(|_| Err(silent(near)))?;
        let status = response.status();
        if !status.is_success() {
            return Err(refusal::read(status.as_u16(), &self.net.refusal(response, near).await, self.key()?, Some(model)));
        }
        let kind = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        let at_once = kind.starts_with("application/json");
        let mut held = Vec::new();
        let mut reader = Reader::new(connection.format, self.key()?, model);
        let mut pieces = response.bytes_stream();
        while !reader.closed() {
            // Google calls every piece the last one: only the end of the stream is the end.
            let over = reader.finished() && connection.format != Format::GoogleGenerate;
            let piece = match tokio::time::timeout(if over { self.net.times.count } else { silence }, pieces.next()).await {
                Ok(Some(Ok(piece))) => piece,
                Ok(None) => break,
                _ if reader.finished() => break,
                Ok(Some(Err(_))) => return Err(Failure::unavailable(stream::BROKEN).with_code("broken")),
                Err(_) => return Err(silent(near)),
            };
            if at_once {
                held.extend_from_slice(&piece);
                if held.len() > net::LONGEST_LIST {
                    return Err(Failure::refused("Ответ модели превысил допустимый размер"));
                }
                continue;
            }
            let mut words = Vec::new();
            let pushed = reader.push(&piece, &mut words);
            ear.hear(words);
            if !reader.finished() {
                pushed?;
            } else if pushed.is_err() {
                break;
            }
        }
        if at_once {
            if let Ok(answer) = serde_json::from_slice(&held) {
                let (text, usage) = reader.whole(&answer)?;
                ear.hear(vec![text.clone()]);
                return Ok((text, usage));
            }
            // The words of a stream under the name of something else.
            held.push(b'\n');
        }
        let mut words = Vec::new();
        let ended = reader.push(&held, &mut words).and_then(|()| reader.end(&mut words));
        ear.hear(words);
        if !reader.finished() {
            ended?;
        }
        reader.finish()
    }

    /// The code and the body of the answer to a question that costs nothing.
    async fn free(&self, url: &Url, body: Option<&Value>) -> Result<(u16, Vec<u8>), Failure> {
        self.net.read(address::near(url), self.send(url, body)).await
    }
    /// Sends a request and waits for the beginning of the answer.
    async fn send(&self, url: &Url, body: Option<&Value>) -> Result<reqwest::Response, Failure> {
        let connection = self.connection();
        loop {
            let (pass, fresh) = self.pass(&connection).await?;
            let client = self.net.client(url);
            let request = body.map_or_else(|| client.get(url.clone()), |body| client.post(url.clone()).json(body));
            let request = sign(request, &connection, pass.as_deref().unwrap_or(self.key()?))?;
            let response = request.send().await.map_err(|error| lost(&error, address::near(url)))?;
            if pass.is_none() || response.status() != reqwest::StatusCode::UNAUTHORIZED {
                return Ok(response);
            }
            // GigaChat has taken the pass back before its time.
            self.state().pass = None;
            if fresh {
                return Ok(response);
            }
        }
    }
    /// The pass of GigaChat and whether it has only now been given. The others take the key itself.
    async fn pass(&self, connection: &Connection) -> Result<(Option<String>, bool), Failure> {
        if connection.format != Format::Gigachat {
            return Ok((None, false));
        }
        if let Some(pass) = self.state().pass.as_ref().filter(|pass| pass.is_good()) {
            return Ok((Some(pass.token.clone()), false));
        }
        let pass = gigachat::enter(&self.net, self.key()?, self.connection().scope.as_deref()).await?;
        let mut state = self.state();
        state.connection.scope = Some(pass.scope.clone());
        let token = state.pass.insert(pass).token.clone();
        Ok((Some(token), true))
    }
}

const NO_ADDRESS: &str = "Адрес подключения написан с ошибкой";

/// Passes the words on as they come.
struct Ear<'a> {
    delta: &'a DeltaSink,
    started: Instant,
    /// When the first of them came, in seconds.
    first: Option<f64>,
}
impl Ear<'_> {
    fn hear(&mut self, words: Vec<String>) {
        for text in words {
            self.first.get_or_insert(self.started.elapsed().as_secs_f64());
            (self.delta)(text);
        }
    }
}

/// The request of this number: first with the words to think less, then without them, and the last has nothing that a server
/// might not know.
fn attempt(connection: &Connection, ask: &Ask, number: usize) -> Option<(String, Value)> {
    let calm = connection.service().map(|service| service.calm).filter(|calm| !calm.is_empty()).unwrap_or(connection.format.calm());
    let (path, mut body) = connection.format.call(ask);
    match number.checked_sub(calm.len()) {
        None => body.as_object_mut()?.extend(serde_json::from_str::<serde_json::Map<_, _>>(calm[number]).ok()?),
        Some(0) => {}
        Some(1) => {
            let (_, plain) = connection.format.call(&Ask { plain: true, ..*ask });
            if plain == body {
                return None;
            }
            body = plain;
        }
        Some(_) => return None,
    }
    Some((path, body))
}

/// The memory of a model: what the person said, then the model itself or the list, then what is usual for the service.
fn window_of(connection: &Connection, listed: Option<usize>, details: &Details) -> Option<usize> {
    if connection.format == Format::Ollama && !details.away && !in_cloud(connection) {
        let window = connection.window.or(details.own_window).unwrap_or(OLLAMA_WINDOW);
        return Some(window.min(details.window.unwrap_or(usize::MAX)));
    }
    connection.window.or(details.window).or(listed).or(connection.service().and_then(|service| service.window))
}
/// The cloud of Ollama has as much memory as a model takes, and it is not asked for it.
fn in_cloud(connection: &Connection) -> bool {
    connection.service == "ollamacloud" || connection.url().is_some_and(|url| url.host_str() == Some("ollama.com"))
}

/// Whether the service only has no list for this key.
fn works_without(status: u16, failure: &Failure) -> bool {
    match status {
        _ if failure.kind == FailureKind::SignedOut => false,
        402 | 408 | 425 | 429 => false,
        // A key of OpenAI may be good for questions alone.
        403 => failure.said.as_deref().is_some_and(|said| said.contains("scope")),
        status => (400..500).contains(&status),
    }
}

/// Everything that the service wants to know about who asks. `key`: for GigaChat its pass.
fn sign(request: reqwest::RequestBuilder, connection: &Connection, key: &str) -> Result<reqwest::RequestBuilder, Failure> {
    let request = match connection.format {
        // The first version, which everybody knows who speaks this format.
        Format::Anthropic => request.header("anthropic-version", "2023-06-01"),
        Format::GoogleInteractions => request.header("api-revision", "2026-05-20"),
        _ => request,
    };
    let yandex = connection.service == "yandex";
    // The documents name the folder by the first for a question and by the second for the list.
    let request = if yandex { request.header("openai-project", &connection.extra).header("x-project", &connection.extra) } else { request };
    if key.is_empty() {
        return Ok(request);
    }
    let own = match connection.format {
        _ if connection.service == "azure" => Some("api-key"),
        Format::Anthropic => Some("x-api-key"),
        Format::GoogleInteractions | Format::GoogleGenerate => Some("x-goog-api-key"),
        _ => None,
    };
    let between = connection.service().is_none() && connection.url().is_some_and(|url| !url.host_str().is_some_and(|host| MAKERS.contains(&host)));
    let request = if let Some(own) = own { request.header(own, secret(key)?) } else { request };
    if own.is_some() && !between {
        return Ok(request);
    }
    Ok(request.header("authorization", secret(&format!("{} {key}", if yandex { "Api-Key" } else { "Bearer" }))?))
}

/// The models at an address, before it is connected. `format`: the one the person has chosen or the end of the address has told.
/// Without it the answers tell. Nothing here costs money.
pub async fn look_up(net: &Net, draft: &Connection, format: Option<Format>, key: &str, cancel: &AtomicBool, closed: &AtomicBool) -> Result<Found, Failure> {
    check_cancel(cancel, closed)?;
    let places = if draft.service().is_some() { vec![(draft.format, draft.address.clone())] } else { places(format, &draft.address) };
    let look = |(asked, address): &(Format, String)| {
        let api = Api::new(net.clone(), Connection { format: *asked, address: address.clone(), ..draft.clone() }, Ok(key.into()));
        let known = format.or(draft.service().map(|service| service.format));
        async move { (api.list(known).await, api.connection().scope) }
    };
    let told = tokio::select! {
        _ = cancelled(cancel, closed) => return Err(Failure::cancelled()),
        told = join_all(places.iter().map(look)) => told,
    };
    let (mut without, mut scope_of) = (Vec::new(), None);
    for ((asked, address), (listed, scope)) in places.iter().zip(told) {
        scope_of = scope_of.or(scope);
        match listed {
            // llama.cpp has a list for the programs that look for Ollama. It is Ollama only by a list like that of Ollama.
            Ok(Some((format, models))) if format == *asked || *asked == Format::OpenaiChat => {
                return Ok(Found { format: Some(format), address: root_of(format, address).into(), models, scope: scope_of });
            }
            Ok(_) => without.push(Ok(())),
            Err(failure) => without.push(Err(failure)),
        }
    }
    // Among several places one tells more than another: that the key is wrong, that the service is closed, that there is no list.
    let weight = |told: &Result<(), Failure>| match told {
        Err(failure) if failure.kind == FailureKind::SignedOut => 0,
        Err(failure) if failure.kind != FailureKind::Unavailable && failure.text != refusal::MOVED => 1,
        Ok(()) => 2,
        Err(_) => 3,
    };
    without.into_iter().min_by_key(weight).unwrap_or(Ok(()))?;
    let address = places.first().filter(|_| format.is_some() || draft.service().is_some()).map_or(&draft.address, |(_, address)| address);
    Ok(Found { format: format.or(draft.service().map(|service| service.format)), address: address.clone(), models: vec![], scope: scope_of })
}
/// Where a list may be: in which format to ask for it and what the address is then.
fn places(format: Option<Format>, base: &str) -> Vec<(Format, String)> {
    let has_version = base.rsplit('/').next().and_then(|last| last.strip_prefix('v')).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    let at = |format: Format, version: &str| {
        let bare = (format, root_of(format, base).to_owned());
        let full = (!version.is_empty() && !has_version).then(|| (format, format!("{base}/{version}")));
        std::iter::once(bare).chain(full)
    };
    let of = |format: Format| match format {
        Format::Anthropic | Format::Ollama | Format::Cohere => at(format, ""),
        Format::GoogleInteractions | Format::GoogleGenerate => at(format, "v1beta"),
        Format::OpenaiChat | Format::OpenaiResponses | Format::Gigachat => at(format, "v1"),
    };
    match format {
        Some(format) => of(format).collect(),
        // Ollama speaks the format of OpenAI too, but there nobody can tell it how much memory to take. So it comes first.
        None => [Format::Ollama, Format::OpenaiChat, Format::Anthropic, Format::GoogleGenerate].into_iter().flat_map(of).collect(),
    }
}
/// The address of a format that has the version, or what Ollama has in its place, in the path of every request.
fn root_of(format: Format, address: &str) -> &str {
    let ends: &[&str] = match format {
        Format::Anthropic | Format::Cohere => &["/v1", "/v2"],
        Format::Ollama => &["/v1", "/api"],
        _ => &[],
    };
    ends.iter().find_map(|end| address.strip_suffix(end)).unwrap_or(address)
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
