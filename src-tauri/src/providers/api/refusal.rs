//! Why a service turned a request down. The code of its answer decides: the words differ from one service to another.

use super::*;

pub(super) const KEY_REFUSED: &str = "Сервис не принял ключ. Проверь его на странице сервиса или вставь другой";
const NO_MONEY: &str = "На счёте сервиса кончились деньги или квота. Пополни его на странице сервиса";
const NO_MODEL: &str = "Такой модели у сервиса нет, или ключ не даёт к ней доступа. Выбери другую";
const NOT_HERE: &str = "По этому адресу сервис не отвечает на вопросы. Проверь адрес и формат";
pub(super) const MOVED: &str = "Сервис переехал на другой адрес. Проверь адрес подключения";
const FORBIDDEN: &str = "Сервис отказал в доступе: у ключа нет прав, или сервис не работает в этой сети";
const TOO_OFTEN: &str = "Сервис ограничил частоту запросов";
const DOWN: &str = "Сервис сейчас не отвечает";
const DECLINED: &str = "Сервис отклонил запрос";

/// How services say that the key is wrong when the code of the answer says something else.
const ABOUT_KEY: [&str; 13] = [
    "api key not valid", "api_key_invalid", "invalid api key", "invalid_api_key", "incorrect api key", "wrong api key", "wrong_api_key", "failed to auth",
    "api key is invalid", "api key expired", "invalid credentials", "no auth credentials", "unauthenticated",
];
const ABOUT_MONEY: [&str; 11] = [
    "insufficient_quota", "insufficient balance", "insufficient_balance", "insufficient credits", "insufficient funds", "not enough credits", "credit balance",
    "billing_not_active", "billing hard limit", "arrearage", "please recharge",
];
const ABOUT_LENGTH: [&str; 24] = [
    "context length", "context_length", "context size", "context_size", "context window", "context limit", "maximum prompt length", "prompt is too long",
    "prompt exceeds", "too many tokens", "input token count", "input tokens must be", "maximum number of tokens", "too large for model", "input length exceeds",
    "range of input length", "input is too long", "token limit", "max_new_tokens", "max_model_len", "request too large", "reduce the length", "reduce your message",
    "tokens must be reduced",
];
/// The same under the code of a limit of speed: a pause does not make the request shorter.
const TOO_LARGE_AT_ONCE: [&str; 2] = ["request too large", "tokens must be reduced"];
const ABOUT_PICTURES: [&str; 4] = ["image", "vision", "multimodal", "multi-modal"];
/// A picture may be turned down because of its size, and then the model does take others.
const TOO_BIG: [&str; 6] = ["large", "size", "exceed", "maximum", "too many", "at most"];
const ABOUT_MODEL: [&str; 4] = ["model", "модел", "deployment", "endpoints found"];
/// Whoever finds the question itself improper will find it so in any other words, and some take money for that.
const ABOUT_FILTER: [&str; 5] = ["content_filter", "content management policy", "inspection", "usage guidelines", "sensitive content"];
const NO_SUCH_MODEL: [&str; 7] = ["model_not_found", "model not found", "not a valid model", "unknown model", "invalid model", "no such model", "does not exist"];

pub fn is_about_model(failure: &Failure) -> bool {
    failure.text == NO_MODEL
}
/// Nobody answers at the address, or somebody else does.
pub fn is_about_address(failure: &Failure) -> bool {
    [NOT_HERE, MOVED, stream::NO_API].contains(&failure.text.as_str()) || matches!(failure.code.as_deref(), Some("no_connection" | "timeout" | "certificate"))
}

/// Too much for the service. It says nothing about what the model itself takes.
pub fn is_about_size(failure: &Failure) -> bool {
    let large = |said: &str| TOO_BIG.iter().any(|word| said.to_lowercase().contains(word));
    failure.is_too_long() || failure.said.as_deref().is_some_and(large)
}

