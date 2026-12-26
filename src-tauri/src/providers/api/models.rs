//! What a service tells about its models. The lists differ more than the questions do, and none of them tells everything.

use super::*;
use std::cmp::Reverse;
use std::collections::HashMap;

/// OpenRouter, with the models of everybody, has five hundred.
const MANY: usize = 2000;
/// The memory that a model is taken to have when nobody has told (`input_budget`).
const USUAL_WINDOW: usize = 65_536;

/// What a model makes that is no text, by the words the lists use for its kind.
const OTHER_KINDS: [&str; 16] =
    ["embed", "rerank", "moderation", "guard", "image", "video", "audio", "speech", "tts", "stt", "transcri", "realtime", "evaluat", "extract", "classif", "decision"];
/// The same by its name, for the lists that tell nothing else.
const OTHER_NAMES: [&str; 18] = [
    "embed", "rerank", "retriev", "moderation", "guard", "image", "video", "audio", "speech", "whisper", "transcri", "realtime", "dall-e", "diffusion", "babbage", "davinci",
    "turbo-instruct", "nvclip",
];
/// Names too short to look for them inside of a word.
const OTHER_WORDS: [&str; 5] = ["tts", "asr", "clip", "sora", "veo"];

/// The models of a service, the newest first, and whose list it is when nobody has told the format. `None`: this is no list
/// of models.
pub(super) fn read(format: Option<Format>, body: &Value) -> Option<(Format, Vec<ModelOption>)> {
    let rows = [body, &body["data"], &body["models"], &body["result"]].into_iter().find_map(Value::as_array)?;
    let format = format.unwrap_or_else(|| whose(body, rows.first()));
    let mut known: Vec<(&Value, String)> = rows.iter().filter_map(|row| Some((row, id_of(row)?))).collect();
    if known.is_empty() && !rows.is_empty() {
        return None;
    }
    if known.iter().any(|(row, id)| writes_text(row, id)) {
        known.retain(|(row, id)| writes_text(row, id));
    }
    known.sort_by_key(|(row, _)| Reverse(row["created"].as_u64()));
    let mut models: Vec<ModelOption> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (row, id) in known {
        if models.len() < MANY && seen.insert(id.clone()) {
            models.push(ModelOption { name: name_of(row, &id), context_window: window_of(row), pictures: pictures_of(row), id });
        }
    }
    // Two models under one name are told apart only by what the service calls them.
    let mut names: HashMap<String, usize> = HashMap::new();
    for model in &models {
        *names.entry(model.name.clone()).or_default() += 1;
    }
    for model in models.iter_mut().filter(|model| names[&model.name] > 1) {
        model.name = model.id.clone();
    }
    Some((format, models))
}
fn whose(body: &Value, first: Option<&Value>) -> Format {
    let Some(row) = first else { return if body["models"].is_array() { Format::Ollama } else { Format::OpenaiChat } };
    let text = |name: &str| row[name].as_str().unwrap_or_default();
    if row["supportedGenerationMethods"].is_array() || text("name").starts_with("models/") {
        Format::GoogleGenerate
    } else if text("type") == "model" && row["display_name"].is_string() {
        Format::Anthropic
    } else if row["id"].is_null() && !text("digest").is_empty() {
        Format::Ollama
    } else if row["id"].is_null() && row["endpoints"].is_array() {
        Format::Cohere
    } else {
        Format::OpenaiChat
    }
}

/// What to ask the model by.
fn id_of(row: &Value) -> Option<String> {
    let text = |name: &str| row[name].as_str().map(str::trim);
    let id = text("name").filter(|name| name.starts_with('@')).or(text("id")).or(text("key")).or(text("model")).or(text("name"))?;
    let id = id.strip_prefix("models/").unwrap_or(id);
    // Yandex puts the folder of the person into the names of its models.
    let id = id.strip_prefix("gpt://").and_then(|id| Some(id.split_once('/')?.1)).unwrap_or(id);
    valid_name(id).then(|| id.to_owned())
}
fn name_of(row: &Value, id: &str) -> String {
    let told = ["display_name", "displayName", "name"].iter().find_map(|name| row[*name].as_str().filter(|name| valid_name(name)));
    let told = told.filter(|_| row["model"].is_null()).unwrap_or(id).trim();
    // A model of llama.cpp is called by the path to its file.
    let told = told.strip_suffix(".gguf").map_or(told, |path| path.rsplit(['/', '\\']).next().unwrap_or(path));
    if is_away(row) { format!("{told} (в облаке Ollama)") } else { told.to_owned() }
}
/// The Ollama of this computer passes the question on to its cloud.
fn is_away(row: &Value) -> bool {
    row["remote_host"].as_str().is_some_and(|host| !host.is_empty())
}

