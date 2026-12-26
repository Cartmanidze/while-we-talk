//! What goes to a service and what comes back, against a server that stands in for any of them.

use super::fake_api::{Asked, FakeApi, Reply};
use super::*;
use std::sync::atomic::AtomicUsize;

const FORMATS: [Format; 8] = [
    Format::OpenaiChat, Format::OpenaiResponses, Format::Anthropic, Format::GoogleInteractions, Format::GoogleGenerate, Format::Ollama, Format::Cohere,
    Format::Gigachat,
];
/// Short, so that the tests do not wait. A slow answer goes on for longer than the silence that would end it.
const QUICK: Times = Times {
    silence: [Duration::from_millis(500); 2],
    whole: [Duration::from_millis(1500); 2],
    check: Duration::from_secs(5),
    count: Duration::from_millis(100),
};

fn connection(service: &str, format: Format, address: &str) -> Connection {
    Connection { id: 1, service: service.into(), name: "Проба".into(), format, address: address.into(), model: Some("m".into()), own_models: vec!["m".into()], ..Connection::default() }
}
fn api(connection: Connection) -> Api {
    Api::new(Net::of(QUICK, ""), connection, Ok("key-1".into()))
}
fn no() -> AtomicBool {
    AtomicBool::new(false)
}
async fn asked_with(api: &Api, images: &[String], delta: DeltaSink) -> Result<Answer, Failure> {
    api.ask(Question { model: None, instructions: "Отвечай.", prompt: "Вопрос", images, delta }, &no(), &no()).await
}
async fn ask(api: &Api) -> Result<Answer, Failure> {
    asked_with(api, &[], no_delta()).await
}
async fn check(api: &Api, by_hand: bool) -> Result<Catalog, Failure> {
    api.refresh(by_hand, &no(), &no()).await
}
fn events(events: &[Value]) -> String {
    events.iter().map(|event| format!("data: {event}\n\n")).collect()
}
fn chat(text: &str) -> Value {
    json!({"choices":[{"delta":{"content":text}}]})
}
fn chat_end() -> Value {
    json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
}
/// A whole answer in the words of a format.
fn answer(format: Format, text: &str) -> Reply {
    Reply::stream(match format {
        Format::OpenaiChat | Format::Gigachat => events(&[chat(text), chat_end()]) + "data: [DONE]\n\n",
        Format::OpenaiResponses => {
            events(&[json!({"type":"response.output_text.delta","delta":text}), json!({"type":"response.completed","response":{"status":"completed"}})])
        }
        Format::Anthropic => events(&[
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":text}}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
            json!({"type":"message_stop"}),
        ]),
        Format::GoogleInteractions => events(&[
            json!({"event_type":"step.delta","delta":{"type":"text","text":text}}),
            json!({"event_type":"interaction.completed","interaction":{"status":"completed"}}),
        ]),
        Format::GoogleGenerate => events(&[json!({"candidates":[{"content":{"parts":[{"text":text}]},"finishReason":"STOP"}]})]),
        Format::Ollama => format!("{}\n", json!({"message":{"content":text},"done":true,"done_reason":"stop"})),
        Format::Cohere => events(&[
            json!({"type":"content-delta","delta":{"message":{"content":{"text":text}}}}),
            json!({"type":"message-end","delta":{"finish_reason":"COMPLETE"}}),
        ]),
    })
}
fn refused(status: u16, words: &str) -> Reply {
    Reply::json(status, json!({"error":{"message":words}}))
}
fn list(ids: &[&str]) -> Reply {
    Reply::json(200, json!({"object":"list","data":ids.iter().map(|id| json!({"id":id,"object":"model"})).collect::<Vec<_>>()}))
}

#[tokio::test]
async fn a_question_goes_with_its_key_to_its_address_only() {
    const BEARER: &str = "Bearer key-1";
    // `authorization`, `x-api-key`, `x-goog-api-key`, `api-key`.
    let cases = [
        ("deepseek", Format::OpenaiChat, "/base/chat/completions", [BEARER, "", "", ""]),
        ("openai", Format::OpenaiResponses, "/base/responses", [BEARER, "", "", ""]),
        ("anthropic", Format::Anthropic, "/base/v1/messages", ["", "key-1", "", ""]),
        // Those who stand between take the key in either place.
        (services::CUSTOM, Format::Anthropic, "/base/v1/messages", [BEARER, "key-1", "", ""]),
        ("gemini", Format::GoogleInteractions, "/base/interactions?alt=sse", ["", "", "key-1", ""]),
        (services::CUSTOM, Format::GoogleGenerate, "/base/models/m:streamGenerateContent?alt=sse", [BEARER, "", "key-1", ""]),
        ("ollamacloud", Format::Ollama, "/base/api/chat", [BEARER, "", "", ""]),
        ("cohere", Format::Cohere, "/base/v2/chat", [BEARER, "", "", ""]),
        ("azure", Format::OpenaiChat, "/base/chat/completions", ["", "", "", "key-1"]),
        ("yandex", Format::OpenaiChat, "/base/chat/completions", ["Api-Key key-1", "", "", ""]),
    ];
    let key_of = |asked: &Asked| ["authorization", "x-api-key", "x-goog-api-key", "api-key"].map(|name| asked.header(name).to_owned());
    for (service, format, target, keys) in cases {
        let fake = FakeApi::start(move |_| answer(format, "Да")).await;
        let connection = Connection { extra: "b1gfolder".into(), ..connection(service, format, &format!("{}/base", fake.address)) };
        let answer = ask(&api(connection.clone())).await.unwrap_or_else(|failure| panic!("{service}: {failure}"));
        assert_eq!((answer.text.as_str(), answer.model.as_str()), ("Да", "m"), "{service}");
        let asked = fake.asked();
        assert_eq!(asked.len(), 1, "{service}");
        assert_eq!((asked[0].method.as_str(), asked[0].target.as_str()), ("POST", target), "{service}");
        assert_eq!(key_of(&asked[0]), keys, "{service}");
        assert_eq!(asked[0].header("anthropic-version"), if format == Format::Anthropic { "2023-06-01" } else { "" });
        assert_eq!(asked[0].header("api-revision"), if format == Format::GoogleInteractions { "2026-05-20" } else { "" });
        if service == "yandex" {
            assert_eq!(asked[0].body["model"], "gpt://b1gfolder/m");
            assert_eq!((asked[0].header("x-project"), asked[0].header("openai-project")), ("b1gfolder", "b1gfolder"));
        }
        // A model on this computer needs no key, and none is made up.
        let free = Api::new(Net::of(QUICK, ""), connection, Ok(String::new()));
        ask(&free).await.unwrap();
        assert_eq!(key_of(&fake.asked()[1]), [""; 4], "{service}");
    }
    // The full name of a model of Yandex has its folder already.
    let fake = FakeApi::start(|_| answer(Format::OpenaiChat, "Да")).await;
    let full = Connection { extra: "b1gfolder".into(), model: Some("gpt://b1gother/m".into()), own_models: vec![], ..connection("yandex", Format::OpenaiChat, &fake.address) };
    ask(&api(full)).await.unwrap();
    assert_eq!(fake.asked()[0].body["model"], "gpt://b1gother/m");
    // The makers of a format take the key in one place even when the person wrote their address by hand.
    let signed = |address: &str, format: Format| {
        let request = sign(reqwest::Client::new().get(address), &connection(services::CUSTOM, format, address), "key-1").unwrap().build().unwrap();
        request.headers().contains_key("authorization")
    };
    assert!(!signed("https://api.anthropic.com", Format::Anthropic) && !signed("https://generativelanguage.googleapis.com/v1beta", Format::GoogleGenerate));
    assert!(signed("https://between.example", Format::Anthropic) && signed("https://api.openai.com/v1", Format::OpenaiChat));
    // Nobody is followed to another address: neither with a question nor with a check.
    let other = FakeApi::start(|_| answer(Format::OpenaiChat, "Да")).await;
    let to = format!("{}/chat/completions", other.address);
    let fake = FakeApi::start(move |_| Reply::moved(&to)).await;
    let api = api(connection("deepseek", Format::OpenaiChat, &fake.address));
    let failure = ask(&api).await.err().unwrap();
    assert_eq!((failure.kind, failure.code.as_deref()), (FailureKind::Refused, Some("307")));
    assert_eq!(check(&api, false).await.unwrap_err().kind, FailureKind::Unsuitable);
    assert!(other.asked().is_empty());
}