/// `model`: the one that was asked. `None`: it was a free check. `key` is cut out of what the service said.
pub(super) fn read(status: u16, body: &[u8], key: &str, model: Option<&str>) -> Failure {
    let body = String::from_utf8_lossy(body);
    let told = serde_json::from_str(&body).unwrap_or_else(|_| if body.contains('<') { Value::Null } else { json!(body.trim()) });
    judge(status, &told, key, model)
}
/// A failure that came under a good code: in the middle of an answer or in its place.
pub(super) fn inside(event: &Value, key: &str, model: &str) -> Option<Failure> {
    let told = match event["type"].as_str() {
        Some("response.failed") => &event["response"],
        Some("error") => event,
        _ if event.get("error").is_some_and(|error| !error.is_null()) => event,
        _ if event.pointer("/base_resp/status_code").and_then(Value::as_i64).is_some_and(|code| code != 0) => event,
        _ => return None,
    };
    let number = told.pointer("/error/code").and_then(Value::as_u64).filter(|code| (400..600).contains(code));
    let name = code(told).unwrap_or_default().to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    let status = match number {
        Some(code) => code as u16,
        None if has(&["authentic"]) => 401,
        None if has(&["billing"]) => 402,
        None if has(&["permission"]) => 403,
        None if has(&["not_found"]) => 404,
        None if has(&["too_large"]) => 413,
        None if has(&["rate_limit", "exhausted", "too_many"]) => 429,
        None if has(&["invalid", "bad_request"]) => 400,
        None => 500,
    };
    Some(judge(status, told, key, Some(model)))
}
fn judge(status: u16, told: &Value, key: &str, model: Option<&str>) -> Failure {
    let question = model.is_some();
    let code = code(told).unwrap_or_default();
    // Only what the service says: some of them repeat the request with the words of the conversation in it.
    let words = words(told, 0).unwrap_or_default();
    let all = format!("{words}\n{code}").to_lowercase();
    let about = |phrases: &[&str]| phrases.iter().any(|phrase| all.contains(phrase));
    let shut = |text: &str| if question { Failure::refused(text) } else { Failure::unsuitable(text) };
    let failure = match status {
        401 => Failure::signed_out(KEY_REFUSED),
        400 | 403 if about(&ABOUT_KEY) => Failure::signed_out(KEY_REFUSED),
        402 => Failure::refused(NO_MONEY),
        400..=599 if about(&ABOUT_MONEY) => Failure::refused(NO_MONEY),
        // Without a word about tokens it is the size of the whole request, and most of that are the pictures.
        413 => Failure { pictures: !about(&ABOUT_LENGTH), ..Failure::too_long() },
        400 | 422 | 500 if about(&ABOUT_LENGTH) => Failure::too_long(),
        429 if about(&TOO_LARGE_AT_ONCE) => Failure::too_long(),
        400 | 403 | 422 if question && about(&ABOUT_FILTER) => Failure::refused(stream::FILTERED),
        408 | 425 => Failure::unavailable(DOWN),
        429 => Failure::unavailable(TOO_OFTEN),
        500..=599 => Failure::unavailable(DOWN),
        300..=399 => shut(MOVED),
        403 => shut(FORBIDDEN),
        404 if about(&ABOUT_MODEL) => Failure::refused(NO_MODEL),
        404 | 405 => Failure::refused(NOT_HERE),
        400 | 422 if about(&NO_SUCH_MODEL) => Failure::refused(NO_MODEL),
        _ => Failure { simpler: matches!(status, 400 | 422), ..shut(DECLINED) },
    };
    if failure.is_too_long() {
        return failure;
    }
    // The code goes into the journal, so a piece of the key makes it worth nothing.
    let code = Some(code.to_lowercase()).filter(|code| one_line(code, &key.to_lowercase()).as_ref() == Some(code)).unwrap_or_default();
    let named = failure.clone().with_code(code);
    let failure = if named.code.is_some() { named } else { failure.with_code(status.to_string()) };
    // A wrong key is often repeated in part, and there is nothing else to say about it.
    let said = if failure.kind == FailureKind::SignedOut { None } else { one_line(&words, key) };
    // A failure that will pass says nothing about pictures.
    let passes = matches!(status, 408 | 425 | 429 | 502..=599);
    let pictures = !passes && !matches!(status, 401 | 402) && !about(&NO_SUCH_MODEL) && is_about_pictures(&all, model.unwrap_or_default());
    Failure { said, pictures, ..failure }
}
/// The name of the model that was asked is no word about pictures. The service may call it without its folder and its size.
fn is_about_pictures(all: &str, model: &str) -> bool {
    let about = |text: &str| ABOUT_PICTURES.iter().any(|word| text.contains(word));
    let model = model.to_lowercase();
    let name = model.rsplit('/').next().and_then(|name| name.split(':').next()).unwrap_or_default();
    if about(name) { about(&all.replace(name, "")) } else { about(all) }
}

