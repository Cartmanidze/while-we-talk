//! The second version of the chat of Cohere.

use super::stream::{counted, ending, words_of, Step};
use super::*;

pub(super) fn call(ask: &Ask) -> (String, Value) {
    let messages = json!([{"role":"system","content":ask.instructions}, {"role":"user","content":openai::content(ask)}]);
    ("/v2/chat".into(), json!({"model":ask.model,"stream":true,"messages":messages}))
}
pub(super) fn step(event: &Value) -> Result<Step, Failure> {
    let end = match event["type"].as_str() {
        Some("content-start" | "content-delta") => return Ok(Step::said(words_of(&event["delta"]["message"]["content"]["text"]))),
        Some("message-end") => &event["delta"],
        // The answer that came whole.
        None if event["message"].is_object() => event,
        _ => return Ok(Step::default()),
    };
    end["finish_reason"].as_str().map_or(Ok(()), ending)?;
    let usage = counted(end.pointer("/usage/tokens/input_tokens"), end.pointer("/usage/tokens/output_tokens"));
    Ok(Step { text: words_of(&end["message"]["content"]), usage, finished: true, closed: true })
}