#[tokio::test]
async fn a_request_to_think_less_is_dropped_for_a_model_that_refuses_it() {
    // It asks MiniMax to think less in three ways, one after another.
    let fake = FakeApi::start(|asked| match (asked.body.get("thinking"), asked.body.get("reasoning_effort")) {
        (Some(_), Some(_)) => refused(400, "первый отказ"),
        (None, Some(_)) => refused(422, "второй отказ"),
        (Some(_), None) => refused(400, "третий отказ"),
        (None, None) => answer(Format::OpenaiChat, "Да"),
    })
    .await;
    let minimax = api(connection("minimax", Format::OpenaiChat, &fake.address));
    assert_eq!(ask(&minimax).await.unwrap().text, "Да");
    let tried: Vec<_> = fake.asked().iter().map(|asked| (asked.body["thinking"].clone(), asked.body["reasoning_effort"].clone())).collect();
    let off = json!({"type":"disabled"});
    assert_eq!(tried, [(off.clone(), json!("low")), (Value::Null, json!("low")), (off, Value::Null), (Value::Null, Value::Null)]);
    // It is remembered, for the copies of the client too.
    assert_eq!(ask(&minimax.clone()).await.unwrap().text, "Да");
    assert_eq!(fake.asked().len(), 5);
    assert_eq!(fake.asked()[4].body, json!({"model":"m","stream":true,"stream_options":{"include_usage":true},"messages":[
        {"role":"system","content":"Отвечай."},{"role":"user","content":"Вопрос"}]}));

    // The last to go is a request with nothing that a server might not know.
    let fake = FakeApi::start(|asked| if asked.body["messages"][0]["role"] == "system" { refused(400, "нет такой роли") } else { answer(Format::OpenaiChat, "Да") }).await;
    let strict = api(connection(services::CUSTOM, Format::OpenaiChat, &fake.address));
    assert_eq!(ask(&strict).await.unwrap().text, "Да");
    assert_eq!(fake.asked().len(), 3);

    // Where the simplest request is the one before it, it does not go twice.
    let fake = FakeApi::start(|_| refused(422, "no")).await;
    ask(&api(connection("ollama", Format::Ollama, &fake.address))).await.err().unwrap();
    assert_eq!(fake.asked().iter().map(|asked| asked.body["think"].clone()).collect::<Vec<_>>(), [json!(false), Value::Null]);
    // A service with no words of its own for that has those of its format. Mistral does not know the request for a count.
    let fake = FakeApi::start(|asked| answer(if asked.target == "/v2/chat" { Format::Cohere } else { Format::OpenaiChat }, "Да")).await;
    ask(&api(connection("cohere", Format::Cohere, &fake.address))).await.unwrap();
    ask(&api(connection("mistral", Format::OpenaiChat, &fake.address))).await.unwrap();
    let asked = fake.asked();
    assert_eq!((&asked[0].body["thinking"]["type"], asked[1].body.get("stream_options")), (&json!("disabled"), None));

    // A long request is not made simpler, and nothing is learned from it.
    let long = Arc::new(AtomicBool::new(true));
    let is_long = long.clone();
    let fake = FakeApi::start(move |_| if is_long.load(Ordering::SeqCst) { refused(400, "maximum context length is 10 tokens") } else { answer(Format::OpenaiChat, "Да") }).await;
    let short = api(connection("deepseek", Format::OpenaiChat, &fake.address));
    assert!(ask(&short).await.err().unwrap().is_too_long());
    assert_eq!(fake.asked().len(), 1);
    long.store(false, Ordering::SeqCst);
    ask(&short).await.unwrap();
    assert_eq!(fake.asked()[1].body["thinking"], json!({"type":"disabled"}));

    // Whoever refuses everything is quoted by the first refusal, and the next question begins anew.
    let count = AtomicUsize::new(0);
    let fake = FakeApi::start(move |_| refused(400, &format!("отказ {}", count.fetch_add(1, Ordering::SeqCst)))).await;
    let stubborn = api(connection("deepseek", Format::OpenaiChat, &fake.address));
    let failure = ask(&stubborn).await.err().unwrap();
    assert_eq!((failure.kind, failure.said.as_deref()), (FailureKind::Refused, Some("отказ 0")));
    assert_eq!(fake.asked().len(), 3);
    assert_eq!(ask(&stubborn).await.err().unwrap().said.as_deref(), Some("отказ 3"));
    assert!(fake.asked()[3].body["thinking"].is_object());
}

#[tokio::test]
async fn a_refusal_in_the_middle_of_an_answer_is_not_asked_again() {
    let fake = FakeApi::start(|_| Reply::stream(events(&[chat("Начало"), json!({"error":{"code":400,"message":"bad"}})]))).await;
    let failure = ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.err().unwrap();
    assert_eq!((failure.kind, failure.said.as_deref()), (FailureKind::Refused, Some("bad")));
    assert_eq!(fake.asked().len(), 1, "the words have been shown already");
    // Before the first word it is the same as a refusal by the code.
    let fake = FakeApi::start(|asked| {
        if asked.body["thinking"].is_object() { Reply::stream(events(&[json!({"error":{"code":400,"message":"bad"}})])) } else { answer(Format::OpenaiChat, "Да") }
    })
    .await;
    assert_eq!(ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.unwrap().text, "Да");
    assert_eq!(fake.asked().len(), 2);
}

