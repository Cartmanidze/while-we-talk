//! The Messages format of Anthropic, which many services speak beside their own.

use super::stream::{ending, words_of, Step};
use super::*;

/// How long an answer to ask for: the format does not go without it. The thoughts count too.
pub(super) const LONGEST: u32 = 16_000;
/// Every model writes that much.
const LONGEST_FOR_ALL: u32 = 4096;

pub(super) fn call(ask: &Ask) -> (String, Value) {
    let pictures = ask.images.iter().map(|image| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":image}}));
    let content: Value = std::iter::once(json!({"type":"text","text":ask.prompt})).chain(pictures).collect();
    let longest = if ask.plain { LONGEST_FOR_ALL } else { ask.longest.unwrap_or(LONGEST) };
    let body = json!({"model":ask.model,"stream":true,"max_tokens":longest,"system":ask.instructions,"messages":[{"role":"user","content":content}]});
    ("/v1/messages".into(), body)
}
pub(super) fn step(event: &Value) -> Result<Step, Failure> {
    let counted = |usage: Option<&Value>| match usage_numbers(usage.unwrap_or(&Value::Null)) {
        Value::Object(usage) => usage,
        _ => Default::default(),
    };
    let stopped = |reason: &Value| reason.as_str().map_or(Ok(false), |reason| ending(reason).map(|()| true));
    Ok(match event["type"].as_str() {
        Some("message_start") => Step { usage: counted(event.pointer("/message/usage")), ..Step::default() },
        Some("content_block_start") if event["content_block"]["type"] == "text" => Step::said(words_of(&event["content_block"]["text"])),
        Some("content_block_delta") if event["delta"]["type"] == "text_delta" => Step::said(words_of(&event["delta"]["text"])),
        Some("message_delta") => Step { usage: counted(event.get("usage")), finished: stopped(&event["delta"]["stop_reason"])?, ..Step::default() },
        Some("message_stop") => Step { finished: true, closed: true, ..Step::default() },
        // The answer that came whole.
        Some("message") => {
            stopped(&event["stop_reason"])?;
            Step { text: words_of(&event["content"]), usage: counted(event.get("usage")), finished: true, closed: true }
        }
        _ => Step::default(),
    })
}
