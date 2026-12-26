//! The services the app knows by name: where they are, how they talk and what each of them needs besides the key.

use super::Format;
use serde::Serialize;

/// The number of an address of one's own.
pub const CUSTOM: &str = "custom";

/// The parts of the list in the form, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[repr(u8)]
pub enum Group {
    #[serde(rename = "На этом компьютере")]
    Here,
    #[serde(rename = "Российские")]
    Russian,
    #[serde(rename = "Разработчики моделей")]
    Makers,
    #[serde(rename = "Много моделей по одному ключу")]
    Hubs,
    #[serde(rename = "Другой адрес")]
    Other,
}

/// What a service needs besides the key: a part of its address or of its headers.
#[derive(Debug, Serialize)]
pub struct Extra {
    pub label: &'static str,
    pub hint: &'static str,
}

/// The window gets what the form shows.
#[derive(Debug, Serialize)]
pub struct Service {
    /// Goes into the journal and into the file of connections.
    pub id: &'static str,
    pub name: &'static str,
    /// By what else people know it. Empty: nothing.
    pub also: &'static str,
    pub group: Group,
    #[serde(skip)]
    pub format: Format,
    /// Where it answers. `{}` stands for the extra field.
    pub address: &'static str,
    pub extra: Option<Extra>,
    /// It answers nobody without a key.
    pub key: bool,
    /// Where the person gets the key and sees what was spent.
    pub page: Option<&'static str>,
    /// The usual memory of its models in tokens, for when its list does not tell.
    #[serde(skip)]
    pub window: Option<usize>,
    /// Where its list of models is, the first that answers. From the address, or from the root of the server if it begins
    /// with `/`. Empty: where the format has it.
    #[serde(skip)]
    pub lists: &'static [&'static str],
    /// Its list does not name what may be asked. The person types the name, and this says which one.
    pub typed: Option<&'static str>,
    /// The fields that ask a model to think less, one attempt after another. Empty: those of the format.
    #[serde(skip)]
    pub calm: &'static [&'static str],
    /// How long an answer to ask for: without it the service cuts the answer short or refuses.
    #[serde(skip)]
    pub longest: Option<u32>,
    /// It takes the request for a count of tokens (`stream_options`).
    #[serde(skip)]
    pub usage: bool,
}

const PLAIN: Service = Service {
    id: "",
    name: "",
    also: "",
    group: Group::Other,
    format: Format::OpenaiChat,
    address: "",
    extra: None,
    key: true,
    page: None,
    window: None,
    lists: &[],
    typed: None,
    calm: &[],
    longest: None,
    usage: true,
};
const HERE: Service = Service { group: Group::Here, key: false, ..PLAIN };
const RUSSIAN: Service = Service { group: Group::Russian, ..PLAIN };
const MAKER: Service = Service { group: Group::Makers, ..PLAIN };
const HUB: Service = Service { group: Group::Hubs, ..PLAIN };

const NO_EFFORT: &str = r#"{"reasoning_effort":"none"}"#;
const LOW_EFFORT: &str = r#"{"reasoning_effort":"low"}"#;
const NOT_THINKING: &str = r#"{"enable_thinking":false}"#;
const NOT_THINKING_TEMPLATE: &str = r#"{"chat_template_kwargs":{"enable_thinking":false}}"#;
const THINKING_OFF: &str = r#"{"thinking":{"type":"disabled"}}"#;
const THINKING_OFF_OR_LOW: &str = r#"{"thinking":{"type":"disabled"},"reasoning_effort":"low"}"#;
const REASONING_OFF: &str = r#"{"reasoning":{"enabled":false}}"#;
const REASONING_LOW: &str = r#"{"reasoning":{"effort":"low"}}"#;

