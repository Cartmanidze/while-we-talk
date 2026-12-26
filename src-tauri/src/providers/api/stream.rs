//! An answer as it comes, piece by piece: its words, the count of its tokens and whether it is whole.

use super::*;
use serde_json::Map;

pub(super) const BROKEN: &str = "Сервис оборвал ответ на середине";
pub(super) const CUT: &str = "Ответ упёрся в предел длины и оборвался";
pub(super) const CUT_CODE: &str = "answer_cut";
pub(super) const EMPTY: &str = "Модель вернула пустой ответ. Попробуй ещё раз или выбери другую";
pub(super) const EMPTY_CODE: &str = "answer_empty";
pub(super) const FILTERED: &str = "Сервис не дал ответить: сработал его фильтр";
/// A page of the network of a hotel or of a site, in place of an answer.
pub(super) const NO_API: &str = "По этому адресу отвечает не API. Проверь адрес и подключение к сети";

/// Thoughts are long, and most services send them too, a few words with a kilobyte around them. Nobody keeps them.
const LONGEST_STREAM: usize = 64_000_000;
const LONGEST_EVENT: usize = 1_000_000;
const LONGEST_ANSWER: usize = 200_000;

/// What one event of an answer brought.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Step {
    pub text: String,
    /// Under the names that `input_tokens` knows.
    pub usage: Map<String, Value>,
    /// The service has said that the answer is whole.
    pub finished: bool,
    /// Nothing comes after it.
    pub closed: bool,
}
impl Step {
    pub fn said(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}
pub(super) fn counted(input: Option<&Value>, output: Option<&Value>) -> Map<String, Value> {
    let numbers = [("input_tokens", input), ("output_tokens", output)];
    numbers.into_iter().filter_map(|(name, number)| Some((name.to_owned(), number.filter(|number| number.is_u64())?.clone()))).collect()
}
/// The words of a piece. Some services send them in parts, with the thoughts among them.
pub(super) fn words_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let spoken = parts.iter().filter(|part| matches!(part["type"].as_str(), None | Some("text" | "output_text" | "refusal")));
            spoken.filter_map(|part| part["text"].as_str().or(part["refusal"].as_str())).collect()
        }
        _ => String::new(),
    }
}
/// Whether the answer is good, by the word a service gives for its end. Each has words of its own.
pub(super) fn ending(reason: &str) -> Result<(), Failure> {
    let reason = reason.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| reason.contains(part));
    if has(&["context"]) {
        Err(Failure::too_long())
    } else if has(&["length", "max_tokens", "max_output", "incomplete"]) {
        Err(Failure::refused(CUT).with_code(CUT_CODE))
    } else if has(&["filter", "safety", "refusal", "blacklist", "whitelist", "blocklist", "prohibited", "sensitive", "recitation", "spii", "language"]) {
        Err(Failure::refused(FILTERED).with_code(&reason))
    } else if has(&["error", "abort", "fail", "cancel", "timeout", "insufficient", "malformed", "unexpected", "other"]) {
        Err(Failure::unavailable(BROKEN).with_code(&reason))
    } else {
        Ok(())
    }
}