fn number(value: &Value) -> Option<usize> {
    let number = value.as_f64().or_else(|| value.as_str()?.trim().parse().ok())?;
    (1.0..1e9).contains(&number).then_some(number as usize)
}
/// The memory of the model in tokens: the least of what is told, because a service that passes the question on picks the place.
fn window_of(row: &Value) -> Option<usize> {
    const PLACES: [&str; 10] = [
        "/context_length", "/context_window", "/context_size", "/max_model_len", "/max_context_length", "/max_input_tokens", "/inputTokenLimit", "/metadata/context_length",
        "/top_provider/context_length", "/loaded_instances/0/config/context_length",
    ];
    let places = row["providers"].as_array().into_iter().flatten().filter(|place| place["status"] != "error").map(|place| &place["context_length"]);
    let window = PLACES.iter().filter_map(|path| row.pointer(path)).chain(places).filter_map(number).min();
    // LM Studio gives a model less than it can take, and how much is known only when it is loaded.
    let asleep = row["loaded_instances"].as_array().is_some_and(Vec::is_empty);
    window.filter(|window| !asleep || *window < USUAL_WINDOW)
}

fn strings(value: Option<&Value>) -> Option<Vec<&str>> {
    Some(value?.as_array()?.iter().filter_map(Value::as_str).collect())
}
/// What goes into a model (`side` 0) or comes out of it (1), if the list tells.
fn kinds(row: &Value, side: usize) -> Option<Vec<&str>> {
    let names = [["input_modalities", "output_modalities"], ["input", "output"]];
    let of = |path: String| strings(row.pointer(&path));
    let told = ["", "/architecture", "/metadata"].iter().find_map(|place| of(format!("{place}/{}", names[0][side])));
    let arrow = || Some(row.pointer("/architecture/modality")?.as_str()?.split("->").nth(side)?.split('+').collect());
    told.or_else(|| of(format!("/modalities/{}", names[1][side]))).or_else(arrow)
}
fn pictures_of(row: &Value) -> Option<bool> {
    if let Some(inputs) = kinds(row, 0) {
        return Some(inputs.contains(&"image"));
    }
    let told = ["/capabilities/vision", "/capabilities/image_input/supported", "/supports_image_input", "/supports_vision"].iter().find_map(|path| row.pointer(path)?.as_bool());
    let named = |list: Option<&Value>| strings(list).is_some_and(|list| list.iter().any(|name| matches!(*name, "vision" | "vlm" | "multimodal")));
    let kind = [&row["type"], &row["model_type"]].iter().any(|kind| **kind == "vlm");
    if kind || ["/capabilities", "/features", "/tags", "/metadata/tags"].iter().any(|path| named(row.pointer(path))) {
        return Some(true);
    }
    // Ollama names all that a model can do.
    told.or_else(|| strings(row.get("capabilities"))?.contains(&"completion").then_some(false))
}

