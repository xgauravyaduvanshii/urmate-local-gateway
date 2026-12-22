//! Built-in provider presets for Urmate Local Gateway.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.
//! `adapter` (provider dialect): "openai-chat" | "responses" | "anthropic" | "gemini" | "freemodels".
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
    p("gemini-web-local", "Gemini Web (built-in)", "openai-chat", "http://127.0.0.1:8767/v1", &["gemini-auto", "gemini-helium", "gemini-neon", "gemini-carbon"], "local", false, "", "", "Built-in Gemini Web sidecar: your own gemini.google.com session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the Gemini Web page."),
    p("chatgpt-web-local", "ChatGPT Web (built-in)", "openai-chat", "http://127.0.0.1:8768/v1", &["latest", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna", "gpt-6-sol", "gpt-6.1-sol", "gpt-6-astra", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"], "local", false, "", "", "Built-in ChatGPT Web sidecar: your own chatgpt.com session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the ChatGPT Web page."),
    p("claude-web-local", "Claude Web (built-in)", "openai-chat", "http://127.0.0.1:8769/v1", &["claude-sonnet-5.6", "claude-haiku-5.5", "claude-fable-5.2", "claude-fable-5.1", "claude-fable-5", "claude-opus-5.6", "claude-opus-5.5", "claude-opus-5", "claude-opus-4.8", "claude-opus-4.7", "claude-opus-4.6", "claude-opus-3"], "local", false, "", "", "Built-in Claude Web sidecar: your own claude.ai session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the Claude Web page. Optional: pip install curl_cffi for Cloudflare checks."),
    p("grok-web-local", "Grok Web (built-in)", "openai-chat", "http://127.0.0.1:8770/v1", &["grok-fast", "grok-auto", "grok-expert", "grok-heavy", "grok-imagine"], "local", false, "", "", "Built-in Grok Web sidecar: your own grok.com session as an OpenAI provider, no API key. Sync cookies with the extension and start it from the Grok Web page. grok-imagine is a phase-2 stub."),
    p("fmodels", "FreeModels", "freemodels", "https://freemodels-chat.freemodels.workers.dev", &["gpt-6-astra"], "free", false, "", "", "FreeModels: free chat with no API key. Tools work through gateway prompt emulation; vision is not supported."),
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

// ---------- Built-in OAuth presets ----------
//
// One-click sign-in presets seeded in code and merged with the user's
// `oauthProviders` config (a user entry with the same id overrides the
// preset). Rules these presets follow:
//
// * NO client secrets, ever. Only public-client flows: PKCE (S256) or
//   RFC 8628 device code, where the client id alone identifies the app.
// * A client id is only seeded where the flow is a public-client flow
//   (PKCE or device code, no secret at exchange/refresh): OpenAI's
//   dynamic registration (`dynamic_agent_client`), OpenRouter's
//   no-registration PKCE flow, and the public installed-app clients
//   shipped in vendor CLIs/editors (xAI, Kimi Code, Qwen Code,
//   Anthropic Claude Code, VS Code's GitHub app for GitHub/Copilot).
//   Consent screens may name that product family; we send truthful
//   attribution where the provider supports it (e.g. xAI `referrer`).
// * Where token exchange requires a client secret (Google
//   Antigravity) or no public client exists (Hugging Face,
//   Google/Gemini), the preset is an own-app template: endpoints and
//   scopes prefilled, client id blank, Connect disabled until the
//   user registers their own app and pastes its client id (plus the
//   env-var name holding its secret, where Google requires one).
//   Secrets are never copied or embedded. Nothing is faked.

use crate::config::{Config, OAuthProvider};