#[tokio::test]
async fn a_model_that_takes_no_pictures_is_remembered() {
    const BLIND: (u16, &str) = (400, "This model does not support image input");
    let images = ["UE5H".to_owned()];
    // What the service says to a picture, then to questions without one, one after another. The last one is an answer.
    for (told, then, takes) in [
        (BLIND, vec![], Some(false)),
        // Without the picture it refuses all the same.
        (BLIND, vec![(409, "No")], None),
        (BLIND, vec![(503, "")], Some(false)),
        // A picture that is only too large says nothing about the model.
        ((400, "image exceeds 5 MB maximum"), vec![], None),
        ((413, "Request Entity Too Large"), vec![], None),
    ] {
        let (count, more) = (AtomicUsize::new(0), then.clone());
        let fake = FakeApi::start(move |asked| match &asked.body["messages"][1]["content"] {
            Value::String(_) => more.get(count.fetch_add(1, Ordering::SeqCst)).map_or_else(|| answer(Format::OpenaiChat, "Да"), |(status, words)| refused(*status, words)),
            _ => refused(told.0, told.1),
        })
        .await;
        let api = api(connection("deepseek", Format::OpenaiChat, &fake.address));
        let pictures = || api.catalog().models[0].pictures;
        assert!(asked_with(&api, &images, no_delta()).await.err().unwrap().pictures, "{told:?}");
        assert_eq!((fake.asked().len(), pictures()), (1, None), "the app asks again without the pictures, and says so");
        for _ in &then {
            assert_eq!((ask(&api).await.err().unwrap().pictures, pictures()), (false, None));
        }
        ask(&api).await.unwrap();
        assert_eq!(pictures(), takes, "{told:?} {then:?}");
    }
    // The name of the model in the words of the service is no refusal of pictures: they go on with the simpler request.
    for under_a_good_code in [false, true] {
        let fake = FakeApi::start(move |asked| {
            let told = json!({"error":{"code":400,"message":"Model grok-2-vision does not support parameter reasoning_effort."}});
            match asked.body.get("reasoning_effort") {
                None => answer(Format::OpenaiChat, "Да"),
                Some(_) if under_a_good_code => Reply::stream(events(&[told])),
                Some(_) => Reply::json(400, told),
            }
        })
        .await;
        let named = Connection { model: Some("grok-2-vision".into()), own_models: vec!["grok-2-vision".into()], ..connection(services::CUSTOM, Format::OpenaiChat, &fake.address) };
        asked_with(&api(named), &images, no_delta()).await.unwrap();
        assert_eq!(fake.asked().iter().map(|asked| asked.body.to_string().contains(&images[0])).collect::<Vec<_>>(), [true, true], "{under_a_good_code}");
    }
    // One refusal proves nothing: neither when another model answers after it nor when this one takes a picture then.
    let first = AtomicBool::new(true);
    let fake = FakeApi::start(move |asked| match &asked.body["messages"][1]["content"] {
        Value::Array(_) if first.swap(false, Ordering::SeqCst) => refused(BLIND.0, BLIND.1),
        _ => answer(Format::OpenaiChat, "Да"),
    })
    .await;
    let two = api(Connection { own_models: vec!["m".into(), "other".into()], ..connection("deepseek", Format::OpenaiChat, &fake.address) });
    let pictures = || two.catalog().models.iter().map(|model| model.pictures).collect::<Vec<_>>();
    assert!(asked_with(&two, &images, no_delta()).await.err().unwrap().pictures);
    two.select("other").unwrap();
    ask(&two).await.unwrap();
    assert_eq!(pictures(), [None, None], "it was not the one that refused");
    two.select("m").unwrap();
    asked_with(&two, &images, no_delta()).await.unwrap();
    assert_eq!(pictures(), [None, None], "it has just taken a picture");
    // Without pictures in the request they are not to blame.
    let fake = FakeApi::start(|_| refused(BLIND.0, BLIND.1)).await;
    let known = api(connection("deepseek", Format::OpenaiChat, &fake.address));
    assert!(!ask(&known).await.err().unwrap().pictures);
    // GigaChat takes them only as files, and the app sends none.
    assert_eq!(api(connection("gigachat", Format::Gigachat, &fake.address)).catalog().models[0].pictures, Some(false));
}

#[tokio::test]
async fn silence_ends_a_request_and_a_slow_answer_does_not() {
    let piece = |event: Value| events(&[event]);
    let slow = async {
        let pieces = (0..4).map(|n| piece(chat(&n.to_string()))).chain([piece(chat_end()) + "data: [DONE]\n\n"]).collect::<Vec<_>>();
        let fake = FakeApi::start(move |_| Reply::slowly(200, pieces.clone())).await;
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let words = heard.clone();
        let slow = asked_with(&api(connection("deepseek", Format::OpenaiChat, &fake.address)), &[], Arc::new(move |text| words.lock().unwrap().push(text))).await.unwrap();
        assert_eq!(slow.text, "0123");
        assert_eq!(*heard.lock().unwrap(), ["0", "1", "2", "3"], "the words are shown as they come");
        assert!(slow.first_text_seconds < 0.7 && slow.total_seconds > 0.9, "{} {}", slow.first_text_seconds, slow.total_seconds);
    };
    let silent = async {
        let fake = FakeApi::start(|_| Reply::stream(events(&[chat("Начало")])).then_silent()).await;
        let started = Instant::now();
        let failure = ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.err().unwrap();
        assert_eq!((failure.kind, failure.code.as_deref()), (FailureKind::Unavailable, Some("silence")));
        assert!((400..1200).contains(&started.elapsed().as_millis()), "{:?}", started.elapsed());
    };
    let endless = async {
        let pieces: Vec<_> = (0..12).map(|_| piece(chat("и"))).collect();
        let fake = FakeApi::start(move |_| Reply::slowly(200, pieces.clone())).await;
        let failure = ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.err().unwrap();
        assert_eq!((failure.kind, failure.code.as_deref()), (FailureKind::Unavailable, Some("too_slow")));
    };
    // Whoever has said that the answer is whole may count its tokens, but not for long.
    let uncounted = async {
        let fake = FakeApi::start(|_| Reply::stream(events(&[chat("Да"), chat_end()])).then_silent()).await;
        let started = Instant::now();
        assert_eq!(ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.unwrap().text, "Да");
        assert!(started.elapsed().as_millis() < 450, "{:?}", started.elapsed());
    };
    let counted = async {
        let usage = json!({"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":1}});
        let pieces = vec![piece(chat("Да")) + &piece(chat_end()), piece(usage)];
        let fake = FakeApi::start(move |_| Reply::slowly(40, pieces.clone())).await;
        assert_eq!(ask(&api(connection("deepseek", Format::OpenaiChat, &fake.address))).await.unwrap().usage, json!({"input_tokens":7,"output_tokens":1}));
    };
    // Google calls every piece the last one.
    let google = async {
        let said = |text: &str| piece(json!({"candidates":[{"content":{"parts":[{"text":text}]},"finishReason":"STOP"}]}));
        let pieces = vec![said("Да"), said(", конечно")];
        let fake = FakeApi::start(move |_| Reply::slowly(250, pieces.clone())).await;
        assert_eq!(ask(&api(connection(services::CUSTOM, Format::GoogleGenerate, &fake.address))).await.unwrap().text, "Да, конечно");
    };
    tokio::join!(slow, silent, endless, uncounted, counted, google);
}

