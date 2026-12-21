//! The OpenAI-compatible chat shapes every provider speaks (Groq, Gemini's OpenAI endpoint, OpenRouter, Workers AI
//! through the worker, NVIDIA, DeepSeek, OpenAI, Anthropic's OpenAI endpoint, llama.cpp's llama-server).

use edots_core::Tier;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    fn new(role: &str, text: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Some(text.into()),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }
    pub fn system(text: impl Into<String>) -> Self {
        Self::new("system", text)
    }
    pub fn user(text: impl Into<String>) -> Self {
        Self::new("user", text)
    }
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new("assistant", text)
    }
    pub fn tool(call_id: &str, text: impl Into<String>) -> Self {
        Self {
            tool_call_id: Some(call_id.into()),
            ..Self::new("tool", text)
        }
    }
    pub fn text(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "function")]
    pub kind: String,
    pub function: FunctionCall,
    /// Provider extras on a call, kept as given: Gemini's thought signature
    /// ({"google": {"thought_signature": ...}}), which it wants back with the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_content: Option<serde_json::Value>,
}

fn function() -> String {
    "function".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    /// JSON text, as the model wrote it.
    #[serde(default)]
    pub arguments: String,
}

/// A tool the model may call: its name, what it does and its JSON schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolSpec {
    pub fn to_openai(&self) -> Value {
        serde_json::json!({"type": "function", "function": {
            "name": self.name, "description": self.description, "parameters": self.parameters}})
    }
}

/// One model call.
#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub tier: Tier,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    /// Ask for a JSON object as the answer.
    pub json: bool,
    /// A provider not to use (the self-check never uses the provider that wrote the answer).
    pub avoid: Option<String>,
    pub max_tokens: u32,
    /// For the call log.
    pub task_id: String,
    pub agent: String,
}

impl ChatRequest {
    pub fn new(tier: Tier, messages: Vec<Message>) -> Self {
        Self {
            tier,
            messages,
            tools: Vec::new(),
            json: false,
            avoid: None,
            max_tokens: 2_000,
            task_id: String::new(),
            agent: String::new(),
        }
    }

    pub fn tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    pub fn json(mut self) -> Self {
        self.json = true;
        self
    }

    pub fn avoid(mut self, provider: Option<String>) -> Self {
        self.avoid = provider;
        self
    }

    pub fn for_task(mut self, task_id: &str, agent: &str) -> Self {
        self.task_id = task_id.into();
        self.agent = agent.into();
        self
    }

    pub fn max_tokens(mut self, n: u32) -> Self {
        self.max_tokens = n;
        self
    }

    /// A rough token count of the request (4 characters a token), to skip a provider whose limit it passes.
    pub fn approx_tokens(&self) -> u64 {
        let chars: usize = self
            .messages
            .iter()
            .map(|m| {
                m.text().len()
                    + m.tool_calls
                        .iter()
                        .map(|c| c.function.arguments.len() + c.function.name.len())
                        .sum::<usize>()
            })
            .sum::<usize>()
            + self
                .tools
                .iter()
                .map(|t| t.parameters.to_string().len() + t.description.len())
                .sum::<usize>();
        (chars / 4) as u64 + u64::from(self.max_tokens)
    }
}

/// The model's answer and who gave it.
#[derive(Clone, Debug)]
pub struct ChatResponse {
    pub message: Message,
    pub provider: String,
    pub model: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
}