/// What the service says about its refusal, wherever it has put the words.
fn words(told: &Value, depth: usize) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let inside = |value: &Value| words(value, depth + 1);
    match told {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            // An answer of another service, wrapped into the words of this one.
            Ok(wrapped) if wrapped.is_object() || wrapped.is_array() => inside(&wrapped),
            _ => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        },
        Value::Array(rows) => rows.iter().find_map(inside),
        Value::Object(fields) => {
            let deeper = fields.get("error").filter(|error| !error.is_string()).and_then(inside);
            deeper.or_else(|| ["message", "detail", "msg", "error", "errors", "base_resp", "status_msg", "title"].iter().find_map(|name| inside(fields.get(*name)?)))
        }
        _ => None,
    }
}
fn code(told: &Value) -> Option<String> {
    let told = if let Value::Array(rows) = told { rows.first()? } else { told };
    ["/error/code", "/error/type", "/error/status", "/code", "/type"].iter().find_map(|place| told.pointer(place)?.as_str()).map(str::to_owned)
}

/// One line of at most 200 signs, without the key and without any longer piece of it.
fn one_line(words: &str, key: &str) -> Option<String> {
    const PIECE: usize = 8;
    const LONGEST: usize = 200;
    let words: String = words.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut line = String::new();
    let mut rest = words.as_str();
    while let Some(sign) = rest.chars().next() {
        // How much of the key begins here. The key is plain ASCII, so its pieces end between signs.
        let piece = (PIECE..=rest.len().min(key.len())).take_while(|&length| rest.get(..length).is_some_and(|piece| key.contains(piece))).last();
        let (shown, length) = piece.map_or((None, sign.len_utf8()), |length| (Some("***"), length));
        line.push_str(shown.unwrap_or(&rest[..length]));
        rest = &rest[length..];
    }
    if line.chars().count() > LONGEST {
        line = line.chars().take(LONGEST - 3).chain("...".chars()).collect();
    }
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-proj-0123456789abcdefghij";
    fn asked(status: u16, body: &str) -> Failure {
        read(status, body.as_bytes(), KEY, Some("m"))
    }
    fn checked(status: u16, body: &str) -> Failure {
        read(status, body.as_bytes(), KEY, None)
    }

    #[test]
    fn a_refusal_tells_what_to_mend() {
        let model = r#"{"error":{"message":"The model `m` does not exist","code":"model_not_found"}}"#;
        for (failure, about) in [
            (asked(404, model), (true, false)),
            (asked(400, model), (true, false)),
            (asked(404, ""), (false, true)),
            (checked(404, ""), (false, true)),
            (asked(307, ""), (false, true)),
            (Failure::unavailable(stream::NO_API), (false, true)),
            (Failure::unavailable("Нет связи с сервисом").with_code("no_connection"), (false, true)),
            (Failure::unavailable("Нет связи с сервисом").with_code("timeout"), (false, true)),
            (Failure::unavailable("Не тот").with_code("certificate"), (false, true)),
            (asked(401, ""), (false, false)),
            (asked(503, ""), (false, false)),
            (asked(402, ""), (false, false)),
        ] {
            assert_eq!((is_about_model(&failure), is_about_address(&failure)), about, "{failure:?}");
        }
    }
    #[test]
    fn each_answer_of_a_service_becomes_its_own_refusal() {
        use FailureKind::*;
        // The key.
        for (status, body) in [
            (401, r#"{"error":{"message":"Incorrect API key provided: sk-proj-0123****ghij","code":"invalid_api_key"}}"#),
            (401, r#"{"status":401,"message":"Unauthorized"}"#),
            (401, ""),
            (400, r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}]"#),
            (400, r#"{"code":"invalid-argument","error":"Incorrect API key provided: sk***ij. You can obtain an API key from https://console.x.ai."}"#),
            (403, r#"{"code":403,"reason":"FAILED_TO_AUTH","message":"failed to auth"}"#),
        ] {
            for failure in [asked(status, body), checked(status, body)] {
                assert_eq!((failure.kind, failure.text.as_str(), failure.said), (SignedOut, KEY_REFUSED, None), "{status} {body}");
            }
        }
        // The rights: a check shuts the service, a question does not.
        let forbidden = r#"{"error":{"message":"Country, region, or territory not supported","code":"unsupported_country_region_territory"}}"#;
        for (failure, kind) in [(asked(403, forbidden), Refused), (checked(403, forbidden), Unsuitable)] {
            assert_eq!((failure.kind, failure.code.as_deref()), (kind, Some("unsupported_country_region_territory")));
            assert_eq!(failure.said.as_deref(), Some("Country, region, or territory not supported"));
        }
        // The money: neither a pause nor a repeat helps.
        for (status, body) in [
            (402, ""),
            (402, r#"{"error":{"message":"Insufficient credits. Add more using https://openrouter.ai/credits","code":402}}"#),
            (429, r#"{"error":{"message":"You exceeded your current quota, please check your plan and billing details.","type":"insufficient_quota","code":"insufficient_quota"}}"#),
            (429, r#"{"error":{"code":"1113","message":"Insufficient balance or no resource package. Please recharge."}}"#),
            (400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API."}}"#),
            (403, r#"{"error":{"message":"Access denied, please make sure your account is in good standing.","code":"Arrearage"}}"#),
        ] {
            assert_eq!((asked(status, body).kind, asked(status, body).text.as_str()), (Refused, NO_MONEY), "{status} {body}");
        }
        // The pause.
        for (status, body) in [
            (429, r#"{"error":{"message":"Rate limit reached for requests","code":"rate_limit_exceeded"}}"#),
            (429, r#"[{"error":{"code":429,"message":"You exceeded your current quota, please check your plan and billing details.","status":"RESOURCE_EXHAUSTED"}}]"#),
            (408, ""), (500, "oops"), (502, "<html><h1>Bad Gateway</h1></html>"), (503, ""), (504, ""), (529, r#"{"error":{"type":"overloaded_error","message":"Overloaded"}}"#),
        ] {
            assert_eq!((asked(status, body).kind, checked(status, body).kind), (Unavailable, Unavailable), "{status} {body}");
        }
        assert_eq!(asked(429, "").text, TOO_OFTEN);
        assert_eq!((asked(503, "").text.as_str(), asked(503, "").code.as_deref()), (DOWN, Some("503")));
        // The model and the address.
        for (status, body) in [
            (404, r#"{"error":{"message":"The model `gpt-9` does not exist or you do not have access to it.","code":"model_not_found"}}"#),
            (404, r#"{"error":"model \"llama9\" not found, try pulling it first"}"#),
            (404, r#"{"error":{"code":"DeploymentNotFound","message":"The API deployment for this resource does not exist."}}"#),
            (400, r#"{"error":{"message":"nope/nope is not a valid model ID","code":400}}"#),
        ] {
            assert_eq!((asked(status, body).kind, asked(status, body).text.as_str()), (Refused, NO_MODEL), "{status} {body}");
        }
        for (status, body) in [(404, "<html>Not Found</html>"), (404, r#"{"detail":"Not Found"}"#), (405, "")] {
            assert_eq!((asked(status, body).kind, asked(status, body).text.as_str()), (Refused, NOT_HERE), "{status} {body}");
        }
        for status in [301, 302, 307, 308] {
            assert_eq!((asked(status, "").kind, checked(status, "").kind, asked(status, "").text.as_str()), (Refused, Unsuitable, MOVED));
        }
        // The rest, in the words of the service.
        let other = asked(422, r#"{"detail":[{"type":"missing","loc":["body","x"],"msg":"Field required","input":{"context length":"the words of the conversation"}}]}"#);
        assert_eq!((other.kind, other.text.as_str(), other.said.as_deref(), other.code.as_deref()), (Refused, DECLINED, Some("Field required"), Some("422")));
    }
    #[test]
    fn a_request_longer_than_the_model_is_known_by_the_words_of_each_service() {
        for (status, words) in [
            (400, "This model's maximum context length is 128000 tokens. However, your messages resulted in 130000 tokens."),
            (400, "prompt is too long: 210000 tokens > 200000 maximum"),
            (400, "input length and `max_tokens` exceed context limit: 188240 + 21333 > 200000"),
            (400, "The input token count (1200000) exceeds the maximum number of tokens allowed (1048576)."),
            (400, "Prompt contains 40000 tokens and 0 draft tokens, too large for model with 32768 maximum context length"),
            (400, "the input length exceeds the context length"),
            (400, "the request exceeds the available context size (16384 tokens), try increasing it"),
            (400, "number of input tokens must be no more than 32768, got 40000"),
            (400, "Please reduce the length of the messages or completion."),
            (400, "Range of input length should be [1, 129024]"),
            (400, "Invalid request: Your request exceeded model token limit: 262144"),
            (400, "Prompt exceeds max length"),
            (400, "Input is too long for requested model."),
            (400, "This model's maximum prompt length is 131072 but the request contains 537812 tokens."),
            (422, "Input validation error: `inputs` tokens + `max_new_tokens` must be <= 8193. Given: 9000"),
            (422, "too many tokens: size limit exceeded by 1000 tokens. Try using shorter or fewer inputs"),
            (413, "Request too large for model `x` on tokens per minute (TPM): Limit 6000, Requested 10234, please reduce your message size"),
            (429, "Request too large for gpt-4 on tokens per min (TPM): Limit 10000, Requested 20000. The input or output tokens must be reduced"),
            (413, ""),
        ] {
            let failure = asked(status, &json!({"error":{"message":words}}).to_string());
            assert!(failure.is_too_long(), "{status} {words}: {failure:?}");
        }
        assert!(asked(400, r#"{"error":{"message":"No.","code":"context_length_exceeded"}}"#).is_too_long());
        for words in ["max_tokens is too large: 8192. This model supports at most 4096 completion tokens", "Unsupported parameter: 'reasoning.effort' is not supported with this model."] {
            assert!(!asked(400, &json!({"error":{"message":words}}).to_string()).is_too_long(), "{words}");
        }
        assert!(!asked(429, r#"{"error":{"message":"Rate limit: 100 tokens per minute, context window 8k"}}"#).is_too_long());
    }
    #[test]
    fn a_refusal_of_pictures_is_told_apart() {
        for (status, words) in [
            (404, "No endpoints found that support image input"),
            (500, "image input is not supported - hint: if this is unexpected, you may need to provide the mmproj"),
            (400, "This model does not support images"),
            (400, "Model does not support vision"),
            (422, "llama3 is not a multimodal model"),
        ] {
            assert!(asked(status, &json!({"error":{"message":words}}).to_string()).pictures, "{status} {words}");
        }
        // A server that takes no request of such a size. Without pictures it is the conversation that is too long.
        for (status, body, pictures) in [
            (413, "", true),
            (413, "<html><h1>413 Request Entity Too Large</h1></html>", true),
            (413, r#"{"error":{"message":"Request Entity Too Large","code":"request_too_large"}}"#, true),
            (413, r#"{"error":{"message":"Request too large for model `x` on tokens per minute (TPM): Limit 6000, Requested 10234"}}"#, false),
        ] {
            let failure = asked(status, body);
            assert_eq!((failure.is_too_long(), failure.pictures, is_about_size(&failure)), (true, pictures, true), "{body}");
        }
        let about_size = |words: &str| is_about_size(&asked(400, &json!({"error":{"message":words}}).to_string()));
        assert!(about_size("image exceeds 5 MB maximum: 6291456 bytes > 5242880 bytes") && about_size("Too many images in the request"));
        assert!(!about_size("This model does not support images"));
        // The name of a model is no word about pictures.
        let gone = asked(404, r#"{"error":{"message":"The model `llama-3.2-90b-vision-preview` does not exist or you do not have access to it."}}"#);
        assert_eq!((gone.pictures, gone.text.as_str()), (false, NO_MODEL));
        for status in [408, 425, 502, 503, 504, 529] {
            let busy = asked(status, r#"{"error":{"message":"llama-3.2-90b-vision-preview is currently over capacity. Please try again"}}"#);
            assert!(busy.kind == FailureKind::Unavailable && !busy.pictures, "{status}: a pause says nothing about pictures");
        }
        for (model, told) in [
            ("grok-2-vision", "Model grok-2-vision does not support parameter reasoningEffort."),
            ("meta-llama/Llama-3.2-90B-Vision-Instruct", "reasoning_effort is unknown to llama-3.2-90b-vision-instruct"),
            ("llama3.2-vision:11b", "\"llama3.2-vision\" does not support thinking"),
        ] {
            let of = |words: String| read(400, json!({"error":{"message":words}}).to_string().as_bytes(), KEY, Some(model));
            let failure = of(told.into());
            assert!(failure.simpler && !failure.pictures, "{told}");
            assert!(of(format!("{told} Images are not supported.")).pictures, "{told}");
        }
        assert_eq!(asked(500, r#"{"error":"image input is not supported"}"#).kind, FailureKind::Unavailable, "without pictures it is a failure like any other");
        assert!(!asked(401, r#"{"error":"image"}"#).pictures && !asked(429, r#"{"error":"too many images"}"#).pictures && !asked(400, r#"{"error":"bad"}"#).pictures);
    }
    #[test]
    fn a_question_that_the_filter_stopped_is_not_asked_in_other_words() {
        for (status, body) in [
            (400, r#"{"error":{"message":"The response was filtered due to the prompt triggering Azure OpenAI's content management policy.","code":"content_filter"}}"#),
            (400, r#"{"error":{"message":"Input text data may contain inappropriate content.","code":"data_inspection_failed"}}"#),
            (403, r#"{"error":"Content violates usage guidelines."}"#),
        ] {
            let failure = asked(status, body);
            assert_eq!((failure.kind, failure.text.as_str(), failure.simpler), (FailureKind::Refused, stream::FILTERED, false), "{body}");
            assert_ne!(checked(status, body).text, stream::FILTERED, "a check has no question to stop");
        }
        // Only a request that was not understood may go again in simpler words.
        let simpler = |status: u16| asked(status, r#"{"error":{"message":"Unsupported parameter"}}"#).simpler;
        assert_eq!([400, 422, 403, 404, 409, 413, 429, 500].map(simpler), [true, true, false, false, false, false, false, false]);
    }
    #[test]
    fn the_words_of_a_service_never_carry_the_key() {
        for body in [
            format!(r#"{{"error":{{"message":"Bad request with {KEY} inside"}}}}"#),
            r#"{"error":{"message":"Bad request with proj-0123456789abc inside"}}"#.to_owned(),
        ] {
            let failure = asked(400, &body);
            let said = failure.said.clone().unwrap();
            assert!(said.starts_with("Bad request with ") && said.ends_with(" inside") && !said.contains("0123"), "{said}");
            assert!(String::from(failure.clone()).contains(&said), "the person sees it");
            assert!(!failure.to_string().contains("Bad request"), "the journal does not");
        }
        // Nor does the code, which goes into the journal.
        for code in ["0123456789abcdefghij", "bad_key_0123456789", "BAD_KEY_0123456789ABC"] {
            for failure in [asked(400, &json!({"error":{"code":code,"message":"No"}}).to_string()), checked(403, &json!({"error":{"type":code}}).to_string())] {
                assert!(matches!(failure.code.as_deref(), Some("400" | "403")), "{failure:?}");
            }
        }
        assert_eq!(asked(400, r#"{"error":{"code":"bad_0123456"}}"#).code.as_deref(), Some("bad_0123456"), "seven signs are not a piece of the key yet");
        assert_eq!(asked(400, r#"{"error":{"status":"INVALID_ARGUMENT"}}"#).code.as_deref(), Some("invalid_argument"));
        let long = asked(400, &json!({"error":{"message":format!("Плохо\n\t дело\u{0} {}", "я".repeat(400))}}).to_string()).said.unwrap();
        assert!(long.starts_with("Плохо дело я") && long.ends_with("...") && long.chars().count() == 200, "{long}");
        assert_eq!(asked(400, "<!DOCTYPE html><html><body>Nginx</body></html>").said, None);
        assert_eq!(asked(400, "just words").said.as_deref(), Some("just words"));
        assert_eq!(asked(400, r#"{"error":{"message":"{\"error\":{\"message\":\"inside\"}}"}}"#).said.as_deref(), Some("inside"));
        assert_eq!(asked(400, r#"{"object":"error","message":{"detail":[{"msg":"deep"}]}}"#).said.as_deref(), Some("deep"));
        assert_eq!(asked(400, r#"{"errors":[{"code":7003,"message":"No route"}],"success":false}"#).said.as_deref(), Some("No route"));
        assert_eq!(asked(400, r#"{"error":"Bad Request","message":"Human words"}"#).said.as_deref(), Some("Human words"));
    }
}