#[tokio::test]
async fn a_cancelled_request_ends_at_once_and_its_connection_too() {
    let fake = FakeApi::start(|asked| if asked.method == "GET" { list(&[]) } else { Reply::stream(events(&[chat("Начало")])).then_silent() }).await;
    let api = api(connection("deepseek", Format::OpenaiChat, &fake.address));
    for by_app in [false, true] {
        let (cancel, closed) = (no(), no());
        let stop = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if by_app { &closed } else { &cancel }.store(true, Ordering::SeqCst);
            Instant::now()
        };
        let question = Question { model: None, instructions: "", prompt: "Вопрос", images: &[], delta: no_delta() };
        let (stopped, result) = tokio::join!(stop, api.ask(question, &cancel, &closed));
        assert_eq!(result.err().unwrap().kind, FailureKind::Cancelled);
        assert!(stopped.elapsed().as_millis() < 100, "{:?}", stopped.elapsed());
        assert_eq!(api.refresh(true, &cancel, &closed).await.unwrap_err().kind, FailureKind::Cancelled);
    }
    for _ in 0..50 {
        if fake.hung_up() == 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the service would go on writing for money");
}

#[tokio::test]
async fn every_word_of_an_answer_is_shown() {
    let shown = Arc::new(std::sync::Mutex::new(String::new()));
    let show = shown.clone();
    let delta: DeltaSink = Arc::new(move |text| show.lock().unwrap().push_str(&text));
    let after = |tail: &str| Reply::stream(events(&[chat("Да"), chat_end()]) + tail);
    for (reply, text) in [
        // It may have been the beginning of the thoughts of the model.
        (answer(Format::OpenaiChat, "<t"), "<t"),
        // What goes wrong after the last word does not spoil the answer.
        (after(&events(&[json!({"error":{"code":500,"message":"no count"}})])), "Да"),
        (after("data: {broken\n\n"), "Да"),
    ] {
        shown.lock().unwrap().clear();
        let fake = FakeApi::start(move |_| reply.clone()).await;
        let answer = asked_with(&api(connection("deepseek", Format::OpenaiChat, &fake.address)), &[], delta.clone()).await.unwrap();
        assert_eq!((answer.text.as_str(), shown.lock().unwrap().as_str(), fake.asked().len()), (text, text, 1));
    }
}