#[derive(Debug, Clone)]
pub struct OAuthPreset {
    pub id: &'static str,
    pub name: &'static str,
    /// "chatgpt-dynamic" | "openrouter-pkce" | "device" | "pkce" |
    /// "own-app-device" | "own-app-pkce"
    pub flow: &'static str,
    pub auth_url: &'static str,
    pub token_url: &'static str,
    pub device_url: &'static str,
    /// Public client id; empty for OpenRouter (none exists) and for
    /// own-app templates (the user supplies their own).
    pub client_id: &'static str,
    pub scopes: &'static [&'static str],
    pub description: &'static str,
    /// Where the flow/endpoints were verified (public docs/source).
    pub source_url: &'static str,
    /// Where the user registers their own app (own-app templates).
    pub setup_url: &'static str,
    pub requires_own_app: bool,
    /// Device flow also carries a PKCE challenge (Qwen).
    pub device_pkce: bool,
    /// Extra form fields for the device-authorization request.
    pub device_params: &'static [(&'static str, &'static str)],
    /// Extra form fields for every token request (exchange + refresh).
    pub token_params: &'static [(&'static str, &'static str)],
    /// Provider's own loopback callback port (0 = gateway port).
    /// Each browser-flow provider listens on ITS port, as its
    /// registered redirect URI expects.
    pub callback_port: u16,
    pub callback_path: &'static str,
    /// Extra authorize-URL query params.
    pub auth_params: &'static [(&'static str, &'static str)],
}