/// Whether the model answers with text. The lists hold pictures, voices and search too.
fn writes_text(row: &Value, id: &str) -> bool {
    let is = |path: &str, answer: bool| row.pointer(path).and_then(Value::as_bool) == Some(answer);
    if is("/active", false) || is("/supports_chat", false) || is("/capabilities/completion_chat", false) || (id.contains("://") && !id.starts_with("gpt://")) {
        return false;
    }
    let lacks = |list: Option<Vec<&str>>, word: &str| list.is_some_and(|list| !list.is_empty() && !list.contains(&word));
    if lacks(strings(row.get("supportedGenerationMethods")), "generateContent") || (row["id"].is_null() && lacks(strings(row.get("endpoints")), "chat")) {
        return false;
    }
    let able = strings(row.get("capabilities")).unwrap_or_default();
    if able.contains(&"embedding") && !able.contains(&"completion") {
        return false;
    }
    let told: Vec<&str> = [row.get("type"), row.get("model_type"), row.pointer("/metadata/type")].into_iter().flatten().filter_map(Value::as_str).collect();
    let tags = strings(row.pointer("/metadata/tags")).unwrap_or_default();
    let other = |kind: &&str| !kind.ends_with("text-to-text") && OTHER_KINDS.iter().any(|other| kind.to_lowercase().contains(other));
    if told.iter().any(other) || (!tags.contains(&"chat") && tags.iter().any(other)) {
        return false;
    }
    if let Some(outputs) = kinds(row, 1) {
        return outputs.contains(&"text");
    }
    let chat = told.iter().any(|kind| matches!(*kind, "chat" | "llm" | "vlm" | "language")) || tags.contains(&"chat") || is("/supports_chat", true) || is("/capabilities/completion_chat", true);
    let name = id.to_lowercase();
    chat || !(OTHER_NAMES.iter().any(|part| name.contains(part)) || name.split(|sign: char| !sign.is_ascii_alphanumeric()).any(|word| OTHER_WORDS.contains(&word)))
}