#[tokio::test]
async fn a_service_that_answers_at_once_is_read_too() {
    let whole = json!({"choices":[{"message":{"content":"Да"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":1}});
    let google = json!([{"candidates":[{"content":{"parts":[{"text":"Да"}]}}]}, {"candidates":[{"content":{"parts":[{"text":", да"}]},"finishReason":"STOP"}]}]);
    let cases = [
        (Format::OpenaiChat, serde_json::to_string_pretty(&whole).unwrap(), "Да"),
        // The words of a stream under the name of something else.
        (Format::OpenaiChat, events(&[chat("Да"), chat_end()]), "Да"),
        (Format::Ollama, format!("{}\n{}\n", json!({"message":{"content":"Д"},"done":false}), json!({"message":{"content":"а"},"done":true})), "Да"),
        (Format::GoogleGenerate, google.to_string(), "Да, да"),
    ];
    for (format, body, text) in cases {
        let fake = FakeApi::start(move |_| Reply::new(200, "application/json; charset=utf-8", body.clone())).await;
        let heard = Arc::new(std::sync::Mutex::new(String::new()));
        let words = heard.clone();
        let answer = asked_with(&api(connection(services::CUSTOM, format, &fake.address)), &[], Arc::new(move |text| words.lock().unwrap().push_str(&text))).await;
        let answer = answer.unwrap_or_else(|failure| panic!("{format:?}: {failure}"));
        assert_eq!((answer.text.as_str(), heard.lock().unwrap().as_str()), (text, text), "{format:?}");
    }
}

#[tokio::test]
async fn a_page_in_place_of_an_api_is_named() {
    let short = "<!DOCTYPE html>\n<html><body>Войдите в сеть гостиницы</body></html>";
    // Lines of a style and of a script look like the events of a stream.
    let long = "<!DOCTYPE html>\n<style>\nbody\n{\n  margin: 0;\n}\n\n</style>\n<script>\nsend({\n  data: {\n    a: 1\n  }\n\n})\n</script>\n";
    for (kind, page) in [("text/html", short), ("application/json", short), ("text/html", long), ("application/json", long)] {
        let fake = FakeApi::start(move |_| Reply::new(200, kind, page)).await;
        let api = api(connection("deepseek", Format::OpenaiChat, &fake.address));
        for failure in [ask(&api).await.err().unwrap(), check(&api, false).await.unwrap_err()] {
            assert_eq!((failure.kind, failure.text.as_str(), failure.said), (FailureKind::Unavailable, stream::NO_API, None), "{kind}");
        }
    }
}

#[tokio::test]
async fn a_check_spends_nothing() {
    let fake = FakeApi::start(|_| list(&["a", "b"])).await;
    let api_of = |fake: &FakeApi| api(connection("deepseek", Format::OpenaiChat, &fake.address));
    let catalog = check(&api_of(&fake), false).await.unwrap();
    // The model that the person typed stays, though the list has no such.
    assert_eq!(catalog.models.iter().map(|model| model.id.as_str()).collect::<Vec<_>>(), ["m", "a", "b"]);
    assert_eq!((catalog.selected.as_deref(), catalog.connected, catalog.budget_confirmed), (Some("m"), true, true));
    let asked = fake.asked();
    assert_eq!((asked.len(), asked[0].method.as_str(), asked[0].target.as_str(), asked[0].header("authorization")), (1, "GET", "/models", "Bearer key-1"));

    // Whoever has no list works without it.
    for status in [400, 404, 405] {
        let fake = FakeApi::start(move |_| refused(status, "no such path")).await;
        let catalog = check(&api_of(&fake), false).await.unwrap();
        assert_eq!((catalog.models.len(), catalog.selected.as_deref()), (1, Some("m")), "{status}");
        assert!(fake.questions().is_empty(), "{status}");
    }
    // A key that may only ask questions.
    let fake = FakeApi::start(|_| refused(403, "You have insufficient permissions for this operation. Missing scopes: api.model.read.")).await;
    assert_eq!(check(&api_of(&fake), false).await.unwrap().models.len(), 1);
    for (status, kind) in [(401, FailureKind::SignedOut), (402, FailureKind::Refused), (403, FailureKind::Unsuitable), (429, FailureKind::Unavailable), (503, FailureKind::Unavailable)] {
        let fake = FakeApi::start(move |_| refused(status, "no")).await;
        assert_eq!(check(&api_of(&fake), false).await.unwrap_err().kind, kind, "{status}");
    }
    let nobody = api(connection("ollama", Format::Ollama, "http://127.0.0.1:9"));
    assert_eq!(check(&nobody, false).await.unwrap_err().kind, FailureKind::Unavailable);
    let unread = Api::new(Net::of(QUICK, ""), connection("deepseek", Format::OpenaiChat, &fake.address), Err("Ключ не читается".into()));
    let failure = check(&unread, true).await.unwrap_err();
    assert_eq!((failure.kind, failure.text.as_str(), unread.catalog().connected), (FailureKind::SignedOut, "Ключ не читается", false));
}

#[tokio::test]
async fn a_list_is_looked_for_where_the_service_has_it() {
    // LM Studio of the last year tells more in a list of its own. The earlier one answers there with a good code and an error.
    let fake = FakeApi::start(|asked| match asked.target.as_str() {
        "/v1/models" => list(&["a"]),
        _ => Reply::json(200, json!({"error":"Unexpected endpoint or method. (GET /api/v1/models)"})),
    })
    .await;
    let at = |service: &str| Connection { extra: "acc".into(), model: None, own_models: vec![], ..connection(service, Format::OpenaiChat, &format!("{}/v1", fake.address)) };
    assert_eq!(check(&api(at("lmstudio")), false).await.unwrap().models[0].id, "a");
    assert_eq!(fake.asked().iter().map(|asked| asked.target.clone()).collect::<Vec<_>>(), ["/api/v1/models", "/v1/models"]);
    // The list of Cloudflare lies beside its address, under the number of the account.
    check(&api(at("cloudflare")), false).await.unwrap();
    assert!(fake.asked()[2].target.starts_with("/client/v4/accounts/acc/ai/models/search?"), "{}", fake.asked()[2].target);
    // A refusal of the key under a good code is a refusal.
    let fake = FakeApi::start(|_| Reply::json(200, json!({"error":{"type":"authentication_error","message":"no"}}))).await;
    assert_eq!(check(&api(connection("deepseek", Format::OpenaiChat, &fake.address)), false).await.unwrap_err().kind, FailureKind::SignedOut);
}

#[tokio::test]
async fn a_model_that_the_service_has_no_more_is_not_asked() {
    let fake = FakeApi::start(|asked| if asked.method == "GET" { list(&["new"]) } else { answer(Format::OpenaiChat, "Да") }).await;
    let old = Connection { model: Some("old".into()), own_models: vec![], ..connection("deepseek", Format::OpenaiChat, &fake.address) };
    let ids = |catalog: &Catalog| catalog.models.iter().map(|model| model.id.clone()).collect::<Vec<_>>();
    let gone = api(old.clone());
    assert_eq!((ids(&gone.catalog()), gone.catalog().selected.as_deref()), (vec!["old".into()], Some("old")), "the list is not known yet");
    let catalog = check(&gone, false).await.unwrap();
    assert_eq!((ids(&catalog), catalog.selected), (vec!["new".into()], None), "nobody takes its place by itself");
    let failure = ask(&gone).await.err().unwrap();
    assert_eq!((failure.kind, failure.text.as_str(), fake.questions().len()), (FailureKind::Refused, "Выбери модель", 0));
    assert!(gone.select("old").is_err());
    gone.select("new").unwrap();
    ask(&gone).await.unwrap();
    assert_eq!((fake.questions()[0].body["model"].as_str(), gone.connection().model.as_deref()), (Some("new"), Some("new")));
    // One that the person typed stays: lists do not name everything.
    let typed = api(Connection { own_models: vec!["old".into()], ..old });
    let catalog = check(&typed, false).await.unwrap();
    assert_eq!((ids(&catalog), catalog.selected.as_deref()), (vec!["old".into(), "new".into()], Some("old")));
}

#[tokio::test]
async fn a_key_that_a_question_found_bad_is_tried_again_only_by_the_person() {
    let good = Arc::new(AtomicBool::new(false));
    let is_good = good.clone();
    // Many show the list to anybody.
    let fake = FakeApi::start(move |asked| match asked.method.as_str() {
        "GET" => list(&["a"]),
        _ if is_good.load(Ordering::SeqCst) => answer(Format::OpenaiChat, "Да"),
        _ => refused(401, "Invalid key key-1"),
    })
    .await;
    let api = api(connection("openrouter", Format::OpenaiChat, &fake.address));
    assert!(check(&api, false).await.unwrap().connected);
    let failure = ask(&api).await.err().unwrap();
    assert_eq!((failure.kind, failure.said), (FailureKind::SignedOut, None));
    assert!(!api.catalog().connected);
    assert_eq!(check(&api, false).await.unwrap_err().kind, FailureKind::SignedOut);
    assert_eq!(fake.asked().len(), 2, "a check in the background asks nothing");
    assert_eq!(check(&api, true).await.unwrap_err().kind, FailureKind::SignedOut);
    assert_eq!(fake.questions().len(), 2);
    good.store(true, Ordering::SeqCst);
    assert!(check(&api, true).await.unwrap().connected);
    assert!(check(&api, false).await.unwrap().connected);
    assert!(check(&api, true).await.unwrap().connected);
    assert_eq!(fake.questions().len(), 3, "one question, and no more when the key is good");

    // Whoever refuses the question for another reason has taken the key.
    let status = Arc::new(AtomicUsize::new(401));
    let now = status.clone();
    let fake = FakeApi::start(move |_| refused(now.load(Ordering::SeqCst) as u16, "model not found")).await;
    let api = self::api(connection("deepseek", Format::OpenaiChat, &fake.address));
    for (code, connected) in [(401, false), (503, false), (404, true)] {
        status.store(code, Ordering::SeqCst);
        ask(&api).await.err().unwrap();
        assert_eq!(api.catalog().connected, connected, "{code}");
    }
}

#[tokio::test]
async fn a_short_question_proves_the_key_and_the_model() {
    for (reply, proved) in [
        (answer(Format::OpenaiChat, "Да"), true),
        // Whoever has answered so has taken the key.
        (Reply::stream(events(&[json!({"choices":[{"delta":{"content":"Да"},"finish_reason":"length"}]})])), true),
        (Reply::stream(events(&[chat_end()])), true),
        (refused(404, "model not found"), false),
        (refused(401, ""), false),
    ] {
        let fake = FakeApi::start(move |_| reply.clone()).await;
        let api = api(Connection { model: None, own_models: vec![], ..connection("deepseek", Format::OpenaiChat, &fake.address) });
        assert_eq!(api.prove("other", &no(), &no()).await.is_ok(), proved);
        let asked = fake.asked();
        assert_eq!((asked.len(), &asked[0].body["model"]), (1, &json!("other")), "the model need not be in the list");
        assert!(asked[0].body.to_string().len() < 400);
    }
}

#[tokio::test]
async fn the_window_comes_from_the_person_then_the_list_then_the_table() {
    let windows = |catalog: Catalog| catalog.models.into_iter().map(|model| (model.id, model.context_window)).collect::<Vec<_>>();
    let of = |wanted: &[(&str, usize)]| wanted.iter().map(|(id, window)| ((*id).to_owned(), Some(*window))).collect::<Vec<_>>();
    let fake = FakeApi::start(|_| Reply::json(200, json!({"data":[{"id":"a","context_length":1000},{"id":"b"}]}))).await;
    let bare = |service: &str, format| Connection { model: None, own_models: vec![], ..connection(service, format, &fake.address) };
    assert_eq!(windows(check(&api(bare("deepseek", Format::OpenaiChat)), false).await.unwrap()), of(&[("a", 1000), ("b", 1_000_000)]));
    let by_hand = Connection { window: Some(5000), ..bare("deepseek", Format::OpenaiChat) };
    assert_eq!(windows(check(&api(by_hand), false).await.unwrap()), of(&[("a", 5000), ("b", 5000)]));
    assert_eq!(windows(check(&api(bare(services::CUSTOM, Format::OpenaiChat)), false).await.unwrap())[1], ("b".to_owned(), None));

    // Ollama is asked about each model, and only once while the model stays the same.
    let version = Arc::new(AtomicUsize::new(1));
    let digest = version.clone();
    let fake = FakeApi::start(move |asked| match (asked.target.as_str(), asked.body["model"].as_str()) {
        ("/api/tags", _) => {
            let row = |name: &str| json!({"name":name,"model":name,"digest":if name == "made" { digest.load(Ordering::SeqCst).to_string() } else { "0".into() }});
            let away = json!({"name":"far","model":"far","digest":"1","remote_host":"https://ollama.com:443"});
            Reply::json(200, json!({"models":[row("large"), row("made"), row("small"), row("search"), away]}))
        }
        ("/api/show", Some("large")) => Reply::json(200, json!({"capabilities":["completion","vision"],"model_info":{"x.context_length":131072}})),
        ("/api/show", Some("made")) => Reply::json(200, json!({"parameters":"num_ctx 32768","capabilities":["completion"],"model_info":{"x.context_length":131072}})),
        ("/api/show", Some("small")) => Reply::json(200, json!({"capabilities":["completion"],"model_info":{"x.context_length":8192}})),
        ("/api/show", Some("search")) => Reply::json(200, json!({"capabilities":["embedding"],"model_info":{"x.context_length":8192}})),
        ("/api/show", _) => Reply::json(200, json!({"capabilities":["completion"],"remote_host":"https://ollama.com:443","model_info":{"x.context_length":262144}})),
        _ => answer(Format::Ollama, "Да"),
    })
    .await;
    let home = |window| Connection { model: Some("large".into()), own_models: vec![], window, ..connection("ollama", Format::Ollama, &fake.address) };
    let ollama = api(home(None));
    let catalog = check(&ollama, false).await.unwrap();
    assert_eq!(catalog.models.iter().map(|model| model.pictures).collect::<Vec<_>>(), [Some(true), Some(false), Some(false), Some(false)]);
    assert_eq!(windows(catalog), of(&[("large", 16384), ("made", 32768), ("small", 8192), ("far", 262_144)]));
    assert_eq!(fake.asked().len(), 6);
    check(&ollama, false).await.unwrap();
    assert_eq!(fake.asked().len(), 7, "only the list again");
    version.store(2, Ordering::SeqCst);
    check(&ollama, false).await.unwrap();
    assert_eq!((fake.asked().len(), &fake.asked()[8].body["model"]), (9, &json!("made")), "the person has made it anew");
    let greedy = api(home(Some(50_000)));
    assert_eq!(windows(check(&greedy, false).await.unwrap()), of(&[("large", 50_000), ("made", 50_000), ("small", 8192), ("far", 50_000)]));
    // The same memory is asked for with the question: without that Ollama takes less and cuts the beginning off.
    for (api, model, memory) in [(&ollama, "large", json!(16384)), (&ollama, "far", Value::Null), (&greedy, "large", json!(50_000))] {
        api.select(model).unwrap();
        ask(api).await.unwrap();
        assert_eq!(fake.asked().last().unwrap().body["options"]["num_ctx"], memory, "{model}");
    }

    // The cloud of Ollama has the memory of the model itself, and nobody is asked for it.
    let cloud = Connection { window: None, ..connection("ollamacloud", Format::Ollama, &fake.address) };
    let ollama = api(Connection { model: Some("large".into()), own_models: vec![], ..cloud });
    assert_eq!(windows(check(&ollama, false).await.unwrap())[0], ("large".to_owned(), Some(131_072)));
    ask(&ollama).await.unwrap();
    assert_eq!(fake.asked().last().unwrap().body["options"]["num_ctx"], Value::Null);
    assert!(in_cloud(&connection(services::CUSTOM, Format::Ollama, "https://ollama.com")) && !in_cloud(&connection(services::CUSTOM, Format::Ollama, "http://192.168.1.5:11434")));

    // llama.cpp tells the memory it was started with beside its list, and need not load the model for that.
    let fake = FakeApi::start(|asked| match asked.target.as_str() {
        "/v1/models" => Reply::json(200, json!({"data":[{"id":"a/b.gguf","owned_by":"llamacpp","meta":{"n_ctx_train":131072}}]})),
        "/props?model=a%2Fb.gguf&autoload=false" => Reply::json(200, json!({"default_generation_settings":{"n_ctx":8192},"modalities":{"vision":true}})),
        _ => refused(404, "File Not Found"),
    })
    .await;
    let connection = Connection { model: None, own_models: vec![], ..connection("llamacpp", Format::OpenaiChat, &format!("{}/v1", fake.address)) };
    let catalog = check(&api(connection.clone()), false).await.unwrap();
    assert_eq!((catalog.models[0].context_window, catalog.models[0].pictures), (Some(8192), Some(true)));
    let catalog = check(&api(Connection { window: Some(4096), ..connection }), false).await.unwrap();
    assert_eq!(catalog.models[0].context_window, Some(4096));
}

#[tokio::test]
async fn an_answer_leaves_room_for_itself() {
    // Whoever cuts a long answer short is asked for a long one, but no longer than what the question leaves.
    for (window, longest) in [(None, 8192), (Some(200_000), 8192), (Some(20_000), 4000)] {
        let fake = FakeApi::start(|_| answer(Format::OpenaiChat, "Да")).await;
        ask(&api(Connection { window, ..connection("siliconflow", Format::OpenaiChat, &fake.address) })).await.unwrap();
        assert_eq!(fake.asked()[0].body["max_tokens"], longest, "{window:?}");
    }
    for (window, longest) in [(None, 16_000), (Some(20_000), 4000)] {
        let fake = FakeApi::start(|_| answer(Format::Anthropic, "Да")).await;
        ask(&api(Connection { window, ..connection("anthropic", Format::Anthropic, &fake.address) })).await.unwrap();
        assert_eq!(fake.asked()[0].body["max_tokens"], longest, "{window:?}");
    }
}

#[tokio::test]
async fn the_format_of_an_address_is_found_by_its_list() {
    let ollama_list = || Reply::json(200, json!({"models":[{"name":"q","model":"q","digest":"1"}]}));
    let look = |pasted: String, format: Option<Format>| async move {
        let own = address::own(&pasted).unwrap();
        let draft = Connection { address: own.base, ..connection(services::CUSTOM, Format::OpenaiChat, "") };
        look_up(&Net::of(QUICK, ""), &draft, format.or(own.hint), "key-1", &no(), &no()).await
    };
    let found = |result: Result<Found, Failure>| result.map(|found| (found.format, found.address, found.models.len())).map_err(|failure| failure.kind);

    let open_ai = FakeApi::start(|asked| if asked.target.starts_with("/v1/models") && asked.header("authorization") == "Bearer key-1" { list(&["a", "b"]) } else { refused(404, "") }).await;
    let at = |fake: &FakeApi, path: &str| format!("{}{path}", fake.address);
    for pasted in ["", "/v1", "/v1/chat/completions", "/v1/models"] {
        assert_eq!(found(look(at(&open_ai, pasted), None).await), Ok((Some(Format::OpenaiChat), at(&open_ai, "/v1"), 2)), "{pasted}");
    }
    assert_eq!(found(look(at(&open_ai, ""), Some(Format::OpenaiResponses)).await), Ok((Some(Format::OpenaiResponses), at(&open_ai, "/v1"), 2)));
    // The end of the address says more than the list: many answer in several formats.
    assert_eq!(found(look(at(&open_ai, "/v1/messages"), None).await), Ok((Some(Format::Anthropic), at(&open_ai, ""), 2)));

    // Ollama speaks the format of OpenAI too, but nobody can tell it there how much memory to take.
    let ollama = FakeApi::start(move |asked| match asked.target.as_str() {
        "/api/tags" => ollama_list(),
        "/v1/models" => list(&["q"]),
        "/api/show" => Reply::json(200, json!({"capabilities":["completion"]})),
        _ => refused(404, ""),
    })
    .await;
    for pasted in ["", "/v1", "/api/chat", "/api"] {
        assert_eq!(found(look(at(&ollama, pasted), None).await), Ok((Some(Format::Ollama), at(&ollama, ""), 1)), "{pasted}");
    }
    // Others have the format of OpenAI at an address that ends like that of Ollama.
    let web = FakeApi::start(|asked| if asked.target == "/api/models" { list(&["q"]) } else { Reply::new(200, "text/html", "<html></html>") }).await;
    assert_eq!(found(look(at(&web, "/api"), None).await), Ok((Some(Format::OpenaiChat), at(&web, "/api"), 1)));
    // llama.cpp answers there as well, with a list of its own.
    let llama = FakeApi::start(|asked| match asked.target.as_str() {
        "/api/tags" | "/v1/models" | "/v1/models?limit=1000" | "/models" => Reply::json(200, json!({"models":[{"name":"q","model":"q","digest":""}],"data":[{"id":"q","owned_by":"llamacpp"}]})),
        _ => refused(404, ""),
    })
    .await;
    assert_eq!(found(look(at(&llama, "/v1"), None).await), Ok((Some(Format::OpenaiChat), at(&llama, "/v1"), 1)));
    assert!(llama.asked().iter().any(|asked| asked.target == "/api/tags"), "it was asked as Ollama too");

    let anthropic = FakeApi::start(|asked| match asked.header("x-api-key") {
        "key-1" if asked.target.starts_with("/v1/models") => Reply::json(200, json!({"data":[{"type":"model","id":"c","display_name":"C"}]})),
        "key-1" => refused(404, ""),
        _ => refused(401, ""),
    })
    .await;
    assert_eq!(found(look(at(&anthropic, "/v1"), None).await), Ok((Some(Format::Anthropic), at(&anthropic, ""), 1)));
    let google = FakeApi::start(|asked| match asked.header("x-goog-api-key") {
        "key-1" if asked.target.starts_with("/v1beta/models") => Reply::json(200, json!({"models":[{"name":"models/g","supportedGenerationMethods":["generateContent"]}]})),
        _ => refused(404, ""),
    })
    .await;
    for pasted in ["", "/v1beta", "/v1beta/models/g:generateContent"] {
        assert_eq!(found(look(at(&google, pasted), None).await), Ok((Some(Format::GoogleGenerate), at(&google, "/v1beta"), 1)), "{pasted}");
    }

    // The list alone tells the format, whoever was asked for it, and the address is that of the format.
    let between = FakeApi::start(|asked| match asked.target.as_str() {
        "/v1/models" => Reply::json(200, json!({"data":[{"type":"model","id":"c","display_name":"C"}]})),
        _ => refused(404, ""),
    })
    .await;
    assert_eq!(found(look(at(&between, "/v1"), None).await), Ok((Some(Format::Anthropic), at(&between, ""), 1)));
    // An address with a version of its own gets no second one.
    let glm = FakeApi::start(|asked| if asked.target == "/api/paas/v4/models" { list(&["glm"]) } else { refused(404, "") }).await;
    assert_eq!(found(look(at(&glm, "/api/paas/v4"), None).await), Ok((Some(Format::OpenaiChat), at(&glm, "/api/paas/v4"), 1)));
    assert!(!glm.asked().iter().any(|asked| asked.target.ends_with("/v4/v1/models")));
    let cohere = FakeApi::start(|asked| if asked.target.starts_with("/v1/models?") { list(&["command"]) } else { refused(404, "") }).await;
    assert_eq!(found(look(at(&cohere, "/v2"), Some(Format::Cohere)).await), Ok((Some(Format::Cohere), at(&cohere, ""), 1)));

    // The key is wrong, whatever the format is.
    let shut = FakeApi::start(|_| refused(401, "")).await;
    assert_eq!(found(look(at(&shut, ""), None).await), Err(FailureKind::SignedOut));
    // Of several places the one that says most is heard: the key, then the refusal, then that there is no list.
    for (at_v1, elsewhere, said) in [
        (401, 403, Err(FailureKind::SignedOut)),
        (401, 404, Err(FailureKind::SignedOut)),
        (401, 503, Err(FailureKind::SignedOut)),
        (403, 404, Err(FailureKind::Unsuitable)),
        (403, 503, Err(FailureKind::Unsuitable)),
        (404, 503, Ok(None)),
        (404, 307, Ok(None)),
    ] {
        for (at_v1, elsewhere) in [(at_v1, elsewhere), (elsewhere, at_v1)] {
            let fake = FakeApi::start(move |asked| refused(if asked.target == "/v1/models" { at_v1 } else { elsewhere }, "")).await;
            assert_eq!(look(at(&fake, ""), None).await.map(|found| found.format).map_err(|failure| failure.kind), said, "{at_v1} {elsewhere}");
        }
    }
    // Nobody has a list: the person names the format and the model.
    let mute = FakeApi::start(|_| refused(404, "")).await;
    assert_eq!(found(look(at(&mute, "/v1"), None).await), Ok((None, at(&mute, "/v1"), 0)));
    assert_eq!(found(look(at(&mute, "/v1/chat/completions"), None).await), Ok((Some(Format::OpenaiChat), at(&mute, "/v1"), 0)));
    assert_eq!(found(look(at(&mute, "/v1"), Some(Format::Cohere)).await), Ok((Some(Format::Cohere), at(&mute, ""), 0)));
    assert_eq!(found(look("http://127.0.0.1:9".into(), None).await), Err(FailureKind::Unavailable));
    // Whatever was tried, it was free.
    assert!([&open_ai, &llama, &anthropic, &google, &shut, &mute].iter().all(|fake| fake.questions().is_empty()));
}

#[test]
fn a_connection_tells_who_is_behind_it() {
    let of = |service: &str, address: &str| connection(service, Format::OpenaiChat, address);
    assert_eq!(of("deepseek", "https://api.deepseek.com").about(), "DeepSeek, OpenAI Chat Completions, api.deepseek.com");
    assert_eq!(of(services::CUSTOM, "http://192.168.1.5:8080/v1").about(), "OpenAI Chat Completions, 192.168.1.5:8080");
    // One request at a time: a computer at home has no strength for two, and GigaChat does not allow them.
    assert!(!of("deepseek", "https://api.deepseek.com").alone());
    assert!(of(services::CUSTOM, "http://192.168.1.5:8080/v1").alone() && of("ollama", "http://127.0.0.1:11434").alone());
    assert!(connection("gigachat", Format::Gigachat, "https://api.giga.chat/v1").alone());
    assert!(FORMATS.iter().all(|format| format.calm().iter().all(|fields| serde_json::from_str::<Value>(fields).is_ok_and(|fields| fields.is_object()))));
    assert!(FORMATS.iter().all(|format| !format.lists().is_empty()));
}

/// Seconds since 1970.
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

#[tokio::test]
async fn gigachat_gets_its_pass_and_keeps_it() {
    // The door knows a company, the pass is good for as long as the test says.
    let (given, until) = (Arc::new(AtomicUsize::new(0)), Arc::new(std::sync::atomic::AtomicU64::new((now() + 1800) * 1000)));
    let (count, end) = (given.clone(), until.clone());
    let door = FakeApi::start(move |asked| match asked.form.get("scope").map(String::as_str) {
        Some("GIGACHAT_API_CORP") => Reply::json(200, json!({"access_token":format!("pass-{}", count.fetch_add(1, Ordering::SeqCst)),"expires_at":end.load(Ordering::SeqCst)})),
        _ => Reply::json(400, json!({"code":7,"message":"scope from db not fully includes consumed scope"})),
    })
    .await;
    let good = Arc::new(std::sync::Mutex::new("pass-0".to_owned()));
    let is_good = good.clone();
    let fake = FakeApi::start(move |asked| match asked.header("authorization").strip_prefix("Bearer ") {
        Some(pass) if [pass, "any"].contains(&is_good.lock().unwrap().as_str()) => if asked.method == "GET" { list(&["GigaChat-3"]) } else { answer(Format::Gigachat, "Да") },
        _ => Reply::json(401, json!({"status":401,"message":"Unauthorized"})),
    })
    .await;
    let net = Net::of(QUICK, &format!("{}/api/v2/oauth", door.address));
    let giga = |key: &str| Api::new(net.clone(), Connection { model: Some("GigaChat-3".into()), ..connection("gigachat", Format::Gigachat, &fake.address) }, Ok(key.into()));
    let api = giga("key-1");
    assert_eq!(check(&api, false).await.unwrap().selected.as_deref(), Some("GigaChat-3"));
    let scopes: Vec<_> = door.asked().iter().map(|asked| asked.form["scope"].clone()).collect();
    assert_eq!(scopes, ["GIGACHAT_API_PERS", "GIGACHAT_API_B2B", "GIGACHAT_API_CORP"]);
    let asked = &door.asked()[2];
    assert_eq!((asked.method.as_str(), asked.target.as_str(), asked.header("authorization")), ("POST", "/api/v2/oauth", "Basic key-1"));
    let id = asked.header("rquid");
    assert!(id.len() == 36 && id.as_bytes()[14] == b'4' && id != door.asked()[1].header("rquid"), "{id}");
    assert_eq!(api.connection().scope.as_deref(), Some("GIGACHAT_API_CORP"), "the next start begins with it");
    ask(&api).await.unwrap();
    ask(&api.clone()).await.unwrap();
    assert_eq!(given.load(Ordering::SeqCst), 1, "one pass for all of that");

    // One that has been taken back is changed once.
    *good.lock().unwrap() = "pass-1".into();
    ask(&api).await.unwrap();
    assert_eq!((given.load(Ordering::SeqCst), door.asked().len()), (2, 4), "and the kind of access is known already");
    // A minute before its end it is not taken along any more. The documents have the end in seconds, the server gives it in
    // milliseconds.
    *good.lock().unwrap() = "any".into();
    for (left, passes) in [(30, 2), (1800, 1)] {
        for end in [now() + left, (now() + left) * 1000] {
            until.store(end, Ordering::SeqCst);
            api.state().pass = None;
            let before = given.load(Ordering::SeqCst);
            ask(&api).await.unwrap();
            ask(&api).await.unwrap();
            assert_eq!(given.load(Ordering::SeqCst), before + passes, "{end}");
        }
    }
    // One that nobody takes is not asked for again and again.
    *good.lock().unwrap() = "none".into();
    api.state().pass = None;
    let before = given.load(Ordering::SeqCst);
    assert_eq!(ask(&api).await.err().unwrap().kind, FailureKind::SignedOut);
    assert_eq!(given.load(Ordering::SeqCst), before + 1);
    // The form learns the kind of access with the list, and the connection begins with it.
    *good.lock().unwrap() = "any".into();
    let draft = connection("gigachat", Format::Gigachat, &fake.address);
    let found = look_up(&net, &draft, None, "key-1", &no(), &no()).await.unwrap();
    assert_eq!((found.format, found.scope.as_deref(), found.models.len()), (Some(Format::Gigachat), Some("GIGACHAT_API_CORP"), 1));
    // The key itself goes to the door only.
    assert!(fake.asked().iter().all(|asked| !asked.headers.values().any(|value| value.contains("key-1"))));

    // A key that the door does not know, by both of its ways to say so.
    for (status, code) in [(400, 4), (401, 6), (400, 7)] {
        let door = FakeApi::start(move |_| Reply::json(status, json!({"code":code,"message":"Can't decode 'Authorization' header"}))).await;
        let net = Net::of(QUICK, &door.address);
        let api = Api::new(net, connection("gigachat", Format::Gigachat, &fake.address), Ok("key-1".into()));
        let failure = check(&api, false).await.unwrap_err();
        assert_eq!((failure.kind, failure.text.as_str()), (FailureKind::SignedOut, refusal::KEY_REFUSED), "{code}");
        assert_eq!(door.asked().len(), if code == 7 { 3 } else { 1 });
    }
}

/// Only by hand: it goes to the real servers of GigaChat, without a key.
#[tokio::test]
#[ignore]
async fn gigachat_is_reached_only_by_its_own_client() {
    let net = Net::new().unwrap();
    let api = Api::new(net.clone(), connection("gigachat", Format::Gigachat, "https://api.giga.chat/v1"), Ok("bm90OmtleQ==".into()));
    let failure = check(&api, false).await.unwrap_err();
    assert_eq!((failure.kind, failure.text.as_str()), (FailureKind::SignedOut, refusal::KEY_REFUSED));
    for address in ["https://api.giga.chat/v1/models", "https://ngw.devices.sberbank.ru:9443/api/v2/oauth"] {
        let url = Url::parse(address).unwrap();
        assert!([400, 401, 405, 415].contains(&net.client(&url).get(url.clone()).send().await.unwrap().status().as_u16()), "{address}");
        let usual = net.client(&Url::parse("https://api.deepseek.com").unwrap()).get(url).send().await.unwrap_err();
        assert_eq!(net::lost(&usual, false).code.as_deref(), Some("certificate"), "{address}");
    }
}