impl OAuthPreset {
    pub fn to_provider(&self) -> OAuthProvider {
        OAuthProvider {
            id: self.id.to_string(),
            name: self.name.to_string(),
            auth_url: self.auth_url.to_string(),
            token_url: self.token_url.to_string(),
            device_url: self.device_url.to_string(),
            client_id: self.client_id.to_string(),
            client_secret_env: String::new(),
            scopes: self.scopes.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }
    /// True when Connect can start without the user configuring anything.
    pub fn one_click(&self) -> bool {
        !self.requires_own_app
    }
}

const fn op(
    id: &'static str, name: &'static str, flow: &'static str,
    auth_url: &'static str, token_url: &'static str, device_url: &'static str,
    client_id: &'static str, scopes: &'static [&'static str],
    description: &'static str, source_url: &'static str,
) -> OAuthPreset {
    OAuthPreset {
        id, name, flow, auth_url, token_url, device_url, client_id, scopes,
        description, source_url, setup_url: "", requires_own_app: false,
        device_pkce: false, device_params: &[], token_params: &[],
        callback_port: 0, callback_path: "/callback", auth_params: &[],
    }
}

pub static OAUTH_PRESETS: &[OAuthPreset] = &[
    // OpenAI Sign in with ChatGPT, open-source dynamic registration:
    // `dynamic_agent_client` is only the first-time entrypoint; the
    // callback issues a per-user client id which we store with the
    // token and reuse for exchange/refresh/re-sign-in. Loopback
    // redirect must be http://127.0.0.1:<port>/auth/callback.
    op("chatgpt", "ChatGPT (Sign in with ChatGPT)", "chatgpt-dynamic",
       "https://auth.openai.com/api/accounts/authorize",
       "https://auth.openai.com/api/accounts/oauth/token", "",
       "dynamic_agent_client",
       &["openid", "profile", "email", "offline_access", "resource.invoke", "chatgpt.tokens.use.direct"],
       "One click: OpenAI registers this app for your ChatGPT account at first sign-in (no client id or secret to paste) and issues it a client id. Browser and gateway must be on the same machine (loopback callback). ChatGPT plan usage needs an eligible Plus/Pro plan.",
       "https://developers.openai.com/siwc/token-sharing-open-source/sign-in"),
    // OpenRouter: no client registration at all; PKCE exchange returns
    // an API key, which Connect also saves into the OpenRouter provider.
    op("openrouter", "OpenRouter", "openrouter-pkce",
       "https://openrouter.ai/auth",
       "https://openrouter.ai/api/v1/auth/keys", "",
       "", &[],
       "One click: OpenRouter's PKCE sign-in needs no client id or secret. It returns an API key, which is saved into your OpenRouter provider so models work immediately.",
       "https://openrouter.ai/docs/guides/overview/auth/oauth"),
    // xAI: shared public Grok CLI device-flow client (no secret, no
    // per-app registration program). `referrer` is xAI's requested
    // attribution so logins name this app, not Grok CLI.
    OAuthPreset {
        callback_port: 56121,
        device_params: &[("referrer", "urmate-local-gateway")],
        ..op("xai-grok", "xAI Grok", "device",
       "https://auth.x.ai/oauth2/authorize",
       "https://auth.x.ai/oauth2/token",
       "https://auth.x.ai/oauth2/device/code",
       "b1a00492-073a-47ea-816f-4c329264a828",
       &["openid", "profile", "email", "offline_access", "grok-cli:access", "api:access"],
       "One click device-code sign-in with your SuperGrok / X Premium account, using xAI's shared public Grok CLI client (no secret; the consent screen may name Grok). We identify this app to xAI with referrer=urmate-local-gateway.",
       "https://pkg.go.dev/github.com/router-for-me/CLIProxyAPI/v7@v7.2.78/internal/auth/xai")
    },
    // Kimi Code: public device-flow client from Moonshot's kimi-cli;
    // the endpoint requires X-Msh-* device headers (added by the
    // gateway with a stable per-install device id).
    op("kimi-code", "Kimi Code", "device",
       "",
       "https://auth.kimi.com/api/oauth/token",
       "https://auth.kimi.com/api/oauth/device_authorization",
       "17e5f671-d194-4dfb-9706-5516cb48c098",
       &[],
       "One click device-code sign-in with your Kimi account (Kimi Code membership), using the public Kimi Code device-flow client (no secret).",
       "https://github.com/anomalyco/opencode/issues/12156"),
    // Qwen Code: current subscription device flow at auth.qwen.ai with
    // the qwen-code-cli public client; device request carries PKCE.
    OAuthPreset {
        device_pkce: true,
        ..op("qwen-code", "Qwen Code", "device",
       "",
       "https://auth.qwen.ai/api/oauth/token",
       "https://auth.qwen.ai/api/oauth/device/code",
       "qwen-code-cli",
       &["model:invoke", "profile:read"],
       "One click device-code sign-in with your Qwen account (Plus/Pro subscription for Qwen Code), using the public qwen-code-cli device-flow client with PKCE (no secret).",
       "https://npm.io/package/opencode-qwen-plugin")
    },
    // ---- Own-app templates: endpoints/scopes prefilled, the user
    // registers their own app and pastes only its client id. ----
    // GitHub + Copilot share the public VS Code GitHub OAuth app
    // client: device flow, scope read:user, no secret. That client is
    // also what copilot_internal/v2/token accepts.
    op("github", "GitHub", "device",
       "https://github.com/login/oauth/authorize",
       "https://github.com/login/oauth/access_token",
       "https://github.com/login/device/code",
       "Iv1.b507a08c87ecfe98", &["read:user"],
       "One click device-code sign-in (verify at github.com/login/device) with the public VS Code GitHub OAuth app client (no secret; the consent screen may name VS Code).",
       "https://github.com/login/device"),
    OAuthPreset {
        requires_own_app: true,
        setup_url: "https://huggingface.co/settings/applications/new",
        ..op("huggingface", "Hugging Face (your own app)", "own-app-device",
       "https://huggingface.co/oauth/authorize",
       "https://huggingface.co/oauth/token",
       "https://huggingface.co/oauth/device",
       "", &["openid", "profile", "inference-api"],
       "OWN APP: Hugging Face has no shared public OAuth client (its inference auth is API tokens), so create a public (no-secret) Hugging Face OAuth app, then Edit this preset and paste its client id. Device flow is preferred; no secret needed for a public app.",
       "https://huggingface.co/docs/hub/oauth")
    },
    OAuthPreset {
        requires_own_app: true, callback_port: 51121,
        auth_params: &[("access_type", "offline"), ("prompt", "consent")],
        setup_url: "https://console.cloud.google.com/apis/credentials",
        ..op("google-gemini", "Google / Gemini (your own app)", "own-app-pkce",
       "https://accounts.google.com/o/oauth2/v2/auth",
       "https://oauth2.googleapis.com/token", "",
       "", &["openid", "email", "profile", "https://www.googleapis.com/auth/cloud-platform"],
       "OWN APP: there is no secret-free public Google/Gemini OAuth client to seed — Google token exchange for installed-app clients requires that client's secret, which we never ship. Create your own Google Cloud OAuth client, register the redirect URI shown above, then Edit this preset and paste its client id; if Google requires a secret for your client type, set it in an env var and name it in Client secret env.",
       "https://console.cloud.google.com/apis/credentials")
    },
    // Anthropic: public Claude Code installed-app client, PKCE S256,
    // JSON token exchange, no secret. Callback 54545/callback.
    OAuthPreset { callback_port: 54545, auth_params: &[("code", "true")],
        ..op("anthropic", "Anthropic Claude", "pkce",
       "https://claude.ai/oauth/authorize",
       "https://api.anthropic.com/v1/oauth/token", "",
       "9d1c250a-e61b-44d9-88ed-5944d1962f5e",
       &["org:create_api_key", "user:profile", "user:inference"],
       "One click browser sign-in (PKCE, callback port 54545 /callback) with the public Claude Code client (no secret; the consent screen may name Claude Code). Uses your Claude subscription, not an API key.",
       "https://claude.ai/oauth/authorize") },
    // ---- Full OAuth provider set (separate OAuth section) ----
    // Browser flows listen on each provider's own callback port.
    OAuthPreset { callback_port: 1455, callback_path: "/auth/callback",
        auth_params: &[("codex_cli_simplified_flow","true"),("originator","codex_cli_rs"),("id_token_add_organizations","true")],
        ..op("chatgpt-codex", "ChatGPT Codex", "pkce",
       "https://auth.openai.com/oauth/authorize",
       "https://auth.openai.com/oauth/token",
       "https://auth.openai.com/api/accounts/deviceauth/usercode",
       "app_EMoamEEZ73f0CkXaXp7hrann",
       &["openid","profile","email","offline_access","api.connectors.read","api.connectors.invoke"],
       "One click browser sign-in on callback port 1455 (/auth/callback), or device code at auth.openai.com/codex/device. Public installed-app client, PKCE, no secret.",
       "https://auth.openai.com/codex/device") },
    OAuthPreset { callback_port: 54545, auth_params: &[("code", "true")],
        ..op("anthropic2", "Anthropic Claude (second account)", "pkce",
       "https://claude.ai/oauth/authorize",
       "https://api.anthropic.com/v1/oauth/token", "",
       "9d1c250a-e61b-44d9-88ed-5944d1962f5e",
       &["org:create_api_key","user:profile","user:inference"],
       "One click browser sign-in (PKCE, callback port 54545 /callback), second Anthropic account slot. Same public Claude Code client as the Anthropic preset, no secret.",
       "https://claude.ai/oauth/authorize") },
    OAuthPreset { requires_own_app: true, callback_port: 51121,
        auth_params: &[("access_type", "offline"), ("prompt", "consent")],
        setup_url: "https://console.cloud.google.com/apis/credentials",
        ..op("google-antigravity", "Google Antigravity (your own app)", "own-app-pkce",
       "https://accounts.google.com/o/oauth2/v2/auth",
       "https://oauth2.googleapis.com/token", "",
       "", &["https://www.googleapis.com/auth/cloud-platform","https://www.googleapis.com/auth/userinfo.email","https://www.googleapis.com/auth/userinfo.profile","https://www.googleapis.com/auth/cclog","https://www.googleapis.com/auth/experimentsandconfigs"],
       "OWN APP: callback port 51121 (/callback), endpoints/scopes prefilled. The Antigravity client's token exchange and refresh require its client secret, which is never copied or shipped, so register your own Google OAuth client, paste its client id and name the env var holding its secret in Client secret env.",
       "https://console.cloud.google.com/apis/credentials") },
    op("github-copilot", "Muse", "device",
       "https://github.com/login/oauth/authorize",
       "https://github.com/login/oauth/access_token",
       "https://github.com/login/device/code",
       "Iv1.b507a08c87ecfe98", &["read:user"],
       "One click device-code sign-in (verify at github.com/login/device) with the public VS Code GitHub OAuth app client (no secret; consent may name VS Code), then the gateway exchanges the GitHub token at api.github.com/copilot_internal/v2/token for the Copilot API token. Needs an active Copilot subscription.",
       "https://github.com/login/device"),
    op("nous", "Nous Portal", "device",
       "", "https://portal.nousresearch.com/api/oauth/token",
       "https://portal.nousresearch.com/api/oauth/device/code",
       "hermes-cli", &["inference:invoke"],
       "One click device-code sign-in to Nous Portal; access token is the inference JWT for inference-api.nousresearch.com/v1.",
       "https://portal.nousresearch.com"),
    op("meta-muse", "Meta Muse", "device",
       "", "https://auth.meta.com/oidc/device/token/",
       "https://auth.meta.com/oidc/device/authorization/",
       "1031625952748946", &[],
       "One click device-code sign-in (verify at auth.meta.com/oauth/device). Public Muse Code client id, no secret. Needs an active Muse Code subscription.",
       "https://dev.meta.ai"),
    op("cursor", "Cursor", "cursor-poll",
       "https://cursor.com/loginDeepControl",
       "https://api2.cursor.sh/auth/poll", "",
       "", &[],
       "One click: opens cursor.com login (PKCE challenge + uuid), gateway polls api2.cursor.sh/auth/poll until approved. No client id or callback port.",
       "https://cursor.com/loginDeepControl"),
    OAuthPreset { callback_port: 5959,
        ..op("command-code", "Command Code", "command-code",
       "https://commandcode.ai/studio/auth/cli",
       "https://commandcode.ai", "",
       "", &[],
       "One click: sign in at commandcode.ai; it POSTs your API key to this gateway on callback port 5959 (/callback).",
       "https://commandcode.ai") },
    OAuthPreset { callback_port: 51733,
        ..op("orcarouter", "OrcaRouter", "orcarouter-pkce",
       "https://www.orcarouter.ai/auth",
       "https://www.orcarouter.ai/api/v1/auth/keys", "",
       "", &["api"],
       "One click PKCE sign-in on callback port 51733 (/callback); returns an API key for api.orcarouter.ai. No client id or secret.",
       "https://www.orcarouter.ai") },
    op("m365-copilot", "Microsoft 365 Copilot", "manual-pkce",
       "https://login.microsoftonline.com/organizations/oauth2/v2.0/authorize",
       "https://login.microsoftonline.com/organizations/oauth2/v2.0/token", "",
       "c0ab8ce9-e9a0-42e7-b064-33d422df41f1",
       &["openid","profile","offline_access","https://substrate.office.com/sydney/M365Chat.Read","https://substrate.office.com/sydney/sydney.readwrite"],
       "Browser sign-in with the public native client; Microsoft redirects to its nativeclient page — paste that final URL/code back here to finish. PKCE, no secret, no local port.",
       "https://login.microsoftonline.com"),
    op("kiro", "Kiro", "kiro-device",
       "", "https://prod.us-east-1.auth.desktop.kiro.dev/oauth/device/poll",
       "https://prod.us-east-1.auth.desktop.kiro.dev/oauth/device/authorization",
       "kiro-cli", &[],
       "One click device sign-in (Google/GitHub) via Kiro desktop auth; no client secret. AWS IAM Identity Center variant registers its own public client at sign-in.",
       "https://kiro.dev"),
    op("devin", "Devin / Windsurf", "manual-token",
       "https://windsurf.com/windsurf/signin",
       "https://windsurf.com", "",
       "3GUryQ7ldAeKEuD2obYnppsnmj58eP5u", &[],
       "Opens Windsurf sign-in (public client, show-auth-token page); paste the on-screen auth token here to finish.",
       "https://windsurf.com"),
    op("zed", "Zed", "manual-token",
       "https://zed.dev", "https://zed.dev", "", "", &[],
       "Zed native-app login uses an encrypted local callback (random port, RSA). Paste your Zed access token here, or sign in with the Zed app first.",
       "https://zed.dev"),
    op("workbuddy-ai", "WorkBuddy AI", "manual-token",
       "https://www.codebuddy.ai", "https://www.codebuddy.ai", "", "", &[],
       "Sign in at codebuddy.ai, then paste your WorkBuddy/CodeBuddy token here.",
       "https://www.codebuddy.ai"),
    op("dsh-account", "DeepSeek Harness", "manual-token",
       "https://platform.deepseek.com", "https://platform.deepseek.com", "", "", &[],
       "Sign in to DeepSeek Harness / platform.deepseek.com, then paste your account token here. Inference: api.deepseek.com/anthropic.",
       "https://platform.deepseek.com"),

];

pub fn get_oauth_preset(id: &str) -> Option<&'static OAuthPreset> {
    OAUTH_PRESETS.iter().find(|x| x.id == id)
}

/// One OAuth provider as the gateway sees it: a built-in preset, a user
/// override of a preset, or a purely user-configured provider.
#[derive(Debug, Clone)]
pub struct MergedOAuthProvider {
    pub provider: OAuthProvider,
    pub preset: Option<&'static OAuthPreset>,
    /// True when a user `oauthProviders` entry replaces the preset.
    pub overridden: bool,
}

/// Built-in presets merged with user `oauthProviders`; a user entry with
/// a preset's id wins, user-only entries follow in config order.
pub fn merged_oauth_providers(cfg: &Config) -> Vec<MergedOAuthProvider> {
    let mut out: Vec<MergedOAuthProvider> = Vec::new();
    for preset in OAUTH_PRESETS {
        match cfg.oauth_providers.iter().find(|p| p.id == preset.id) {
            Some(user) => out.push(MergedOAuthProvider {
                provider: user.clone(),
                preset: Some(preset),
                overridden: true,
            }),
            None => out.push(MergedOAuthProvider {
                provider: preset.to_provider(),
                preset: Some(preset),
                overridden: false,
            }),
        }
    }
    for user in &cfg.oauth_providers {
        if get_oauth_preset(&user.id).is_none() {
            out.push(MergedOAuthProvider {
                provider: user.clone(),
                preset: None,
                overridden: false,
            });
        }
    }
    out
}

pub fn find_oauth_provider(cfg: &Config, id: &str) -> Option<MergedOAuthProvider> {
    merged_oauth_providers(cfg).into_iter().find(|m| m.provider.id == id)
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
            assert!(["openai-chat", "responses", "anthropic", "gemini", "freemodels"].contains(&preset.adapter), "{}", preset.id);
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
        let fmodels = get_preset("fmodels").unwrap();
        assert_eq!(fmodels.name, "FreeModels");
        assert_eq!(fmodels.adapter, "freemodels");
        assert_eq!(fmodels.base_url,
                   "https://freemodels-chat.freemodels.workers.dev");
        assert_eq!(fmodels.models, ["gpt-6-astra"]);
        assert_eq!(fmodels.category, "free");
        assert!(!fmodels.requires_api_key);
        let grok = get_preset("grok-web-local").unwrap();
        assert_eq!(grok.base_url, "http://127.0.0.1:8770/v1");
        assert_eq!(grok.models[0], "grok-fast");
        assert!(!grok.requires_api_key);
    }