/// What Ollama and llama.cpp tell about one model apart from their lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Details {
    /// The most it can take.
    pub window: Option<usize>,
    /// What is written in the model itself, by whoever made it.
    pub own_window: Option<usize>,
    pub pictures: Option<bool>,
    /// It answers from the cloud of Ollama, with memory of its own.
    pub away: bool,
    /// It makes something else than text: it searches, for example.
    pub wordless: bool,
}
pub(super) fn ollama_details(body: &Value) -> Details {
    let mut numbers = body["model_info"].as_object().into_iter().flatten();
    let own = |line: &str| line.trim().strip_prefix("num_ctx")?.trim().parse().ok();
    Details {
        window: numbers.find(|(name, _)| name.ends_with(".context_length")).and_then(|(_, window)| number(window)),
        own_window: body["parameters"].as_str().into_iter().flat_map(str::lines).find_map(own),
        pictures: pictures_of(body),
        away: is_away(body),
        wordless: !writes_text(body, ""),
    }
}
pub(super) fn llama_details(body: &Value) -> Details {
    let window = body.pointer("/default_generation_settings/n_ctx").and_then(number);
    Details { window, pictures: body.pointer("/modalities/vision").and_then(Value::as_bool), ..Details::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Row = (&'static str, &'static str, Option<usize>, Option<bool>);
    fn rows(models: &[ModelOption]) -> Vec<(&str, &str, Option<usize>, Option<bool>)> {
        models.iter().map(|model| (model.id.as_str(), model.name.as_str(), model.context_window, model.pictures)).collect()
    }

    #[test]
    fn the_lists_of_the_services_are_read() {
        let lists: [(&str, Format, Value, Vec<Row>); 19] = [
            ("OpenAI", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"gpt-5","object":"model","created":1754425777,"owned_by":"system"},
                {"id":"gpt-5.6","object":"model","created":1796425777,"owned_by":"system"}]}),
                vec![("gpt-5.6", "gpt-5.6", None, None), ("gpt-5", "gpt-5", None, None)]),
            ("OpenRouter", Format::OpenaiChat, json!({"data":[
                {"id":"~moonshotai/kimi-latest:tee","name":"MoonshotAI: Kimi Latest","created":2,"context_length":1048576,"architecture":{"modality":"text+image->text","input_modalities":["text","image"],"output_modalities":["text"]},"top_provider":{"context_length":262144}},
                {"id":"z-ai/glm-5.3","name":"Z.AI: GLM 5.3","created":1,"context_length":200000,"architecture":{"input_modalities":["text"],"output_modalities":["text"]},"top_provider":{"context_length":null}}]}),
                vec![("~moonshotai/kimi-latest:tee", "MoonshotAI: Kimi Latest", Some(262_144), Some(true)), ("z-ai/glm-5.3", "Z.AI: GLM 5.3", Some(200_000), Some(false))]),
            ("Groq", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"openai/gpt-oss-120b","object":"model","active":true,"context_window":131072,"max_completion_tokens":65536},
                {"id":"old","object":"model","active":false,"context_window":8192}]}),
                vec![("openai/gpt-oss-120b", "openai/gpt-oss-120b", Some(131_072), None)]),
            ("Mistral", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"mistral-large-latest","name":"mistral-large-2512","max_context_length":262144,"type":"base","capabilities":{"completion_chat":true,"vision":true,"classification":false}},
                {"id":"mistral-large-2512","name":"mistral-large-2512","max_context_length":262144,"type":"base","capabilities":{"completion_chat":true,"vision":true}},
                {"id":"mistral-ocr","name":"Mistral OCR","max_context_length":16384,"type":"base","capabilities":{"completion_chat":false,"ocr":true}},
                {"id":"devstral","name":"Devstral","max_context_length":131072,"type":"base","capabilities":{"completion_chat":true,"vision":false}}]}),
                vec![("mistral-large-latest", "mistral-large-latest", Some(262_144), Some(true)), ("mistral-large-2512", "mistral-large-2512", Some(262_144), Some(true)), ("devstral", "Devstral", Some(131_072), Some(false))]),
            ("vLLM", Format::OpenaiChat, json!({"object":"list","data":[{"id":"Qwen/Qwen3-8B","object":"model","owned_by":"vllm","max_model_len":32768}]}),
                vec![("Qwen/Qwen3-8B", "Qwen/Qwen3-8B", Some(32_768), None)]),
            ("DeepInfra", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"openai/gpt-oss-20b","created":0,"metadata":{"context_length":131072,"tags":["chat","reasoning"]}},
                {"id":"google/gemma-4","created":0,"metadata":{"context_length":262144,"tags":["chat","vlm","vision"]}},
                {"id":"Bria/remove","created":0,"metadata":{"context_length":null,"tags":["image-gen"]}}]}),
                vec![("openai/gpt-oss-20b", "openai/gpt-oss-20b", Some(131_072), None), ("google/gemma-4", "google/gemma-4", Some(262_144), Some(true))]),
            ("Hugging Face", Format::OpenaiChat, json!({"object":"list","data":[{"id":"meta-llama/Llama-3.3-70B-Instruct","architecture":{"input_modalities":["text"],"output_modalities":["text"]},
                "providers":[{"provider":"a","status":"live","context_length":131072},{"provider":"b","status":"live","context_length":24000},{"provider":"c","status":"error","context_length":1000},{"provider":"d","status":"live"}]}]}),
                vec![("meta-llama/Llama-3.3-70B-Instruct", "meta-llama/Llama-3.3-70B-Instruct", Some(24_000), Some(false))]),
            ("Novita", Format::OpenaiChat, json!({"data":[{"id":"deepseek/deepseek-v4.1-flash","title":"deepseek/deepseek-v4.1-flash","display_name":"DeepSeek V4.1 Flash","context_size":1048576,"model_type":"chat","tags":[],"endpoints":["chat/completions","anthropic"],"input_modalities":["text","image"],"output_modalities":["text"]}]}),
                vec![("deepseek/deepseek-v4.1-flash", "DeepSeek V4.1 Flash", Some(1_048_576), Some(true))]),
            ("Vercel", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"alibaba/qwen-3-14b","name":"Qwen3-14B","context_window":40960,"type":"language","tags":["reasoning"],"modalities":{"input":["text"],"output":["text"]}},
                {"id":"alibaba/happywan","name":"HappyWan","context_window":0,"type":"video","modalities":{"input":["text"],"output":["video"]}},
                {"id":"baseten/bison-1","name":"Bison","context_window":4096,"type":"evaluation","modalities":{"input":["text"],"output":["text"]}}]}),
                vec![("alibaba/qwen-3-14b", "Qwen3-14B", Some(40_960), Some(false))]),
            ("Together", Format::OpenaiChat, json!([
                {"id":"Qwen/Qwen3.5-9B","object":"model","type":"chat","display_name":"Qwen3.5 9B","context_length":262144},
                {"id":"hexgrad/Kokoro-82M","object":"model","type":"audio","display_name":"Kokoro","context_length":0}]),
                vec![("Qwen/Qwen3.5-9B", "Qwen3.5 9B", Some(262_144), None)]),
            ("LM Studio", Format::OpenaiChat, json!({"models":[
                {"type":"llm","key":"google/gemma-4-26b-a4b","display_name":"Gemma 4 26B A4B","loaded_instances":[{"id":"google/gemma-4-26b-a4b","config":{"context_length":4096}}],"max_context_length":262144,"capabilities":{"vision":true}},
                {"type":"llm","key":"deepseek-r1","display_name":"DeepSeek R1","loaded_instances":[],"max_context_length":131072,"capabilities":{"vision":false}},
                {"type":"llm","key":"tiny","display_name":"Tiny","loaded_instances":[],"max_context_length":2048},
                {"type":"embedding","key":"text-embedding-nomic","display_name":"Nomic Embed Text","loaded_instances":[],"max_context_length":2048}]}),
                // How much a model takes is known only when it is loaded.
                vec![("google/gemma-4-26b-a4b", "Gemma 4 26B A4B", Some(4096), Some(true)), ("deepseek-r1", "DeepSeek R1", None, Some(false)), ("tiny", "Tiny", Some(2048), None)]),
            ("llama.cpp", Format::OpenaiChat, json!({"object":"list","models":[{"name":"x","model":"x","digest":"","capabilities":["completion"]}],"data":[
                {"id":"../models/Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf","object":"model","architecture":{"input_modalities":["text"],"output_modalities":["text"]},"owned_by":"llamacpp","meta":{"n_ctx_train":131072}}]}),
                vec![("../models/Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf", "Meta-Llama-3.1-8B-Instruct-Q4_K_M", None, Some(false))]),
            ("Nebius", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"zai-org/GLM-5.3","name":"GLM-5.3","context_length":"202752","architecture":{"modality":"text->text"}},
                {"id":"google/gemma-3-27b-it","name":"Gemma-3-27b","context_length":110000,"architecture":{"modality":"text+image->text"}},
                {"id":"black-forest-labs/flux-dev","name":"FLUX.1-dev","context_length":0,"architecture":{"modality":"text->image"}}]}),
                vec![("zai-org/GLM-5.3", "GLM-5.3", Some(202_752), Some(false)), ("google/gemma-3-27b-it", "Gemma-3-27b", Some(110_000), Some(true))]),
            ("Yandex", Format::OpenaiChat, json!({"object":"list","data":[
                {"id":"gpt://b1gfolder/yandexgpt/latest","object":"model"},
                {"id":"gpt://b1gfolder/qwen3-235b-a22b-fp8/latest","object":"model"},
                {"id":"emb://b1gfolder/text-search-doc/latest","object":"model"},
                {"id":"art://b1gfolder/yandex-art/latest","object":"model"}]}),
                vec![("yandexgpt/latest", "yandexgpt/latest", None, None), ("qwen3-235b-a22b-fp8/latest", "qwen3-235b-a22b-fp8/latest", None, None)]),
            ("GigaChat", Format::Gigachat, json!({"object":"list","data":[
                {"id":"GigaChat-2-Max","object":"model","owned_by":"salutedevices","type":"chat"},
                {"id":"Embeddings","object":"model","owned_by":"salutedevices","type":"embedder"}]}),
                vec![("GigaChat-2-Max", "GigaChat-2-Max", None, None)]),
            ("Anthropic", Format::Anthropic, json!({"data":[
                {"type":"model","id":"claude-opus-5-6","display_name":"Claude Opus 5.6","created_at":"2026-12-01T00:00:00Z","max_input_tokens":1000000,"max_tokens":128000,"capabilities":{"image_input":{"supported":true}}}],"has_more":false}),
                vec![("claude-opus-5-6", "Claude Opus 5.6", Some(1_000_000), Some(true))]),
            ("Google", Format::GoogleGenerate, json!({"models":[
                {"name":"models/gemini-3-flash","displayName":"Gemini 3 Flash","inputTokenLimit":1048576,"supportedGenerationMethods":["generateContent","countTokens"]},
                {"name":"models/gemini-embedding-001","displayName":"Gemini Embedding","inputTokenLimit":2048,"supportedGenerationMethods":["embedContent"]},
                {"name":"models/gemini-3-flash-preview-tts","displayName":"Gemini 3 Flash TTS","inputTokenLimit":8192,"supportedGenerationMethods":["generateContent"]}]}),
                vec![("gemini-3-flash", "Gemini 3 Flash", Some(1_048_576), None)]),
            ("Ollama", Format::Ollama, json!({"models":[
                {"name":"qwen3:8b","model":"qwen3:8b","digest":"500a1f067a9f","size":5225388164u64,"details":{"family":"qwen3"},"capabilities":["completion","tools","thinking"]},
                {"name":"gemma3:4b","model":"gemma3:4b","digest":"a2af6cc3eb7f","details":{"family":"gemma3"},"capabilities":["completion","vision"]},
                {"name":"old:latest","model":"old:latest","digest":"0a109f422b47","details":{}},
                {"name":"bge-m3:latest","model":"bge-m3:latest","digest":"790764642607","details":{},"capabilities":["embedding"]},
                {"name":"gpt-oss:120b-cloud","model":"gpt-oss:120b-cloud","remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443","digest":"569662207105","details":{}}]}),
                vec![("qwen3:8b", "qwen3:8b", None, Some(false)), ("gemma3:4b", "gemma3:4b", None, Some(true)), ("old:latest", "old:latest", None, None), ("gpt-oss:120b-cloud", "gpt-oss:120b-cloud (в облаке Ollama)", None, None)]),
            ("Cohere", Format::Cohere, json!({"models":[
                {"name":"command-a-03-2025","endpoints":["generate","chat"],"context_length":288000.0,"features":["tools","vision"]},
                {"name":"embed-v4.0","endpoints":["embed"],"context_length":128000.0}],"next_page_token":""}),
                vec![("command-a-03-2025", "command-a-03-2025", Some(288_000), Some(true))]),
        ];
        for (service, format, body, expected) in &lists {
            let (told, models) = read(Some(*format), body).unwrap_or_else(|| panic!("{service}"));
            assert_eq!((told, rows(&models)), (*format, expected.clone()), "{service}");
            // Whose list it is shows in the list itself. GigaChat speaks as OpenAI does.
            let seen = if *format == Format::Gigachat { Format::OpenaiChat } else { *format };
            assert_eq!(read(None, body).unwrap().0, seen, "{service}");
        }
        // Cloudflare names a model by its number when it is not asked for the names of others.
        let cloudflare = json!({"success":true,"result":[{"id":"429b9e8b-d99e-44de-91ad-706cf8183658","name":"@cf/meta/llama-4-scout","task":{"name":"Text Generation"}}]});
        assert_eq!(rows(&read(Some(Format::OpenaiChat), &cloudflare).unwrap().1), [("@cf/meta/llama-4-scout", "@cf/meta/llama-4-scout", None, None)]);
    }
    #[test]
    fn models_that_do_not_write_text_are_left_out() {
        let of = |ids: &[&str]| {
            let data: Vec<_> = ids.iter().map(|id| json!({"id":id,"object":"model"})).collect();
            let models = read(Some(Format::OpenaiChat), &json!({"data":data})).unwrap().1;
            models.into_iter().map(|model| model.id).collect::<Vec<_>>()
        };
        // These lists tell nothing but the names.
        let write = ["gpt-5.6", "o3", "gpt-4o-search-preview", "chatgpt-4o-latest", "moonshotai/kimi-k3.1-pro", "eclipse-7b", "laser-asrael", "qwen/qwen4-35b-a3b", "nvidia/nemotron-3.5-super-vl-120b-a12b"];
        let others = [
            "text-embedding-3-large", "whisper-1", "tts-1-hd", "gpt-4o-mini-tts", "dall-e-3", "gpt-image-1", "chatgpt-image-latest", "omni-moderation-latest", "gpt-realtime-mini", "gpt-audio",
            "gpt-4o-transcribe-diarize", "sora-2-pro", "babbage-002", "davinci-002", "gpt-3.5-turbo-instruct", "nvidia/nvclip", "nvidia/llama-3.2-nemoretriever-1b-vlm-embed-v1", "snowflake/arctic-embed-l",
            "nvidia/ai-synthetic-video-detector", "nvidia/llama-3.1-nemoguard-8b-topic-control", "BAAI/bge-reranker-v2-m3", "nvidia/nemotron-3.5-asr-streaming-0.6b", "google/veo-3.1", "stabilityai/stable-diffusion-xl",
        ];
        assert_eq!(of(&[&write[..], &others[..]].concat()), write);
        // A list of nothing else is shown as it is: the names may mean something else there.
        assert_eq!(of(&["my-image-model"]), ["my-image-model"]);
        // What the list says is believed before the name.
        let told = json!({"data":[
            {"id":"image-talker","architecture":{"output_modalities":["text"]}}, {"id":"talker","architecture":{"output_modalities":["image"]}},
            {"id":"audio-notes","type":"chat"}, {"id":"ocr","metadata":{"type":"image+text-to-text"}}, {"id":"notes","metadata":{"type":"audio-to-text"}},
            {"id":"accounts/fireworks/models/guard-chat","supports_chat":true}, {"id":"accounts/fireworks/models/x","supports_chat":false}]});
        let told: Vec<_> = read(Some(Format::OpenaiChat), &told).unwrap().1.into_iter().map(|model| model.id).collect();
        assert_eq!(told, ["image-talker", "audio-notes", "ocr", "accounts/fireworks/models/guard-chat"]);
    }
    #[test]
    fn what_is_not_a_list_of_models_is_not_taken_for_one() {
        for body in [json!({}), json!({"error":{"message":"no"}}), json!([{"error":{"code":400}}]), json!("models"), json!(null), json!({"data":"x"}), json!({"data":[{"name":7}]}), json!({"data":["a"]})] {
            assert_eq!(read(None, &body), None, "{body}");
            assert_eq!(read(Some(Format::OpenaiChat), &body), None, "{body}");
        }
        assert_eq!(read(None, &json!({"object":"list","data":[]})), Some((Format::OpenaiChat, vec![])));
        assert_eq!(read(None, &json!({"models":[]})), Some((Format::Ollama, vec![])), "Ollama without a model");
        assert_eq!(read(Some(Format::Cohere), &json!({"models":[]})), Some((Format::Cohere, vec![])));

        let long = "x".repeat(301);
        let odd = json!({"data":[{"id":"a"},{"id":"a"},{"id":"b\nc"},{"id":" "},{"id":long},{"id":7},{"object":"model"},{"id":"d e"}]});
        assert_eq!(rows(&read(None, &odd).unwrap().1), [("a", "a", None, None), ("d e", "d e", None, None)]);
        let named = json!({"data":[{"id":"a","name":"x\ny"},{"id":"b","name":""},{"id":"c","name":null}]});
        assert_eq!(rows(&read(None, &named).unwrap().1), [("a", "a", None, None), ("b", "b", None, None), ("c", "c", None, None)]);
        let many: Vec<_> = (0..3000).map(|at| json!({"id":format!("m{at}")})).collect();
        assert_eq!(read(None, &json!({"data":many})).unwrap().1.len(), 2000);
        for silly in [json!(-1), json!(0), json!("many"), json!("NaN"), json!(1e300), json!([])] {
            assert_eq!(read(None, &json!({"data":[{"id":"a","context_length":silly}]})).unwrap().1[0].context_window, None, "{silly}");
        }
    }
    #[test]
    fn ollama_tells_how_much_memory_a_model_takes() {
        let told = ollama_details(&json!({"parameters":"stop                           \"<|im_end|>\"\nnum_ctx                        8192\ntemperature                    0.6",
            "model_info":{"general.architecture":"qwen3","qwen3.context_length":40960,"qwen3.embedding_length":4096},"capabilities":["completion","tools","vision"]}));
        assert_eq!(told, Details { window: Some(40_960), own_window: Some(8192), pictures: Some(true), away: false, wordless: false });
        let cloud = ollama_details(&json!({"remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443","model_info":{"gptoss.context_length":131072},"capabilities":["completion"]}));
        assert_eq!(cloud, Details { window: Some(131_072), own_window: None, pictures: Some(false), away: true, wordless: false });
        assert!(ollama_details(&json!({"capabilities":["embedding"]})).wordless);
        assert_eq!(ollama_details(&json!({"error":"model not found"})), Details::default());
    }
}
