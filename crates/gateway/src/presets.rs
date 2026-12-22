//! Built-in provider presets for Urmate Local Gateway.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.
//! `adapter` (provider dialect): "openai-chat" | "responses" | "anthropic" | "gemini".
//! Models are sensible defaults; users can edit them or use model discovery.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub adapter: &'static str,
    pub base_url: &'static str,
    pub models: &'static [&'static str],
    pub category: &'static str,
    pub requires_api_key: bool,
    /// Environment variable the gateway falls back to when no key is stored.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub env_key: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub api_key_url: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub description: &'static str,
}

const fn p(
    id: &'static str, name: &'static str, adapter: &'static str, base_url: &'static str,
    models: &'static [&'static str], category: &'static str, requires_api_key: bool,
    env_key: &'static str, api_key_url: &'static str, description: &'static str,
) -> Preset {
    Preset { id, name, adapter, base_url, models, category, requires_api_key, env_key, api_key_url, description }
}

pub static PRESETS: &[Preset] = &[
    p("museai-local", "MuseAI (built-in)", "openai-chat", "http://127.0.0.1:8766/v1", &["museai-chat", "museai-image", "museai-video", "museai-tts"], "local", false, "", "", "Built-in MuseAI sidecar (chat, image, video, TTS with 1,298 voices). Start it from the MuseAI page; the gateway registers it as the first provider automatically."),
    p("gemini-web-local", "Gemini Web (built-in)", "openai-chat", "http://127.0.0.1:8767/v1", &["gemini-3.6-flash", "gemini-3.5-flash-thinking", "gemini-3.1-pro", "gemini-auto", "gemini-flash-lite"], "local", false, "", "", "Built-in Gemini Web sidecar: your own gemini.google.com session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the Gemini Web page."),
    p("chatgpt-web-local", "ChatGPT Web (built-in)", "openai-chat", "http://127.0.0.1:8768/v1", &["auto", "gpt-4o", "gpt-4o-mini", "o4-mini", "gpt-4.1"], "local", false, "", "", "Built-in ChatGPT Web sidecar: your own chatgpt.com session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the ChatGPT Web page."),
    p("claude-web-local", "Claude Web (built-in)", "openai-chat", "http://127.0.0.1:8769/v1", &["claude-sonnet-4", "claude-opus-4", "claude-3-7-sonnet", "claude-3-5-sonnet", "claude-3-5-haiku"], "local", false, "", "", "Built-in Claude Web sidecar: your own claude.ai session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the Claude Web page. Optional: pip install curl_cffi for Cloudflare checks."),
    p("openai", "OpenAI", "openai-chat", "https://api.openai.com/v1", &["gpt-4o", "gpt-4o-mini", "gpt-4.1", "gpt-4.1-mini", "o4-mini"], "cloud", true, "OPENAI_API_KEY", "https://platform.openai.com/api-keys", ""),
    p("openai-responses", "OpenAI (Responses API)", "responses", "https://api.openai.com/v1", &["gpt-4o", "gpt-4o-mini", "gpt-4.1", "o4-mini"], "cloud", true, "OPENAI_API_KEY", "https://platform.openai.com/api-keys", "OpenAI via the Responses API adapter."),
    p("anthropic", "Anthropic", "anthropic", "https://api.anthropic.com/v1", &["claude-sonnet-4-20250514", "claude-3-7-sonnet-latest", "claude-3-5-sonnet-latest", "claude-3-5-haiku-latest"], "cloud", true, "ANTHROPIC_API_KEY", "https://console.anthropic.com/settings/keys", ""),
    p("gemini", "Google Gemini", "gemini", "https://generativelanguage.googleapis.com/v1beta", &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"], "cloud", true, "GEMINI_API_KEY", "https://aistudio.google.com/app/apikey", ""),
    p("gemini-openai", "Google Gemini (OpenAI-compatible)", "openai-chat", "https://generativelanguage.googleapis.com/v1beta/openai", &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"], "cloud", true, "GEMINI_API_KEY", "https://aistudio.google.com/app/apikey", ""),
    p("xai", "xAI Grok", "openai-chat", "https://api.x.ai/v1", &["grok-4", "grok-3", "grok-3-mini", "grok-3-fast"], "cloud", true, "XAI_API_KEY", "https://console.x.ai", ""),
    p("deepseek", "DeepSeek", "openai-chat", "https://api.deepseek.com", &["deepseek-chat", "deepseek-reasoner"], "cloud", true, "DEEPSEEK_API_KEY", "https://platform.deepseek.com/api_keys", ""),
    p("kimi", "Kimi / Moonshot AI", "openai-chat", "https://api.moonshot.ai/v1", &["kimi-k2-0711-preview", "moonshot-v1-32k", "moonshot-v1-8k"], "cloud", true, "MOONSHOT_API_KEY", "https://platform.moonshot.ai/console/api-keys", ""),
    p("moonshot-cn", "Moonshot AI (CN)", "openai-chat", "https://api.moonshot.cn/v1", &["moonshot-v1-32k", "moonshot-v1-8k"], "cloud", true, "MOONSHOT_API_KEY", "", ""),
    p("qwen", "Qwen / Alibaba DashScope", "openai-chat", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", &["qwen-max", "qwen-plus", "qwen-turbo", "qwen3-235b-a22b"], "cloud", true, "DASHSCOPE_API_KEY", "https://bailian.console.alibabacloud.com", ""),
    p("glm", "GLM / Zhipu AI", "openai-chat", "https://open.bigmodel.cn/api/paas/v4", &["glm-4-plus", "glm-4-air", "glm-4-flash", "glm-4.5"], "cloud", true, "ZHIPU_API_KEY", "https://open.bigmodel.cn/usercenter/apikeys", ""),
    p("mistral", "Mistral AI", "openai-chat", "https://api.mistral.ai/v1", &["mistral-large-latest", "mistral-medium-latest", "mistral-small-latest", "codestral-latest"], "cloud", true, "MISTRAL_API_KEY", "https://console.mistral.ai/api-keys", ""),
    p("cohere", "Cohere", "openai-chat", "https://api.cohere.com/compatibility/v1", &["command-a-03-2025", "command-r-plus", "command-r"], "cloud", true, "COHERE_API_KEY", "https://dashboard.cohere.com/api-keys", ""),
    p("ai21", "AI21 Labs", "openai-chat", "https://api.ai21.com/studio/v1", &["jamba-large", "jamba-mini"], "cloud", true, "AI21_API_KEY", "https://studio.ai21.com/account/api-key", ""),
    p("perplexity", "Perplexity", "openai-chat", "https://api.perplexity.ai", &["sonar-pro", "sonar", "sonar-reasoning-pro"], "cloud", true, "PERPLEXITY_API_KEY", "https://www.perplexity.ai/account/api/keys", ""),
    p("minimax", "MiniMax", "openai-chat", "https://api.minimax.io/v1", &["MiniMax-M1", "abab6.5s-chat"], "cloud", true, "MINIMAX_API_KEY", "", ""),
    p("stepfun", "StepFun", "openai-chat", "https://api.stepfun.com/v1", &["step-2-16k", "step-1-8k"], "cloud", true, "STEPFUN_API_KEY", "", ""),
    p("baichuan", "Baichuan", "openai-chat", "https://api.baichuan-ai.com/v1", &["Baichuan4", "Baichuan3-Turbo"], "cloud", true, "BAICHUAN_API_KEY", "", ""),
    p("yi", "01.AI Yi", "openai-chat", "https://api.lingyiwanwu.com/v1", &["yi-large", "yi-medium", "yi-spark"], "cloud", true, "YI_API_KEY", "", ""),
    p("hunyuan", "Tencent Hunyuan", "openai-chat", "https://api.hunyuan.cloud.tencent.com/v1", &["hunyuan-turbos-latest", "hunyuan-large"], "cloud", true, "HUNYUAN_API_KEY", "", ""),
    p("qianfan", "Baidu Qianfan (ERNIE)", "openai-chat", "https://qianfan.baidubce.com/v2", &["ernie-4.0-turbo-8k", "ernie-3.5-8k"], "cloud", true, "QIANFAN_API_KEY", "", ""),
    p("volcengine-ark", "Volcengine Ark (Doubao)", "openai-chat", "https://ark.cn-beijing.volces.com/api/v3", &["doubao-pro-32k", "doubao-lite-32k"], "cloud", true, "ARK_API_KEY", "", ""),
    p("upstage", "Upstage Solar", "openai-chat", "https://api.upstage.ai/v1", &["solar-pro", "solar-mini"], "cloud", true, "UPSTAGE_API_KEY", "", ""),
    p("reka", "Reka AI", "openai-chat", "https://api.reka.ai/v1", &["reka-core", "reka-flash", "reka-edge"], "cloud", true, "REKA_API_KEY", "", ""),
    p("groq", "Groq", "openai-chat", "https://api.groq.com/openai/v1", &["llama-3.3-70b-versatile", "llama-3.1-8b-instant", "openai/gpt-oss-120b"], "cloud", true, "GROQ_API_KEY", "https://console.groq.com/keys", ""),
    p("cerebras", "Cerebras", "openai-chat", "https://api.cerebras.ai/v1", &["llama-3.3-70b", "llama3.1-8b", "qwen-3-32b"], "cloud", true, "CEREBRAS_API_KEY", "https://cloud.cerebras.ai", ""),
    p("sambanova", "SambaNova", "openai-chat", "https://api.sambanova.ai/v1", &["Meta-Llama-3.3-70B-Instruct", "Meta-Llama-3.1-8B-Instruct", "DeepSeek-R1"], "cloud", true, "SAMBANOVA_API_KEY", "https://cloud.sambanova.ai/apis", ""),
    p("fireworks", "Fireworks AI", "openai-chat", "https://api.fireworks.ai/inference/v1", &["accounts/fireworks/models/llama-v3p3-70b-instruct", "accounts/fireworks/models/deepseek-v3"], "cloud", true, "FIREWORKS_API_KEY", "https://fireworks.ai/account/api-keys", ""),
    p("together", "Together AI", "openai-chat", "https://api.together.xyz/v1", &["meta-llama/Llama-3.3-70B-Instruct-Turbo", "deepseek-ai/DeepSeek-V3", "Qwen/Qwen2.5-72B-Instruct-Turbo"], "cloud", true, "TOGETHER_API_KEY", "https://api.together.ai/settings/api-keys", ""),
    p("deepinfra", "DeepInfra", "openai-chat", "https://api.deepinfra.com/v1/openai", &["meta-llama/Meta-Llama-3.1-70B-Instruct", "deepseek-ai/DeepSeek-V3"], "cloud", true, "DEEPINFRA_API_KEY", "https://deepinfra.com/dash/api_keys", ""),
    p("hyperbolic", "Hyperbolic", "openai-chat", "https://api.hyperbolic.xyz/v1", &["meta-llama/Meta-Llama-3.1-70B-Instruct", "deepseek-ai/DeepSeek-V3"], "cloud", true, "HYPERBOLIC_API_KEY", "", ""),
    p("novita", "Novita AI", "openai-chat", "https://api.novita.ai/v3/openai", &["meta-llama/llama-3.3-70b-instruct", "deepseek/deepseek-v3-0324"], "cloud", true, "NOVITA_API_KEY", "", ""),
    p("siliconflow", "SiliconFlow", "openai-chat", "https://api.siliconflow.com/v1", &["Qwen/Qwen2.5-72B-Instruct", "deepseek-ai/DeepSeek-V3", "meta-llama/Llama-3.3-70B-Instruct"], "cloud", true, "SILICONFLOW_API_KEY", "", ""),
    p("nvidia-nim", "NVIDIA NIM", "openai-chat", "https://integrate.api.nvidia.com/v1", &["meta/llama-3.3-70b-instruct", "deepseek-ai/deepseek-r1", "qwen/qwen2.5-coder-32b-instruct"], "cloud", true, "NVIDIA_API_KEY", "https://build.nvidia.com", ""),
    p("nebius", "Nebius AI Studio", "openai-chat", "https://api.studio.nebius.com/v1", &["meta-llama/Meta-Llama-3.1-70B-Instruct", "deepseek-ai/DeepSeek-V3"], "cloud", true, "NEBIUS_API_KEY", "", ""),
    p("friendli", "FriendliAI", "openai-chat", "https://api.friendli.ai/serverless/v1", &["meta-llama-3.1-70b-instruct", "meta-llama-3.1-8b-instruct"], "cloud", true, "FRIENDLI_API_KEY", "", ""),
    p("lepton", "Lepton AI", "openai-chat", "https://api.lepton.ai/api/v1", &["llama3-70b", "llama3-8b"], "cloud", true, "LEPTON_API_KEY", "", ""),
    p("openrouter", "OpenRouter", "openai-chat", "https://openrouter.ai/api/v1", &["openai/gpt-4o-mini", "anthropic/claude-3.5-sonnet", "google/gemini-2.0-flash-001", "deepseek/deepseek-chat"], "router", true, "OPENROUTER_API_KEY", "https://openrouter.ai/keys", ""),
    p("requesty", "Requesty", "openai-chat", "https://router.requesty.ai/v1", &["openai/gpt-4o-mini", "anthropic/claude-3-5-sonnet-latest"], "router", true, "REQUESTY_API_KEY", "", ""),
    p("portkey", "Portkey", "openai-chat", "https://api.portkey.ai/v1", &["gpt-4o-mini"], "router", true, "PORTKEY_API_KEY", "", ""),
    p("huggingface", "Hugging Face Inference", "openai-chat", "https://router.huggingface.co/v1", &["meta-llama/Llama-3.3-70B-Instruct", "deepseek-ai/DeepSeek-V3"], "cloud", true, "HF_TOKEN", "https://huggingface.co/settings/tokens", ""),
    p("replicate", "Replicate", "openai-chat", "https://api.replicate.com/v1", &["meta/meta-llama-3-70b-instruct"], "cloud", true, "REPLICATE_API_TOKEN", "https://replicate.com/account/api-tokens", ""),
    p("venice", "Venice AI", "openai-chat", "https://api.venice.ai/api/v1", &["llama-3.3-70b", "venice-uncensored"], "cloud", true, "VENICE_API_KEY", "", ""),
    p("chutes", "Chutes AI", "openai-chat", "https://llm.chutes.ai/v1", &["deepseek-ai/DeepSeek-V3-0324", "Qwen/Qwen3-32B"], "cloud", true, "CHUTES_API_KEY", "", ""),
    p("github-models", "GitHub Models", "openai-chat", "https://models.github.ai/inference", &["openai/gpt-4o", "openai/gpt-4o-mini", "meta/Llama-3.3-70B-Instruct"], "cloud", true, "GITHUB_TOKEN", "", ""),
    p("azure-openai", "Azure OpenAI", "openai-chat", "https://YOUR-RESOURCE.openai.azure.com/openai/v1", &["gpt-4o", "gpt-4o-mini"], "cloud", true, "AZURE_OPENAI_API_KEY", "", "Replace YOUR-RESOURCE with your Azure resource name; model = your deployment name."),
    p("cloudflare-workers-ai", "Cloudflare Workers AI", "openai-chat", "https://api.cloudflare.com/client/v4/accounts/YOUR_ACCOUNT_ID/ai/v1", &["@cf/meta/llama-3.1-8b-instruct", "@cf/meta/llama-3.3-70b-instruct-fp8-fast"], "cloud", true, "CLOUDFLARE_API_TOKEN", "", "Replace YOUR_ACCOUNT_ID with your Cloudflare account id."),
    p("databricks", "Databricks Model Serving", "openai-chat", "https://YOUR-WORKSPACE.cloud.databricks.com/serving-endpoints", &["databricks-meta-llama-3-3-70b-instruct"], "cloud", true, "DATABRICKS_TOKEN", "", "Replace YOUR-WORKSPACE with your Databricks workspace host."),
    p("bedrock-mantle", "AWS Bedrock (OpenAI-compatible)", "openai-chat", "https://bedrock-mantle.us-east-1.api.aws/v1", &["openai.gpt-oss-120b"], "cloud", true, "AWS_BEARER_TOKEN_BEDROCK", "", "Change the region in the base URL if needed."),
    p("ollama-cloud", "Ollama Cloud", "openai-chat", "https://ollama.com/v1", &["gpt-oss:120b", "gpt-oss:20b"], "cloud", true, "OLLAMA_API_KEY", "", ""),
    p("ollama", "Ollama (local)", "openai-chat", "http://127.0.0.1:11434/v1", &["llama3.1", "qwen2.5-coder", "mistral"], "local", false, "", "", ""),
    p("lm-studio", "LM Studio (local)", "openai-chat", "http://127.0.0.1:1234/v1", &["local-model"], "local", false, "", "", "Model id = the model loaded in LM Studio; use Test to discover it."),
    p("vllm", "vLLM (local)", "openai-chat", "http://127.0.0.1:8000/v1", &["local-model"], "local", false, "", "", ""),
    p("llama-cpp", "llama.cpp server (local)", "openai-chat", "http://127.0.0.1:8080/v1", &["local-model"], "local", false, "", "", ""),
    p("localai", "LocalAI (local)", "openai-chat", "http://127.0.0.1:8080/v1", &["local-model"], "local", false, "", "", ""),
    p("jan", "Jan (local)", "openai-chat", "http://127.0.0.1:1337/v1", &["local-model"], "local", false, "", "", ""),
    p("litellm", "LiteLLM Proxy (local)", "openai-chat", "http://127.0.0.1:4000/v1", &["gpt-4o-mini"], "local", false, "", "", ""),
    p("text-generation-webui", "Text Generation WebUI (local)", "openai-chat", "http://127.0.0.1:5000/v1", &["local-model"], "local", false, "", "", ""),
    p("koboldcpp", "KoboldCpp (local)", "openai-chat", "http://127.0.0.1:5001/v1", &["local-model"], "local", false, "", "", ""),
    p("gpt4all", "GPT4All (local)", "openai-chat", "http://127.0.0.1:4891/v1", &["local-model"], "local", false, "", "", ""),
];

pub fn get_preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|x| x.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn at_least_sixty_unique_presets() {
        assert!(PRESETS.len() >= 60, "only {} presets", PRESETS.len());
        let mut seen = HashSet::new();
        for preset in PRESETS {
            assert!(seen.insert(preset.id), "duplicate preset {}", preset.id);
            assert!(preset.base_url.starts_with("http"), "{}", preset.id);
            assert!(!preset.models.is_empty(), "{}", preset.id);
            assert!(["openai-chat", "responses", "anthropic", "gemini"].contains(&preset.adapter), "{}", preset.id);
            if preset.requires_api_key {
                assert!(!preset.env_key.is_empty(), "{} needs env_key", preset.id);
            }
        }
    }

    #[test]
    fn key_presets_present() {
        for id in ["openai", "openai-responses", "anthropic", "gemini", "xai", "deepseek",
                   "kimi", "qwen", "glm", "groq", "openrouter", "ollama", "lm-studio",
                   "azure-openai", "nvidia-nim", "vllm", "museai-local"] {
            assert!(get_preset(id).is_some(), "missing {id}");
        }
        let local = get_preset("museai-local").unwrap();
        assert_eq!(local.base_url, "http://127.0.0.1:8766/v1");
        assert!(!local.requires_api_key);
        assert_eq!(get_preset("openai-responses").unwrap().adapter, "responses");
        assert_eq!(get_preset("anthropic").unwrap().env_key, "ANTHROPIC_API_KEY");
    }
}