    #[test]
    fn oauth_presets_are_public_client_only() {
        let mut seen = HashSet::new();
        for preset in OAUTH_PRESETS {
            assert!(seen.insert(preset.id), "duplicate oauth preset {}", preset.id);
            assert!(preset.token_url.starts_with("https://"), "{}", preset.id);
            assert!(!preset.source_url.is_empty(), "{} needs a source", preset.id);
            let provider = preset.to_provider();
            // No secret is ever seeded, in any form.
            assert!(provider.client_secret_env.is_empty(), "{}", preset.id);
            if preset.requires_own_app {
                // Own-app templates ship no client id to impersonate.
                assert!(preset.client_id.is_empty(), "{}", preset.id);
                assert!(!preset.setup_url.is_empty(), "{}", preset.id);
                assert!(!preset.one_click(), "{}", preset.id);
            } else if !matches!(preset.flow,
                "openrouter-pkce" | "cursor-poll" | "command-code" | "orcarouter-pkce" | "manual-token") {
                // One-click presets carry a public client id (OpenRouter
                // genuinely has none).
                assert!(!preset.client_id.is_empty(), "{}", preset.id);
            }
            if preset.flow.contains("device") {
                assert!(preset.device_url.starts_with("https://"), "{}", preset.id);
            }
        }
        // One-click where the flow is public-client (PKCE/device, no
        // secret); own-app where a secret is required or no public
        // client exists. No Google client id/secret is ever seeded.
        for preset in OAUTH_PRESETS {
            assert!(!preset.client_id.contains("apps.googleusercontent.com"),
                    "Google client seeded: {}", preset.id);
        }
        for (id, client) in [
            ("github", "Iv1.b507a08c87ecfe98"),
            ("github-copilot", "Iv1.b507a08c87ecfe98"),
            ("anthropic", "9d1c250a-e61b-44d9-88ed-5944d1962f5e"),
            ("anthropic2", "9d1c250a-e61b-44d9-88ed-5944d1962f5e"),
        ] {
            let preset = get_oauth_preset(id).unwrap();
            assert_eq!(preset.client_id, client, "{id}");
            assert!(preset.one_click() && !preset.requires_own_app, "{id}");
        }
        for id in ["huggingface", "google-gemini", "google-antigravity"] {
            let preset = get_oauth_preset(id).unwrap();
            assert!(preset.requires_own_app && !preset.one_click(), "{id}");
            assert!(preset.client_id.is_empty(), "{id}");
        }
        let ant = get_oauth_preset("anthropic").unwrap();
        assert_eq!(ant.auth_url, "https://claude.ai/oauth/authorize");
        assert_eq!(ant.token_url, "https://api.anthropic.com/v1/oauth/token");
        assert_eq!(ant.scopes, ["org:create_api_key", "user:profile", "user:inference"]);
        assert_eq!(ant.auth_params, [("code", "true")]);
        assert_eq!(get_oauth_preset("anthropic2").unwrap().callback_port, 54545);
        let cop = get_oauth_preset("github-copilot").unwrap();
        assert_eq!(cop.device_url, "https://github.com/login/device/code");
        assert_eq!(cop.scopes, ["read:user"]);
        assert_eq!(get_oauth_preset("chatgpt").unwrap().client_id, "dynamic_agent_client");
        assert!(get_oauth_preset("openrouter").unwrap().client_id.is_empty());
        assert!(get_oauth_preset("qwen-code").unwrap().device_pkce);
        // Every reference OAuth provider is present, browser flows on
        // their own callback ports.
        for id in ["chatgpt","chatgpt-codex","anthropic","anthropic2","google-antigravity",
                   "github-copilot","xai-grok","kimi-code","nous","meta-muse","cursor",
                   "command-code","orcarouter","m365-copilot","kiro","devin","zed",
                   "workbuddy-ai","dsh-account"] {
            assert!(get_oauth_preset(id).is_some(), "missing oauth {id}");
        }
        assert_eq!(get_oauth_preset("chatgpt-codex").unwrap().callback_port, 1455);
        assert_eq!(get_oauth_preset("anthropic").unwrap().callback_port, 54545);
        assert_eq!(get_oauth_preset("google-antigravity").unwrap().callback_port, 51121);
        assert_eq!(get_oauth_preset("command-code").unwrap().callback_port, 5959);
        assert_eq!(get_oauth_preset("orcarouter").unwrap().callback_port, 51733);
        assert_eq!(get_oauth_preset("xai-grok").unwrap().callback_port, 56121);
    }

