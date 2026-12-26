//! The format of Ollama itself. It speaks that of OpenAI too, but there nobody can tell it how much memory to take, and it
//! silently cuts off the beginning of a long conversation.

use super::stream::{counted, ending, words_of, Step};
use super::*;

pub(super) fn call(ask: &Ask) -> (String, Value) {
    let mut question = json!({"role":"user","content":ask.prompt});
    if !ask.images.is_empty() {
        question["images"] = json!(ask.images);
    }
    // What does not fit is refused, not cut off.
    let mut body = json!({"model":ask.model,"stream":true,"truncate":false,"shift":false,"messages":[{"role":"system","content":ask.instructions},question]});
    if let Some(window) = ask.window {
        body["options"] = json!({"num_ctx":window});
    }
    ("/api/chat".into(), body)
}
pub(super) fn step(event: &Value) -> Result<Step, Failure> {
    let done = event["done"] == true;
    if done {
        ending(event["done_reason"].as_str().unwrap_or("stop"))?;
    }
    let usage = counted(event.get("prompt_eval_count"), event.get("eval_count"));
    Ok(Step { text: words_of(&event["message"]["content"]), usage, finished: done, closed: done })
}