/// Thoughts that a model writes into the answer itself, at its very beginning.
enum Thoughts {
    /// It is not clear yet: what has come so far.
    Beginning(String),
    /// They go on until this sign. The end of what has come: the sign may come in pieces.
    Inside(&'static str, String),
    /// They are over, and no word of the answer has come after them.
    After,
    Over,
}
const THOUGHTS: [(&str, &str); 4] = [("<think>", "</think>"), ("<thinking>", "</thinking>"), ("<thought>", "</thought>"), ("[THINK]", "[/THINK]")];
impl Thoughts {
    /// What of `piece` belongs to the answer.
    fn pass(&mut self, piece: &str) -> String {
        match self {
            _ if piece.is_empty() => String::new(),
            Self::Beginning(held) => {
                held.push_str(piece);
                let begun = held.trim_start();
                if let Some((open, close)) = THOUGHTS.iter().find(|(open, _)| begun.starts_with(open)) {
                    let rest = begun[open.len()..].to_owned();
                    *self = Self::Inside(close, String::new());
                    return self.pass(&rest);
                }
                if begun.is_empty() || THOUGHTS.iter().any(|(open, _)| open.starts_with(begun)) {
                    return String::new();
                }
                let held = std::mem::take(held);
                *self = Self::Over;
                held
            }
            Self::Inside(close, end) => {
                end.push_str(piece);
                let Some(at) = end.find(*close) else {
                    let useless = (end.len().saturating_sub(close.len())..=end.len()).find(|&at| end.is_char_boundary(at)).unwrap_or(0);
                    end.drain(..useless);
                    return String::new();
                };
                let rest = end[at + close.len()..].to_owned();
                *self = Self::After;
                self.pass(&rest)
            }
            Self::After => {
                let rest = piece.trim_start();
                if !rest.is_empty() {
                    *self = Self::Over;
                }
                rest.to_owned()
            }
            Self::Over => piece.to_owned(),
        }
    }
    /// What was held back, when the answer is over before it became clear.
    fn rest(&mut self) -> String {
        if let Self::Beginning(held) = self { std::mem::take(held) } else { String::new() }
    }
}

pub(super) struct Reader {
    format: Format,
    /// To cut it out of what the service says about a failure.
    key: String,
    model: String,
    /// The line that has not ended.
    line: Vec<u8>,
    /// The event that is not whole yet.
    event: String,
    received: usize,
    /// A page of a site came in place of an answer. Whatever its lines look like, there is no answer in it.
    page: bool,
    thoughts: Thoughts,
    text: String,
    usage: Map<String, Value>,
    finished: bool,
    closed: bool,
}
impl Reader {
    pub fn new(format: Format, key: &str, model: &str) -> Self {
        Self {
            format,
            key: key.to_owned(),
            model: model.to_owned(),
            line: Vec::new(),
            event: String::new(),
            received: 0,
            page: false,
            thoughts: Thoughts::Beginning(String::new()),
            text: String::new(),
            usage: Map::new(),
            finished: false,
            closed: false,
        }
    }
    /// The service has said that the answer is whole. A count of its tokens may still come.
    pub fn finished(&self) -> bool {
        self.finished
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
    /// The words that came with these bytes.
    pub fn push(&mut self, bytes: &[u8], words: &mut Vec<String>) -> Result<(), Failure> {
        self.received += bytes.len();
        if self.received > LONGEST_STREAM {
            return Err(Failure::refused("Ответ модели превысил допустимый размер"));
        }
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = String::from_utf8(std::mem::take(&mut self.line)).or_unavailable("Ответ содержит неверный UTF-8")?;
                self.read(line.trim(), words)?;
            }
        }
        if self.line.len() + self.event.len() > LONGEST_EVENT {
            return Err(Failure::refused("Фрагмент ответа слишком большой"));
        }
        Ok(())
    }
    /// The stream is over. Its last line may have come without an end.
    pub fn end(&mut self, words: &mut Vec<String>) -> Result<(), Failure> {
        match self.push(b"\n\n", words) {
            Err(_) if self.finished => Ok(()),
            pushed => pushed,
        }
    }
    /// The lines of a stream carry the events after `data:`, those of Ollama are the events themselves.
    fn read(&mut self, line: &str, words: &mut Vec<String>) -> Result<(), Failure> {
        if self.closed || self.page {
            return Ok(());
        }
        match line.strip_prefix("data:").map(str::trim_start) {
            Some("[DONE]") => {
                (self.finished, self.closed) = (true, true);
                let rest = self.thoughts.rest();
                return self.add(rest, words);
            }
            Some(data) if data.starts_with('{') || !self.event.is_empty() => self.event.push_str(data),
            None if line.starts_with('{') => self.event.push_str(line),
            // An event ends with an empty line. This one did not come whole.
            None if line.is_empty() && !self.event.is_empty() => return Err(Failure::unavailable(BROKEN)),
            None => {
                self.page |= line.starts_with('<') && self.text.is_empty();
                return Ok(());
            }
            Some(_) => return Ok(()),
        }
        match serde_json::from_str(&self.event) {
            Ok(event) => {
                self.event.clear();
                self.take(&event, words).map(|_| ())
            }
            // It goes on in the next line.
            Err(error) if error.is_eof() => {
                self.event.push('\n');
                Ok(())
            }
            Err(_) => Err(Failure::unavailable("Сервис прислал непонятный ответ")),
        }
    }
    /// Whether the event was one of this format.
    fn take(&mut self, event: &Value, words: &mut Vec<String>) -> Result<bool, Failure> {
        if let Some(failure) = refusal::inside(event, &self.key, &self.model) {
            // Whoever has begun to answer has understood the request.
            return Err(Failure { simpler: failure.simpler && self.text.is_empty(), ..failure });
        }
        let step = self.format.step(event)?;
        let known = step != Step::default();
        self.usage.extend(step.usage);
        let mut text = self.thoughts.pass(&step.text);
        if step.finished {
            text += &self.thoughts.rest();
        }
        self.finished |= step.finished;
        self.closed |= step.closed;
        self.add(text, words)?;
        Ok(known)
    }
    fn add(&mut self, text: String, words: &mut Vec<String>) -> Result<(), Failure> {
        self.text.push_str(&text);
        if self.text.len() > LONGEST_ANSWER {
            return Err(Failure::refused("Ответ модели слишком длинный"));
        }
        if !text.is_empty() {
            words.push(text);
        }
        Ok(())
    }
    /// An answer that came at once, though it was asked for in pieces.
    pub fn whole(mut self, answer: &Value) -> Result<(String, Value), Failure> {
        let events = answer.as_array().map_or(std::slice::from_ref(answer), Vec::as_slice);
        let mut known = false;
        for event in events {
            known |= self.take(event, &mut Vec::new())?;
        }
        if !known {
            return Err(Failure::unavailable(NO_API));
        }
        self.finished = true;
        self.finish()
    }
    /// The answer and the count of its tokens, if the service has said that it is whole.
    pub fn finish(self) -> Result<(String, Value), Failure> {
        if !self.finished {
            return Err(Failure::unavailable(if self.page { NO_API } else { BROKEN }));
        }
        let mut text = self.text;
        // The beginning of the thoughts was in the question itself, so only their end has come.
        if let Some((before, after)) = text.split_once("</think>") {
            if !before.contains("<think>") && !after.trim().is_empty() {
                text = after.trim_start().to_owned();
            }
        }
        if text.trim().is_empty() {
            return Err(Failure::refused(EMPTY).with_code(EMPTY_CODE));
        }
        Ok((text, Value::Object(self.usage)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-0123456789";
    /// The same answer as each service sends it: thoughts that are not for the person, then "Привет, мир!" and a count of tokens.
    fn answers() -> Vec<(Format, String)> {
        let data = |events: &[Value]| events.iter().map(|event| format!("data: {event}\n\n")).collect::<String>();
        let named = |name: &str, events: &[Value]| events.iter().map(|event| format!("event: {}\r\ndata: {event}\r\n\r\n", event[name].as_str().unwrap())).collect::<String>();
        let chat = |delta: Value, reason: Value| json!({"id":"1","object":"chat.completion.chunk","choices":[{"index":0,"delta":delta,"finish_reason":reason}],"usage":null});
        let usage = json!({"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15,"prompt_tokens_details":{"cached_tokens":0}}});
        vec![
            (Format::OpenaiChat, format!(": OPENROUTER PROCESSING\n\n{}data: [DONE]\n\n", data(&[
                chat(json!({"role":"assistant","content":""}), Value::Null),
                chat(json!({"content":null,"reasoning_content":"Думаю"}), Value::Null),
                chat(json!({"content":"","reasoning":"Думаю","reasoning_details":[{"text":"Думаю"}]}), Value::Null),
                chat(json!({"content":[{"type":"thinking","thinking":[{"type":"text","text":"Думаю"}]}]}), Value::Null),
                chat(json!({"content":"Привет, "}), Value::Null),
                chat(json!({"content":[{"type":"text","text":"мир!"}]}), Value::Null),
                chat(json!({}), json!("stop")),
                usage.clone(),
            ]))),
            (Format::Gigachat, format!("{}data: [DONE]\n\n", data(&[
                chat(json!({"role":"assistant","content":"Привет, "}), Value::Null),
                json!({"choices":[{"index":0,"delta":{"content":"мир!"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":3}}),
            ]))),
            (Format::OpenaiResponses, named("type", &[
                json!({"type":"response.created","response":{"id":"r","status":"in_progress","error":null}}),
                json!({"type":"response.reasoning_summary_text.delta","delta":"Думаю"}),
                json!({"type":"response.output_text.delta","delta":"Привет, "}),
                json!({"type":"response.output_text.delta","delta":"мир!"}),
                json!({"type":"response.output_text.done","text":"Привет, мир!"}),
                json!({"type":"response.completed","response":{"status":"completed","error":null,"usage":{"input_tokens":12,"output_tokens":3,"total_tokens":15}}}),
            ])),
            (Format::Anthropic, named("type", &[
                json!({"type":"message_start","message":{"id":"m","content":[],"usage":{"input_tokens":12,"cache_read_input_tokens":0,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
                json!({"type":"ping"}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Думаю"}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQB"}}),
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Привет, "}}),
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"мир!"}}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":3}}),
                json!({"type":"message_stop"}),
            ])),
            (Format::GoogleInteractions, format!("{}event: done\ndata: [DONE]\n\n", named("event_type", &[
                json!({"event_type":"interaction.created","interaction":{"id":"v1","status":"in_progress"}}),
                json!({"event_type":"step.start","index":0,"step":{"type":"thought"}}),
                json!({"event_type":"step.delta","index":0,"delta":{"type":"thought_summary","content":{"type":"text","text":"Думаю"}}}),
                json!({"event_type":"step.delta","index":1,"delta":{"type":"text","text":"Привет, "}}),
                json!({"event_type":"step.delta","index":1,"delta":{"type":"text","text":"мир!"}}),
                json!({"event_type":"interaction.completed","interaction":{"id":"v1","status":"completed","usage":{"total_input_tokens":12,"total_output_tokens":3,"total_thought_tokens":0}}}),
            ]))),
            (Format::GoogleGenerate, data(&[
                json!({"candidates":[{"content":{"parts":[{"text":"Думаю","thought":true}],"role":"model"},"index":0}]}),
                json!({"candidates":[{"content":{"parts":[{"text":"Привет, "}],"role":"model"},"index":0}]}),
                json!({"candidates":[{"content":{"parts":[{"text":"мир!"}],"role":"model"},"finishReason":"STOP","index":0}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":3}}),
            ])),
            (Format::Ollama, [
                json!({"model":"m","message":{"role":"assistant","content":"","thinking":"Думаю"},"done":false}),
                json!({"model":"m","message":{"role":"assistant","content":"Привет, "},"done":false}),
                json!({"model":"m","message":{"role":"assistant","content":"мир!"},"done":false}),
                json!({"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3}),
            ].iter().map(|row| format!("{row}\n")).collect()),
            (Format::Cohere, named("type", &[
                json!({"type":"message-start","id":"1","delta":{"message":{"role":"assistant","content":[]}}}),
                json!({"type":"content-delta","index":0,"delta":{"message":{"content":{"thinking":"Думаю"}}}}),
                json!({"type":"content-start","index":1,"delta":{"message":{"content":{"type":"text","text":""}}}}),
                json!({"type":"content-delta","index":1,"delta":{"message":{"content":{"text":"Привет, "}}}}),
                json!({"type":"content-delta","index":1,"delta":{"message":{"content":{"text":"мир!"}}}}),
                json!({"type":"content-end","index":1}),
                json!({"type":"message-end","delta":{"finish_reason":"COMPLETE","usage":{"billed_units":{"input_tokens":1},"tokens":{"input_tokens":12,"output_tokens":3}}}}),
            ])),
        ]
    }
    fn push(reader: &mut Reader, piece: &[u8]) -> Result<(), Failure> {
        reader.push(piece, &mut Vec::new())
    }
    fn read(format: Format, stream: &[u8], step: usize) -> Result<(String, Value), Failure> {
        let mut reader = Reader::new(format, KEY, "m");
        let mut shown = Vec::new();
        for piece in stream.chunks(step) {
            reader.push(piece, &mut shown)?;
        }
        reader.end(&mut shown)?;
        let (text, usage) = reader.finish()?;
        assert_eq!(shown.concat(), text, "the person sees what is kept");
        Ok((text, usage))
    }

    #[test]
    fn each_answer_is_read_from_pieces_cut_anywhere() {
        for (format, stream) in answers() {
            for step in [1, 7, 100_000] {
                let (text, usage) = read(format, stream.as_bytes(), step).unwrap_or_else(|failure| panic!("{format:?} {step}: {failure:?}"));
                assert_eq!(text, "Привет, мир!", "{format:?} {step}");
                assert_eq!((input_tokens(&usage), usage["output_tokens"].as_u64()), (12, Some(3)), "{format:?} {step}: {usage}");
            }
        }
    }
    #[test]
    fn an_answer_is_whole_only_when_the_service_says_so() {
        for (format, stream) in answers() {
            // The connection breaks off before the end, between two events.
            let end = match format {
                Format::Ollama => stream.trim_end().rfind('\n').unwrap() + 1,
                Format::GoogleGenerate | Format::Gigachat => stream.rfind("мир!").unwrap(),
                Format::Anthropic => stream.find("event: message_delta").unwrap(),
                Format::OpenaiChat => stream.rfind("\"stop\"").unwrap(),
                _ => stream.find("completed").or(stream.find("event: message-end")).unwrap(),
            };
            let broken = read(format, stream.as_bytes()[..end].into(), 1000).unwrap_err();
            assert_eq!((broken.kind, broken.text.as_str()), (FailureKind::Unavailable, BROKEN), "{format:?}");
            assert_eq!(read(format, b"", 1).unwrap_err().text, BROKEN, "{format:?}");
        }
        // The last line may come without its end.
        for (format, stream) in answers() {
            assert!(read(format, stream.trim_end().as_bytes(), 1000).is_ok(), "{format:?}");
        }
        // What breaks off after the end takes nothing away.
        let after = [answers()[0].1.split(r#"data: {"choices":[]"#).next().unwrap(), r#"data: {"choices":[],"usa"#].concat();
        assert_eq!(read(Format::OpenaiChat, after.as_bytes(), 1000).unwrap().0, "Привет, мир!");
    }
    #[test]
    fn an_end_that_is_no_end_is_a_failure() {
        let of = |format, event: Value| {
            let mut reader = Reader::new(format, KEY, "m");
            let pushed = push(&mut reader, format!("data: {event}\n\n").as_bytes());
            pushed.and_then(|_| reader.finish()).unwrap_err()
        };
        let chat = |reason: &str| of(Format::OpenaiChat, json!({"choices":[{"delta":{"content":"Нач"},"finish_reason":reason}]}));
        for cut in [
            chat("length"), chat("model_length"),
            of(Format::Gigachat, json!({"choices":[{"delta":{"content":"Нач"},"finish_reason":"length"}]})),
            of(Format::OpenaiResponses, json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}})),
            of(Format::Anthropic, json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}})),
            of(Format::GoogleInteractions, json!({"event_type":"interaction.completed","interaction":{"status":"incomplete"}})),
            of(Format::GoogleGenerate, json!({"candidates":[{"content":{"parts":[{"text":"Нач"}]},"finishReason":"MAX_TOKENS"}]})),
            of(Format::Ollama, json!({"message":{"content":"Нач"},"done":true,"done_reason":"length"})),
            of(Format::Cohere, json!({"type":"message-end","delta":{"finish_reason":"MAX_TOKENS"}})),
        ] {
            assert_eq!((cut.kind, cut.text.as_str(), cut.code.as_deref()), (FailureKind::Refused, CUT, Some(CUT_CODE)));
        }
        for filtered in [
            chat("content_filter"), chat("sensitive"), chat("response_blacklist"), chat("request_filter"),
            of(Format::OpenaiResponses, json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"content_filter"}}})),
            of(Format::Anthropic, json!({"type":"message_delta","delta":{"stop_reason":"refusal"}})),
            of(Format::GoogleGenerate, json!({"candidates":[{"finishReason":"SAFETY"}]})),
            of(Format::GoogleGenerate, json!({"promptFeedback":{"blockReason":"PROHIBITED_CONTENT"}})),
        ] {
            assert_eq!((filtered.kind, filtered.text.as_str()), (FailureKind::Refused, FILTERED));
        }
        for broken in [
            chat("error"), chat("insufficient_system_resource"), chat("network_error"), chat("abort"),
            of(Format::GoogleInteractions, json!({"event_type":"interaction.completed","interaction":{"status":"failed"}})),
            of(Format::Cohere, json!({"type":"message-end","delta":{"finish_reason":"TIMEOUT"}})),
        ] {
            assert_eq!((broken.kind, broken.text.as_str()), (FailureKind::Unavailable, BROKEN));
        }
        assert!(chat("model_context_window_exceeded").is_too_long(), "a shorter request leaves room for the answer");
        // A service has its own word for a good end.
        for good in ["stop", "eos", "end_turn", "COMPLETE", "tool_calls"] {
            let event = json!({"choices":[{"delta":{"content":"Да"},"finish_reason":good}]});
            assert_eq!(read(Format::OpenaiChat, format!("data: {event}\n\n").as_bytes(), 100).unwrap().0, "Да", "{good}");
        }
        let empty = json!({"choices":[{"delta":{"content":" \n"},"finish_reason":"stop"}]});
        let empty = of(Format::OpenaiChat, empty);
        assert_eq!((empty.kind, empty.code.as_deref()), (FailureKind::Refused, Some(EMPTY_CODE)));
    }
    #[test]
    fn a_failure_in_the_middle_of_an_answer_is_told_by_its_kind() {
        let of = |format, line: &str| push(&mut Reader::new(format, KEY, "m"), format!("{line}\n\n").as_bytes()).unwrap_err();
        use FailureKind::*;
        for (failure, kind, said) in [
            (of(Format::OpenaiChat, r#"data: {"error":{"code":502,"message":"Provider disconnected"},"choices":[{"delta":{"content":""},"finish_reason":"error"}]}"#), Unavailable, Some("Provider disconnected")),
            (of(Format::OpenaiChat, r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error"}}"#), Unavailable, Some("Rate limit reached")),
            (of(Format::OpenaiChat, r#"data: {"choices":[],"base_resp":{"status_code":1008,"status_msg":"insufficient balance"}}"#), Refused, Some("insufficient balance")),
            (of(Format::OpenaiResponses, r#"data: {"type":"response.failed","response":{"status":"failed","error":{"code":"server_error","message":"Sorry"}}}"#), Unavailable, Some("Sorry")),
            (of(Format::OpenaiResponses, r#"data: {"type":"error","code":"invalid_prompt","message":"No"}"#), Refused, Some("No")),
            (of(Format::Anthropic, r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#), Unavailable, Some("Overloaded")),
            (of(Format::GoogleInteractions, r#"data: {"event_type":"error","error":{"code":"permission_denied","message":"No right"}}"#), Refused, Some("No right")),
            (of(Format::GoogleGenerate, r#"data: {"error":{"code":503,"message":"Busy","status":"UNAVAILABLE"}}"#), Unavailable, Some("Busy")),
            (of(Format::Ollama, r#"{"error":"an error was encountered while running the model: sk-0123456789"}"#), Unavailable, Some("an error was encountered while running the model: ***")),
        ] {
            assert_eq!((failure.kind, failure.said.as_deref()), (kind, said), "{failure:?}");
        }
        assert!(of(Format::Ollama, r#"{"error":"the input length exceeds the context length"}"#).is_too_long());
        assert!(of(Format::OpenaiResponses, r#"data: {"type":"response.failed","response":{"error":{"code":"context_length_exceeded","message":"Your input exceeds"}}}"#).is_too_long());
        assert_eq!(of(Format::Anthropic, r#"data: {"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).kind, SignedOut);
    }
    #[test]
    fn thoughts_written_into_the_text_are_left_out() {
        let of = |text: &str, step: usize| {
            let signs: Vec<char> = text.chars().collect();
            let events: String = signs.chunks(step).map(|piece| format!("data: {}\n\n", json!({"choices":[{"delta":{"content":piece.iter().collect::<String>()}}]}))).collect();
            read(Format::OpenaiChat, format!("{events}data: {}\n\n", json!({"choices":[{"delta":{},"finish_reason":"stop"}]})).as_bytes(), 1000)
        };
        for step in [1, 3, 1000] {
            for (said, shown) in [
                ("<think>Думаю: </thin</think>\n\n Привет", "Привет"),
                ("\n<think>\n</think>Привет", "Привет"),
                ("<thinking>Думаю</thinking>Привет", "Привет"),
                ("[THINK]Думаю[/THINK]Привет", "Привет"),
                ("Привет <think>мир</think>", "Привет <think>мир</think>"),
                ("<think", "<think"),
                ("<b>Привет</b>", "<b>Привет</b>"),
            ] {
                assert_eq!(of(said, step).unwrap().0, shown, "{said} {step}");
            }
            assert_eq!(of("<think>Думаю и думаю", step).unwrap_err().code.as_deref(), Some(EMPTY_CODE), "{step}");
        }
    }
    #[test]
    fn thoughts_without_their_beginning_are_cut_off_in_the_end() {
        // The beginning of the thoughts was in the question itself, so only their end comes.
        let mut reader = Reader::new(Format::OpenaiChat, KEY, "m");
        push(&mut reader, format!("data: {}\n\n", json!({"choices":[{"delta":{"content":"Думаю.\n</think>\n\nПривет"},"finish_reason":"stop"}]})).as_bytes()).unwrap();
        assert_eq!(reader.finish().unwrap().0, "Привет");
    }
    #[test]
    fn an_answer_that_came_whole_is_read_too() {
        for (format, answer) in [
            (Format::OpenaiChat, json!({"choices":[{"message":{"role":"assistant","content":"Привет, мир!","reasoning_content":"Думаю"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":3}})),
            (Format::OpenaiChat, json!({"choices":[{"message":{"content":"<think>Думаю</think>Привет, мир!"}}],"usage":{"prompt_tokens":12,"completion_tokens":3}})),
            (Format::OpenaiResponses, json!({"object":"response","status":"completed","error":null,"output":[{"type":"reasoning","summary":[{"type":"summary_text","text":"Думаю"}]},{"type":"message","content":[{"type":"output_text","text":"Привет, мир!"}]}],"usage":{"input_tokens":12,"output_tokens":3}})),
            (Format::Anthropic, json!({"type":"message","content":[{"type":"thinking","thinking":"Думаю"},{"type":"text","text":"Привет, мир!"}],"stop_reason":"end_turn","usage":{"input_tokens":12,"output_tokens":3}})),
            (Format::GoogleInteractions, json!({"id":"v1","status":"completed","steps":[{"type":"thought","summary":[{"type":"text","text":"Думаю"}]},{"type":"model_output","content":[{"type":"text","text":"Привет, мир!"}]}],"usage":{"total_input_tokens":12,"total_output_tokens":3}})),
            (Format::GoogleGenerate, json!([{"candidates":[{"content":{"parts":[{"text":"Привет, "}]}}]},{"candidates":[{"content":{"parts":[{"text":"мир!"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":3}}])),
            (Format::Ollama, json!({"message":{"content":"Привет, мир!","thinking":"Думаю"},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3})),
            (Format::Cohere, json!({"id":"1","finish_reason":"COMPLETE","message":{"role":"assistant","content":[{"type":"thinking","thinking":"Думаю"},{"type":"text","text":"Привет, мир!"}]},"usage":{"tokens":{"input_tokens":12,"output_tokens":3}}})),
        ] {
            let (text, usage) = Reader::new(format, KEY, "m").whole(&answer).unwrap_or_else(|failure| panic!("{format:?}: {failure:?}"));
            assert_eq!((text.as_str(), input_tokens(&usage), usage["output_tokens"].as_u64()), ("Привет, мир!", 12, Some(3)), "{format:?}");
        }
        let cut = json!({"choices":[{"message":{"content":"Нач"},"finish_reason":"length"}]});
        assert_eq!(Reader::new(Format::OpenaiChat, KEY, "m").whole(&cut).unwrap_err().text, CUT);
        let refused = json!({"error":{"message":"Insufficient balance"}});
        assert_eq!(Reader::new(Format::OpenaiChat, KEY, "m").whole(&refused).unwrap_err().kind, FailureKind::Refused);
        for strange in [json!({}), json!([]), json!("Привет"), json!({"object":"list","data":[]})] {
            assert_eq!(Reader::new(Format::OpenaiChat, KEY, "m").whole(&strange).unwrap_err().text, NO_API, "{strange}");
        }
    }
    #[test]
    fn an_endless_answer_is_stopped() {
        let piece = format!("data: {}\n\n", json!({"choices":[{"delta":{"content":"а".repeat(40_000)}}]}));
        let mut reader = Reader::new(Format::OpenaiChat, KEY, "m");
        let failure = (0..10).find_map(|_| push(&mut reader, piece.as_bytes()).err()).unwrap();
        assert_eq!(failure.kind, FailureKind::Refused);
        let mut reader = Reader::new(Format::OpenaiChat, KEY, "m");
        assert!((0..20).any(|_| push(&mut reader, &[b'x'; 100_000]).is_err()), "a line without an end");
        // Thoughts are long, and nobody keeps them.
        let thought = format!("data: {}\n\n", json!({"choices":[{"delta":{"reasoning_content":"а".repeat(400)}}]}));
        let mut reader = Reader::new(Format::OpenaiChat, KEY, "m");
        let mut words = Vec::new();
        for _ in 0..10_000 {
            reader.push(thought.as_bytes(), &mut words).unwrap();
        }
        assert!(words.is_empty());
    }
    #[test]
    fn an_event_may_take_several_lines() {
        let event = "event: message\nid: 7\ndata: {\"choices\":[{\"delta\":\ndata: {\"content\":\"Да\"},\ndata: \"finish_reason\":\"stop\"}]}\n\ndata: ping\n\n";
        assert_eq!(read(Format::OpenaiChat, event.as_bytes(), 5).unwrap().0, "Да");
        // The next event does not mend one that is not whole.
        let torn = "data: {\"choices\":[{\"delta\":\n\ndata: {\"content\":\"Да\"},\"finish_reason\":\"stop\"}]}\n\n";
        assert_eq!(read(Format::OpenaiChat, torn.as_bytes(), 5).unwrap_err().text, BROKEN);
    }
    #[test]
    fn what_is_not_an_answer_at_all_is_named() {
        for page in ["<html><body>Login to the Wi-Fi</body></html>", "<html>\n<style>\nbody\n{\n  margin: 0;\n}\n\n</style>", "<script>\nsend({\n  data: {\n    a: 1\n  }\n\n})"] {
            for step in [1, 1000] {
                assert_eq!(read(Format::OpenaiChat, page.as_bytes(), step).unwrap_err().text, NO_API, "{page}");
            }
        }
        assert_eq!(read(Format::OpenaiChat, b"data: {broken json}\n\n", 1000).unwrap_err().kind, FailureKind::Unavailable);
    }
}