    #[test]
    fn oauth_presets_merge_with_user_overrides() {
        let mut cfg = Config::default();
        let merged = merged_oauth_providers(&cfg);
        assert_eq!(merged.len(), OAUTH_PRESETS.len());
        assert!(merged.iter().all(|m| m.preset.is_some() && !m.overridden));

        // A user entry with a preset id overrides it in place; a
        // user-only entry is appended.
        cfg.oauth_providers.push(OAuthProvider {
            id: "xai-grok".into(), name: "My xAI".into(),
            token_url: "https://auth.x.ai/oauth2/token".into(),
            device_url: "https://auth.x.ai/oauth2/device/code".into(),
            client_id: "my-own-client".into(), ..Default::default()
        });
        cfg.oauth_providers.push(OAuthProvider {
            id: "custom".into(), name: "Custom".into(),
            auth_url: "https://example.com/authorize".into(),
            token_url: "https://example.com/token".into(),
            client_id: "abc".into(), ..Default::default()
        });
        let merged = merged_oauth_providers(&cfg);
        assert_eq!(merged.len(), OAUTH_PRESETS.len() + 1);
        let xai = merged.iter().find(|m| m.provider.id == "xai-grok").unwrap();
        assert!(xai.overridden && xai.provider.client_id == "my-own-client");
        let custom = merged.last().unwrap();
        assert!(custom.preset.is_none() && custom.provider.id == "custom");
        assert!(find_oauth_provider(&cfg, "chatgpt").is_some());
        assert!(find_oauth_provider(&cfg, "nope").is_none());
    }
}