static SERVICES: [Service; 36] = [
    // The addresses are in numbers: `localhost` is first looked for where these programs do not listen.
    Service { id: "ollama", name: "Ollama", format: Format::Ollama, address: "http://127.0.0.1:11434", ..HERE },
    Service { id: "lmstudio", name: "LM Studio", address: "http://127.0.0.1:1234/v1", lists: &["/api/v1/models", "models"], ..HERE },
    Service { id: "llamacpp", name: "llama.cpp", address: "http://127.0.0.1:8080/v1", calm: &[NOT_THINKING_TEMPLATE], ..HERE },
    Service {
        id: "gigachat",
        name: "GigaChat",
        also: "Сбер",
        format: Format::Gigachat,
        address: "https://api.giga.chat/v1",
        page: Some("https://developers.sber.ru/studio/workspaces"),
        window: Some(128_000),
        ..RUSSIAN
    },
    Service {
        id: "yandex",
        name: "YandexGPT",
        also: "Yandex AI Studio",
        address: "https://ai.api.cloud.yandex.net/v1",
        extra: Some(Extra { label: "Идентификатор каталога", hint: "Стоит в консоли рядом с названием каталога, начинается с b1g" }),
        page: Some("https://aistudio.yandex.ru/"),
        window: Some(32_768),
        ..RUSSIAN
    },
    Service {
        id: "cloudru",
        name: "Cloud.ru",
        also: "Evolution Foundation Models",
        address: "https://foundation-models.api.cloud.ru/v1",
        page: Some("https://console.cloud.ru/"),
        calm: &[NOT_THINKING_TEMPLATE],
        ..RUSSIAN
    },
    Service {
        id: "openai",
        name: "OpenAI",
        format: Format::OpenaiResponses,
        address: "https://api.openai.com/v1",
        page: Some("https://platform.openai.com/api-keys"),
        window: Some(128_000),
        ..MAKER
    },
    Service {
        id: "anthropic",
        name: "Anthropic",
        also: "Claude",
        format: Format::Anthropic,
        address: "https://api.anthropic.com",
        page: Some("https://platform.claude.com/settings/keys"),
        window: Some(200_000),
        ..MAKER
    },
    Service {
        id: "gemini",
        name: "Google Gemini",
        format: Format::GoogleInteractions,
        address: "https://generativelanguage.googleapis.com/v1beta",
        page: Some("https://aistudio.google.com/apikey"),
        ..MAKER
    },
    Service {
        id: "deepseek",
        name: "DeepSeek",
        address: "https://api.deepseek.com",
        page: Some("https://platform.deepseek.com/api_keys"),
        window: Some(1_000_000),
        calm: &[THINKING_OFF],
        ..MAKER
    },
    Service {
        id: "mistral",
        name: "Mistral",
        address: "https://api.mistral.ai/v1",
        page: Some("https://console.mistral.ai/api-keys"),
        calm: &[NO_EFFORT, LOW_EFFORT],
        usage: false,
        ..MAKER
    },
    Service {
        id: "xai",
        name: "xAI",
        also: "Grok",
        address: "https://api.x.ai/v1",
        page: Some("https://console.x.ai/"),
        window: Some(131_072),
        ..MAKER
    },
    Service {
        id: "cohere",
        name: "Cohere",
        format: Format::Cohere,
        address: "https://api.cohere.com",
        page: Some("https://dashboard.cohere.com/api-keys"),
        ..MAKER
    },
    Service {
        id: "perplexity",
        name: "Perplexity",
        format: Format::OpenaiResponses,
        address: "https://api.perplexity.ai/v1",
        page: Some("https://console.perplexity.ai/"),
        window: Some(128_000),
        ..MAKER
    },
    Service {
        id: "qwen",
        name: "Qwen",
        also: "Alibaba",
        address: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        page: Some("https://modelstudio.console.alibabacloud.com/"),
        window: Some(128_000),
        calm: &[NOT_THINKING, LOW_EFFORT],
        ..MAKER
    },
    Service {
        id: "kimi",
        name: "Kimi",
        also: "Moonshot",
        address: "https://api.moonshot.ai/v1",
        page: Some("https://platform.kimi.ai/console/api-keys"),
        calm: &[THINKING_OFF_OR_LOW, LOW_EFFORT, THINKING_OFF],
        ..MAKER
    },
    Service {
        id: "glm",
        name: "GLM",
        also: "Z.ai",
        address: "https://api.z.ai/api/paas/v4",
        page: Some("https://z.ai/manage-apikey/apikey-list"),
        window: Some(128_000),
        calm: &[THINKING_OFF_OR_LOW, LOW_EFFORT],
        ..MAKER
    },
    Service {
        id: "minimax",
        name: "MiniMax",
        address: "https://api.minimax.io/v1",
        page: Some("https://platform.minimax.io/console/keys"),
        window: Some(200_000),
        calm: &[THINKING_OFF_OR_LOW, LOW_EFFORT, THINKING_OFF],
        ..MAKER
    },
    Service {
        id: "openrouter",
        name: "OpenRouter",
        address: "https://openrouter.ai/api/v1",
        page: Some("https://openrouter.ai/settings/keys"),
        calm: &[REASONING_OFF, REASONING_LOW],
        ..HUB
    },
    Service {
        id: "groq",
        name: "Groq",
        address: "https://api.groq.com/openai/v1",
        page: Some("https://console.groq.com/keys"),
        calm: &[NO_EFFORT, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "together",
        name: "Together",
        address: "https://api.together.xyz/v1",
        page: Some("https://api.together.ai/settings/api-keys"),
        calm: &[REASONING_OFF, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "fireworks",
        name: "Fireworks",
        address: "https://api.fireworks.ai/inference/v1",
        page: Some("https://app.fireworks.ai/settings/users/api-keys"),
        calm: &[NO_EFFORT, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "cerebras",
        name: "Cerebras",
        address: "https://api.cerebras.ai/v1",
        page: Some("https://cloud.cerebras.ai/"),
        window: Some(128_000),
        calm: &[NO_EFFORT, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "sambanova",
        name: "SambaNova",
        address: "https://api.sambanova.ai/v1",
        page: Some("https://cloud.sambanova.ai/apis"),
        ..HUB
    },
    Service {
        id: "huggingface",
        name: "Hugging Face",
        address: "https://router.huggingface.co/v1",
        page: Some("https://huggingface.co/settings/tokens"),
        calm: &[NO_EFFORT, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "nvidia",
        name: "NVIDIA",
        address: "https://integrate.api.nvidia.com/v1",
        page: Some("https://build.nvidia.com/settings/api-keys"),
        window: Some(128_000),
        longest: Some(4096),
        ..HUB
    },
    Service {
        id: "novita",
        name: "Novita",
        address: "https://api.novita.ai/openai/v1",
        page: Some("https://novita.ai/settings/key-management"),
        calm: &[NOT_THINKING, LOW_EFFORT],
        longest: Some(8192),
        ..HUB
    },
    Service {
        id: "deepinfra",
        name: "DeepInfra",
        address: "https://api.deepinfra.com/v1/openai",
        page: Some("https://deepinfra.com/dash/keys"),
        calm: &[NO_EFFORT, LOW_EFFORT],
        ..HUB
    },
    Service {
        id: "nebius",
        name: "Nebius",
        address: "https://api.tokenfactory.nebius.com/v1",
        page: Some("https://tokenfactory.nebius.com/"),
        lists: &["models?verbose=true"],
        ..HUB
    },
    Service {
        id: "siliconflow",
        name: "SiliconFlow",
        address: "https://api.siliconflow.com/v1",
        page: Some("https://cloud.siliconflow.com/account/ak"),
        window: Some(128_000),
        lists: &["models?type=text&sub_type=chat"],
        calm: &[NOT_THINKING],
        longest: Some(8192),
        ..HUB
    },
    Service {
        id: "vercel",
        name: "Vercel",
        also: "AI Gateway",
        address: "https://ai-gateway.vercel.sh/v1",
        page: Some("https://vercel.com/d?to=%2F%5Bteam%5D%2F%7E%2Fai-gateway%2Fapi-keys"),
        calm: &[REASONING_OFF, REASONING_LOW],
        ..HUB
    },
    Service {
        id: "ollamacloud",
        name: "Ollama Cloud",
        format: Format::Ollama,
        address: "https://ollama.com",
        page: Some("https://ollama.com/settings/keys"),
        ..HUB
    },
    Service {
        id: "azure",
        name: "Microsoft Azure",
        also: "Azure OpenAI",
        address: "https://{}.openai.azure.com/openai/v1",
        extra: Some(Extra { label: "Имя ресурса", hint: "Начало адреса ресурса, до .openai.azure.com" }),
        page: Some("https://ai.azure.com/"),
        window: Some(128_000),
        typed: Some("Имя развёртывания (deployment), как оно названо в Azure"),
        ..HUB
    },
    Service {
        id: "bedrock",
        name: "Amazon Bedrock",
        address: "https://bedrock-mantle.{}.api.aws/v1",
        extra: Some(Extra { label: "Регион", hint: "Тот, где создан ключ. Например, us-east-1" }),
        page: Some("https://console.aws.amazon.com/bedrock/home#/api-keys"),
        window: Some(128_000),
        ..HUB
    },
    Service {
        id: "cloudflare",
        name: "Cloudflare",
        also: "Workers AI",
        address: "https://api.cloudflare.com/client/v4/accounts/{}/ai/v1",
        extra: Some(Extra { label: "Номер счёта (Account ID)", hint: "32 знака, стоит в адресе панели Cloudflare" }),
        page: Some("https://dash.cloudflare.com/profile/api-tokens"),
        lists: &["/client/v4/accounts/{}/ai/models/search?format=openrouter&task=Text%20Generation&per_page=1000"],
        longest: Some(8192),
        ..HUB
    },
    Service { id: CUSTOM, name: "Другой адрес", key: false, ..PLAIN },
];

pub fn all() -> &'static [Service] {
    &SERVICES
}
pub fn find(id: &str) -> Option<&'static Service> {
    SERVICES.iter().find(|service| service.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::HashSet;

    #[test]
    fn every_service_of_the_table_is_whole() {
        let mut ids = HashSet::new();
        for service in all() {
            let id = service.id;
            assert!(ids.insert(id), "{id} стоит дважды");
            assert!(id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{id}: номер идёт в журнал и в файл");
            assert!(!service.name.trim().is_empty(), "{id}");
            if id == CUSTOM {
                assert_eq!((service.address, service.page, service.lists.len()), ("", None, 0));
                continue;
            }
            let here = service.group == Group::Here;
            let address = service.address.replace("{}", "part");
            let url = url::Url::parse(&address).unwrap_or_else(|_| panic!("{id}: {address}"));
            assert_eq!(url.scheme(), if here { "http" } else { "https" }, "{id}");
            assert!(!address.ends_with('/') && url.query().is_none() && url.username().is_empty(), "{id}: {address}");
            assert_eq!(service.key, !here, "{id}: без ключа отвечает только свой компьютер");
            assert_eq!(service.page.is_some(), !here, "{id}: страница с ключами");
            assert!(service.page.is_none_or(|page| page.starts_with("https://")), "{id}");
            if service.address.contains("{}") || service.lists.iter().any(|list| list.contains("{}")) {
                assert!(service.extra.is_some(), "{id}: нечем заполнить адрес");
            }
            assert!(service.calm.iter().all(|fields| matches!(serde_json::from_str(fields), Ok(Value::Object(fields)) if !fields.is_empty())), "{id}");
            assert!(service.window.is_none_or(|window| (4096..=2_000_000).contains(&window)), "{id}");
        }
        let of = |group| all().iter().filter(|service| service.group == group).count();
        assert_eq!([of(Group::Here), of(Group::Russian), of(Group::Makers), of(Group::Hubs), of(Group::Other)], [3, 3, 12, 17, 1]);
        let groups: Vec<_> = all().iter().map(|service| service.group as u8).collect();
        assert!(groups.is_sorted(), "части идут одна за другой");
    }
    #[test]
    fn a_service_is_found_by_its_number() {
        assert_eq!(find("deepseek").map(|service| service.name), Some("DeepSeek"));
        assert_eq!(find(CUSTOM).map(|service| service.group), Some(Group::Other));
        assert!(find("DeepSeek").is_none() && find("").is_none());
    }
}
