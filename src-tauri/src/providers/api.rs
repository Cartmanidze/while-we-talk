//! A service that answers by a key: any of eight formats, a known service or an address of one's own.

use super::*;
use url::Url;

#[path = "api/address.rs"]
pub mod address;
#[path = "api/anthropic.rs"]
mod anthropic;
#[path = "api/client.rs"]
mod client;
#[path = "api/cohere.rs"]
mod cohere;
#[cfg(test)]
#[path = "api/fake_api.rs"]
pub mod fake_api;
#[path = "api/gigachat.rs"]
mod gigachat;
#[path = "api/google.rs"]
mod google;
#[path = "api/models.rs"]
mod models;
#[path = "api/net.rs"]
mod net;
#[path = "api/ollama.rs"]
mod ollama;
#[path = "api/openai.rs"]
mod openai;
#[path = "api/refusal.rs"]
mod refusal;
#[path = "api/services.rs"]
pub mod services;
#[path = "api/store.rs"]
pub mod store;
#[path = "api/stream.rs"]
mod stream;

pub use client::{look_up, Api, Question};
pub use net::Net;
#[cfg(test)]
pub use net::Times;
pub use refusal::{is_about_address, is_about_model, is_about_size};

/// How a service is asked and how it answers.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    #[default]
    OpenaiChat,
    OpenaiResponses,
    Anthropic,
    GoogleInteractions,
    GoogleGenerate,
    Ollama,
    Cohere,
    Gigachat,
}
impl Format {
    pub fn title(self) -> &'static str {
        match self {
            Self::OpenaiChat => "OpenAI Chat Completions",
            Self::OpenaiResponses => "OpenAI Responses",
            Self::Anthropic => "Anthropic Messages",
            Self::GoogleInteractions => "Google Interactions",
            Self::GoogleGenerate => "Google generateContent",
            Self::Ollama => "Ollama",
            Self::Cohere => "Cohere",
            Self::Gigachat => "GigaChat",
        }
    }
    /// Where from the address of the service its list of models is.
    fn lists(self) -> &'static [&'static str] {
        match self {
            Self::OpenaiChat | Self::OpenaiResponses | Self::Gigachat => &["models"],
            Self::Anthropic => &["v1/models?limit=1000"],
            Self::GoogleInteractions | Self::GoogleGenerate => &["models?pageSize=1000"],
            Self::Ollama => &["api/tags"],
            Self::Cohere => &["v1/models?page_size=1000&endpoint=chat"],
        }
    }
    /// The fields that ask a model to think less, one attempt after another.
    fn calm(self) -> &'static [&'static str] {
        match self {
            Self::OpenaiChat => &[r#"{"reasoning_effort":"low"}"#],
            Self::OpenaiResponses => &[r#"{"reasoning":{"effort":"low"}}"#],
            Self::Anthropic => &[r#"{"output_config":{"effort":"low"}}"#],
            Self::GoogleInteractions => &[r#"{"generation_config":{"thinking_level":"minimal"}}"#, r#"{"generation_config":{"thinking_level":"low"}}"#],
            Self::GoogleGenerate => {
                &[r#"{"generationConfig":{"thinkingConfig":{"thinkingLevel":"MINIMAL"}}}"#, r#"{"generationConfig":{"thinkingConfig":{"thinkingLevel":"LOW"}}}"#]
            }
            Self::Ollama => &[r#"{"think":false}"#],
            Self::Cohere => &[r#"{"thinking":{"type":"disabled"}}"#],
            Self::Gigachat => &[],
        }
    }
    /// Where from the address of the service the question goes, and what goes there.
    fn call(self, ask: &Ask) -> (String, Value) {
        match self {
            Self::OpenaiChat => openai::chat_call(ask),
            Self::OpenaiResponses => openai::responses_call(ask),
            Self::Anthropic => anthropic::call(ask),
            Self::GoogleInteractions => google::interactions_call(ask),
            Self::GoogleGenerate => google::generate_call(ask),
            Self::Ollama => ollama::call(ask),
            Self::Cohere => cohere::call(ask),
            // It takes pictures only as files, and counts the tokens unasked.
            Self::Gigachat => openai::chat_call(&Ask { images: &[], usage: false, ..*ask }),
        }
    }
    /// What an event of the answer brought.
    fn step(self, event: &Value) -> Result<stream::Step, Failure> {
        match self {
            Self::OpenaiChat | Self::Gigachat => openai::chat_step(event),
            Self::OpenaiResponses => openai::responses_step(event),
            Self::Anthropic => anthropic::step(event),
            Self::GoogleInteractions => google::interactions_step(event),
            Self::GoogleGenerate => google::generate_step(event),
            Self::Ollama => ollama::step(event),
            Self::Cohere => cohere::step(event),
        }
    }
}

/// A service that the person has connected by a key. The key itself lies apart.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Connection {
    pub id: u32,
    /// The number of the service in the table.
    pub service: String,
    /// What the person calls it.
    pub name: String,
    pub format: Format,
    /// Without a slash at the end.
    pub address: String,
    /// What the service needs besides the key: a folder, a region, the number of an account.
    pub extra: String,
    pub model: Option<String>,
    pub translation_model: Option<String>,
    /// The models that the person typed: the list of the service may not have them.
    pub own_models: Vec<String>,
    /// The memory of the models in tokens, by the person.
    pub window: Option<usize>,
    /// GigaChat: the kind of access that the key gives.
    pub scope: Option<String>,
    /// There is a key. Without one a service at home may answer too.
    pub keyed: bool,
}
impl Connection {
    /// The row of the table. An address of one's own has none, neither has a service that this version does not know.
    pub fn service(&self) -> Option<&'static services::Service> {
        services::find(&self.service).filter(|service| service.id != services::CUSTOM)
    }
    pub fn url(&self) -> Option<Url> {
        Url::parse(&self.address).ok()
    }
    /// A service of the table has its format and its address there: they may have changed since the connection was made.
    pub fn settled(mut self) -> Self {
        if let Some(service) = self.service() {
            self.format = service.format;
            self.address = service.address.replace("{}", &self.extra);
        }
        self
    }
    /// Requests may go there: the address is one, nobody on the way reads the key, and it has a number.
    pub fn is_whole(&self) -> bool {
        let right_part = self.service().is_none_or(|service| service.extra.is_none() || address::part(&self.extra).as_ref() == Some(&self.extra));
        self.id > 0 && right_part && self.url().is_some_and(|url| url.scheme() == "https" || url.scheme() == "http" && address::near(&url))
    }
    /// The model is on this computer or in the network at home.
    pub fn near(&self) -> bool {
        self.url().is_some_and(|url| address::near(&url))
    }
    /// It takes one request at a time.
    pub fn alone(&self) -> bool {
        self.near() || self.format == Format::Gigachat
    }
    /// Who answers, how and where, without the key.
    pub fn about(&self) -> String {
        let url = self.url();
        let host = url.as_ref().and_then(Url::host_str).unwrap_or_default();
        let host = url.as_ref().and_then(Url::port).map_or(host.to_owned(), |port| format!("{host}:{port}"));
        let service = self.service().map(|service| service.name);
        service.into_iter().chain([self.format.title(), &host]).collect::<Vec<_>>().join(", ")
    }
}

/// A question to a model, whatever the format.
#[derive(Clone, Copy)]
struct Ask<'a> {
    model: &'a str,
    instructions: &'a str,
    prompt: &'a str,
    /// Screenshots: PNG files in base64.
    images: &'a [String],
    /// How much memory the model is to take, in tokens. Only Ollama is asked for it.
    window: Option<usize>,
    /// How long an answer to ask for.
    longest: Option<u32>,
    /// To ask for a count of tokens.
    usage: bool,
    /// Nothing that a server might not know: the usual request was refused.
    plain: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_of_each_format_is_the_one_from_its_documents() {
        let images = ["UE5H".to_owned()];
        let ask = |model| Ask { model, instructions: "Отвечай.", prompt: "Вопрос", images: &images, window: None, longest: None, usage: true, plain: false };
        let link = "data:image/png;base64,UE5H";
        let chat = json!({"model":"m","stream":true,"stream_options":{"include_usage":true},"messages":[
            {"role":"system","content":"Отвечай."},
            {"role":"user","content":[{"type":"text","text":"Вопрос"},{"type":"image_url","image_url":{"url":link}}]}]});
        assert_eq!(Format::OpenaiChat.call(&ask("m")), ("/chat/completions".into(), chat));
        assert_eq!(Format::OpenaiResponses.call(&ask("m")), ("/responses".into(), json!({"model":"m","stream":true,"store":false,"instructions":"Отвечай.","input":[
            {"type":"message","role":"user","content":[{"type":"input_text","text":"Вопрос"},{"type":"input_image","image_url":link}]}]})));
        assert_eq!(Format::Anthropic.call(&ask("m")), ("/v1/messages".into(), json!({"model":"m","stream":true,"max_tokens":16000,"system":"Отвечай.","messages":[
            {"role":"user","content":[{"type":"text","text":"Вопрос"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"UE5H"}}]}]})));
        assert_eq!(Format::GoogleInteractions.call(&ask("m")), ("/interactions?alt=sse".into(), json!({"model":"m","stream":true,"store":false,"system_instruction":"Отвечай.","input":[
            {"type":"text","text":"Вопрос"},{"type":"image","mime_type":"image/png","data":"UE5H"}]})));
        assert_eq!(Format::GoogleGenerate.call(&ask("a/b c?")), ("/models/a%2Fb%20c%3F:streamGenerateContent?alt=sse".into(), json!({"system_instruction":{"parts":[{"text":"Отвечай."}]},"contents":[
            {"role":"user","parts":[{"text":"Вопрос"},{"inlineData":{"mimeType":"image/png","data":"UE5H"}}]}]})));
        assert_eq!(Format::Ollama.call(&Ask { window: Some(16384), ..ask("m") }), ("/api/chat".into(), json!({"model":"m","stream":true,"truncate":false,"shift":false,"options":{"num_ctx":16384},"messages":[
            {"role":"system","content":"Отвечай."},{"role":"user","content":"Вопрос","images":["UE5H"]}]})));
        assert_eq!(Format::Ollama.call(&ask("m")).1.get("options"), None, "the cloud has memory of its own");
        assert_eq!(Format::Cohere.call(&ask("m")), ("/v2/chat".into(), json!({"model":"m","stream":true,"messages":[
            {"role":"system","content":"Отвечай."},
            {"role":"user","content":[{"type":"text","text":"Вопрос"},{"type":"image_url","image_url":{"url":link}}]}]})));
        // GigaChat takes pictures only as files, so none goes.
        assert_eq!(Format::Gigachat.call(&ask("m")), ("/chat/completions".into(), json!({"model":"m","stream":true,"messages":[
            {"role":"system","content":"Отвечай."},{"role":"user","content":"Вопрос"}]})));
    }
    #[test]
    fn a_request_without_pictures_is_plain_text() {
        let ask = Ask { model: "m", instructions: "Отвечай.", prompt: "Вопрос", images: &[], window: None, longest: Some(500), usage: false, plain: false };
        let (_, chat) = Format::OpenaiChat.call(&ask);
        assert_eq!(chat, json!({"model":"m","stream":true,"max_tokens":500,"messages":[{"role":"system","content":"Отвечай."},{"role":"user","content":"Вопрос"}]}));
        assert_eq!(Format::Anthropic.call(&ask).1["max_tokens"], 500);
        assert_eq!(Format::Cohere.call(&ask).1["messages"][1]["content"], "Вопрос");
        // With nothing that a server might not know.
        let plain = Ask { usage: true, plain: true, ..ask };
        assert_eq!(Format::OpenaiChat.call(&plain).1, json!({"model":"m","stream":true,"messages":[{"role":"user","content":"Отвечай.\n\nВопрос"}]}));
        assert_eq!(Format::Anthropic.call(&plain).1["max_tokens"], 4096);
        assert_eq!(Format::OpenaiResponses.call(&plain).1["store"], false, "never kept by the service");
    }
}
