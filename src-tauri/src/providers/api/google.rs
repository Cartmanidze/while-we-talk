//! The two formats of Google: Interactions, where its new models come first, and generateContent, which others speak too.

use super::stream::{counted, ending, words_of, Step};
use super::*;

pub(super) fn interactions_call(ask: &Ask) -> (String, Value) {
    let pictures = ask.images.iter().map(|image| json!({"type":"image","mime_type":"image/png","data":image}));
    let input: Value = std::iter::once(json!({"type":"text","text":ask.prompt})).chain(pictures).collect();
    // Without `store` Google keeps every question for weeks.
    let body = json!({"model":ask.model,"stream":true,"store":false,"system_instruction":ask.instructions,"input":input});
    ("/interactions?alt=sse".into(), body)
}
pub(super) fn interactions_step(event: &Value) -> Result<Step, Failure> {
    match event["event_type"].as_str() {
        Some("step.delta") if event["delta"]["type"] == "text" => Ok(Step::said(words_of(&event["delta"]["text"]))),
        // Its words have come before, piece by piece.
        Some("interaction.completed") => Ok(Step { text: String::new(), ..interaction(&event["interaction"])? }),
        None if event["steps"].is_array() || event["object"] == "interaction" => interaction(event),
        _ => Ok(Step::default()),
    }
}
fn interaction(told: &Value) -> Result<Step, Failure> {
    told["status"].as_str().filter(|status| *status != "completed").map_or(Ok(()), ending)?;
    let said = told["steps"].as_array().into_iter().flatten().filter(|step| step["type"] == "model_output");
    Ok(Step {
        text: said.map(|step| words_of(&step["content"])).collect(),
        usage: counted(told.pointer("/usage/total_input_tokens"), told.pointer("/usage/total_output_tokens")),
        finished: true,
        closed: true,
    })
}

pub(super) fn generate_call(ask: &Ask) -> (String, Value) {
    let pictures = ask.images.iter().map(|image| json!({"inlineData":{"mimeType":"image/png","data":image}}));
    let parts: Value = std::iter::once(json!({"text":ask.prompt})).chain(pictures).collect();
    let body = json!({"system_instruction":{"parts":[{"text":ask.instructions}]},"contents":[{"role":"user","parts":parts}]});
    (format!("/models/{}:streamGenerateContent?alt=sse", in_path(ask.model)), body)
}
/// The name of a model goes into the address, and it may have any signs in it.
fn in_path(name: &str) -> String {
    let sign = |c: u8| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { char::from(c).to_string() } else { format!("%{c:02X}") };
    name.bytes().map(sign).collect()
}
pub(super) fn generate_step(event: &Value) -> Result<Step, Failure> {
    event.pointer("/promptFeedback/blockReason").and_then(Value::as_str).map_or(Ok(()), |_| ending("safety"))?;
    let usage = counted(event.pointer("/usageMetadata/promptTokenCount"), event.pointer("/usageMetadata/candidatesTokenCount"));
    let candidate = event.pointer("/candidates/0").unwrap_or(&Value::Null);
    let reason = candidate["finishReason"].as_str();
    reason.map_or(Ok(()), ending)?;
    let parts = candidate.pointer("/content/parts").and_then(Value::as_array).into_iter().flatten();
    let text = parts.filter(|part| part["thought"] != true).filter_map(|part| part["text"].as_str()).collect();
    Ok(Step { text, usage, finished: reason.is_some(), closed: false })
}
