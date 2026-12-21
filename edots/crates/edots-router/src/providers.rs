//! The providers the router knows: their OpenAI-compatible address, key variables, free or paid, and the model
//! for each tier (agent.toml [edots.model.models] can fix another one).

use edots_core::Tier;

pub struct ProviderDef {
    pub name: &'static str,
    /// OpenAI-compatible base address ("" = the worker's /api, or LLAMA_SERVER_URL for "local").
    pub base_url: &'static str,
    /// Variables holding its key(s); one variable may hold several keys, comma separated.
    pub key_envs: &'static [&'static str],
    /// Costs nothing per call (free plan, trial or own hardware).
    pub free: bool,
    pub tiny: Option<&'static str>,
    pub fast: Option<&'static str>,
    pub smart: Option<&'static str>,
    pub strong: Option<&'static str>,
    /// Largest request (prompt + answer) in tokens; a bigger one goes to the next provider.
    pub max_request_tokens: u64,
}

impl ProviderDef {
    pub fn model(&self, tier: Tier) -> Option<&'static str> {
        match tier {
            Tier::Tiny => self.tiny.or(self.fast),
            Tier::Fast => self.fast,
            Tier::Smart => self.smart,
            Tier::Strong => self.strong,
        }
    }
}

pub const PROVIDERS: [ProviderDef; 9] = [
    ProviderDef {
        name: "groq",
        base_url: "https://api.groq.com/openai/v1",
        key_envs: &["GROQ_API_KEY"],
        free: true,
        tiny: Some("openai/gpt-oss-20b"),
        fast: Some("openai/gpt-oss-20b"),
        smart: Some("openai/gpt-oss-120b"),
        strong: None,
        // the free plan's 8,000 tokens a minute: one request must stay under it
        max_request_tokens: 7_500,
    },
    ProviderDef {
        name: "google",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        key_envs: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        free: true,
        tiny: Some("gemma-4-26b-a4b-it"),
        fast: Some("gemini-flash-latest"),
        // the Pro models answer 429 at once on a free key (no free quota), so smart uses Flash too
        smart: Some("gemini-flash-latest"),
        strong: None,
        max_request_tokens: 900_000,
    },
    ProviderDef {
        name: "openrouter",
        base_url: "https://openrouter.ai/api/v1",
        key_envs: &["OPENROUTER_API_KEY"],
        free: true,
        // single free models get retired without notice (gpt-oss-20b:free answers 404 since Dec 2026);
        // the free router picks any free model that can do the request
        tiny: Some("openrouter/free"),
        fast: Some("openrouter/free"),
        smart: Some("openrouter/free"),
        strong: None,
        max_request_tokens: 100_000,
    },
    ProviderDef {
        name: "cloudflare",
        base_url: "",
        key_envs: &[],
        free: true,
        tiny: Some("@cf/openai/gpt-oss-20b"),
        fast: Some("@cf/openai/gpt-oss-20b"),
        smart: Some("@cf/openai/gpt-oss-120b"),
        strong: None,
        max_request_tokens: 100_000,
    },
    ProviderDef {
        name: "nvidia",
        base_url: "https://integrate.api.nvidia.com/v1",
        key_envs: &["NVIDIA_API_KEY"],
        free: true,
        // NVIDIA retires free models often (gpt-oss-120b answers 410 since 3 Sep 2026); agent.toml
        // [edots.models] nvidia = { ... } changes these without a new build
        tiny: Some("google/gemma-4-31b-it"),
        fast: Some("nvidia/nemotron-3.5-super-vl-120b-a12b"),
        smart: Some("nvidia/nemotron-3.5-super-vl-120b-a12b"),
        strong: None,
        max_request_tokens: 100_000,
    },
    ProviderDef {
        name: "deepseek",
        base_url: "https://api.deepseek.com/v1",
        key_envs: &["DEEPSEEK_API_KEY"],
        free: false,
        tiny: None,
        fast: Some("deepseek-chat"),
        smart: Some("deepseek-chat"),
        strong: Some("deepseek-reasoner"),
        max_request_tokens: 100_000,
    },
    ProviderDef {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        key_envs: &["OPENAI_API_KEY"],
        free: false,
        tiny: None,
        fast: Some("gpt-5-mini"),
        smart: Some("gpt-5"),
        strong: Some("gpt-5"),
        max_request_tokens: 300_000,
    },
    ProviderDef {
        name: "anthropic",
        base_url: "https://api.anthropic.com/v1",
        key_envs: &["ANTHROPIC_API_KEY"],
        free: false,
        tiny: None,
        fast: Some("claude-haiku-5-5"),
        smart: Some("claude-sonnet-5-5"),
        strong: Some("claude-opus-5-5"),
        max_request_tokens: 180_000,
    },
    ProviderDef {
        name: "local",
        base_url: "",
        key_envs: &["LLAMA_API_KEY"],
        free: true,
        // llama-server serves the one GGUF it loaded, whatever the name
        tiny: Some("gemma"),
        fast: Some("gemma"),
        smart: None,
        strong: None,
        max_request_tokens: 8_000,
    },
];

pub fn provider(name: &str) -> Option<&'static ProviderDef> {
    PROVIDERS.iter().find(|p| p.name == name)
}
