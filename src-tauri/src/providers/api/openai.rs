//! The two formats of OpenAI: Chat Completions, which almost everybody speaks, and Responses, which came after it.

use super::stream::{counted, ending, words_of, Step};
use super::*;

pub(super) fn chat_call(ask: &Ask) -> (String, Value) {
    let messages = if ask.plain {
        // Some models take no words of the app apart from those of the person.
        json!([{"role":"user","content":content(&Ask { prompt: &format!("{}\n\n{}", ask.instructions, ask.prompt), ..*ask })}])
    } else {
        json!([{"role":"system","content":ask.instructions}, {"role":"user","content":content(ask)}])
    };
    let mut body = json!({"model":ask.model,"stream":true,"messages":messages});
    if ask.usage && !ask.plain {
        body["stream_options"] = json!({"include_usage":true});
    }
    if let Some(longest) = ask.longest.filter(|_| !ask.plain) {
        body["max_tokens"] = json!(longest);
    }
    ("/chat/completions".into(), body)
}
/// The question alone, or in parts with the pictures after it.
pub(super) fn content(ask: &Ask) -> Value {
    if ask.images.is_empty() {
        return json!(ask.prompt);
    }
    let pictures = ask.images.iter().map(|image| json!({"type":"image_url","image_url":{"url":png(image)}}));
    std::iter::once(json!({"type":"text","text":ask.prompt})).chain(pictures).collect()
}
fn png(image: &str) -> String {
    format!("data:image/png;base64,{image}")
}
pub(super) fn chat_step(event: &Value) -> Result<Step, Failure> {
    let usage = counted(event.pointer("/usage/prompt_tokens"), event.pointer("/usage/completion_tokens"));
    let Some(choice) = event.pointer("/choices/0") else {
        return Ok(Step { usage, ..Step::default() });
    };
    // The answer that came whole has a message in place of a piece.
    let said = choice.get("delta").or_else(|| choice.get("message")).unwrap_or(&Value::Null);
    let reason = choice["finish_reason"].as_str().filter(|reason| !reason.is_empty());
    reason.map_or(Ok(()), ending)?;
    let text = words_of(&said["content"]) + said["refusal"].as_str().unwrap_or_default();
    Ok(Step { text, usage, finished: reason.is_some(), closed: false })
}

pub(super) fn responses_call(ask: &Ask) -> (String, Value) {
    let pictures = ask.images.iter().map(|image| json!({"type":"input_image","image_url":png(image)}));
    let content: Value = std::iter::once(json!({"type":"input_text","text":ask.prompt})).chain(pictures).collect();
    // Without `store` the service keeps every question and every answer.
    let body = json!({"model":ask.model,"stream":true,"store":false,"instructions":ask.instructions,
        "input":[{"type":"message","role":"user","content":content}]});
    ("/responses".into(), body)
}
pub(super) fn responses_step(event: &Value) -> Result<Step, Failure> {
    match event["type"].as_str() {
        Some("response.output_text.delta" | "response.refusal.delta") => Ok(Step::said(words_of(&event["delta"]))),
        // Its words have come before, piece by piece.
        Some("response.completed") => Ok(Step { text: String::new(), ..response(&event["response"], "completed")? }),
        Some("response.incomplete") => response(&event["response"], "incomplete"),
        _ if event["object"] == "response" => response(event, "completed"),
        _ => Ok(Step::default()),
    }
}
fn response(response: &Value, status: &str) -> Result<Step, Failure> {
    let status = response["status"].as_str().unwrap_or(status);
    let reason = response.pointer("/incomplete_details/reason").and_then(Value::as_str);
    if let Some(reason) = reason.or(Some(status).filter(|status| *status != "completed")) {
        ending(reason)?;
    }
    let messages = response["output"].as_array().into_iter().flatten().filter(|part| part["type"] == "message");
    Ok(Step {
        text: messages.map(|message| words_of(&message["content"])).collect(),
        usage: counted(response.pointer("/usage/input_tokens"), response.pointer("/usage/output_tokens")),
        finished: true,
        closed: true,
    })
}
