pub use crate::provider_content::ProviderContent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Api {
    OpenaiCompletions,
    OpenaiResponses,
    AnthropicMessages,
    GoogleGenerativeAi,
    GoogleVertex,
    OpenaiCodexResponses,
    AzureOpenaiResponses,
    BedrockConverseStream,
    MistralConversations,
    OllamaChat,
    OpenrouterImages,
}

impl Api {
    pub fn as_str(self) -> &'static str {
        match self {
            Api::OpenaiCompletions => "openai-completions",
            Api::OpenaiResponses => "openai-responses",
            Api::AnthropicMessages => "anthropic-messages",
            Api::GoogleGenerativeAi => "google-generative-ai",
            Api::GoogleVertex => "google-vertex",
            Api::OpenaiCodexResponses => "openai-codex-responses",
            Api::AzureOpenaiResponses => "azure-openai-responses",
            Api::BedrockConverseStream => "bedrock-converse-stream",
            Api::MistralConversations => "mistral-conversations",
            Api::OllamaChat => "ollama-chat",
            Api::OpenrouterImages => "openrouter-images",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChatMsg {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}
#[derive(Clone,Debug)]
pub struct InputToolCall {pub id:crate::InputText,pub name:crate::InputText,pub arguments:crate::InputText}
impl From<ToolCall> for InputToolCall {fn from(call:ToolCall)->Self {Self {id:call.id.into(),name:call.name.into(),arguments:call.arguments.into()}}}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageBlock {
    pub data: crate::InputText,
    pub mime_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputContentBlock {
    Text(crate::InputText),
    Image(ImageBlock),
}

#[derive(Clone, Debug)]
pub struct LlmMsg {
    pub provider_content: Option<std::sync::Arc<ProviderContent>>,
    pub role: String,
    pub text: crate::InputText,
    pub thinking: crate::InputText,
    pub tool_call_id: Option<String>,
    pub tool_calls: Vec<InputToolCall>,
    pub images: Vec<ImageBlock>,
    pub ordered_content: Option<Vec<InputContentBlock>>,
    pub tool_result_is_error: bool,
}

impl LlmMsg {
    pub fn input_content_blocks(&self) -> Vec<InputContentBlock> {
        if let Some(blocks) = &self.ordered_content {
            return blocks.clone();
        }
        let text_slots = if self.text.is_empty() { 0 } else { 1 };
        let mut blocks = Vec::with_capacity(self.images.len() + text_slots);
        if !self.text.is_empty() {
            blocks.push(InputContentBlock::Text(self.text.clone()));
        }
        blocks.extend(self.images.iter().cloned().map(InputContentBlock::Image));
        blocks
    }
}

#[derive(Clone, Debug, Default)]
pub struct AssistantTurn {
    pub cache_routing: Option<serde_json::Value>,
    pub provider_content: Option<std::sync::Arc<ProviderContent>>,
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub thinking: String,
    pub stop_reason: String,
    pub usage: Option<crate::usage::Usage>,
    pub response_id: Option<String>,
    pub response_model: Option<String>,
    pub service_tier: Option<String>,
    pub raw_stop_reason: Option<String>,
    pub provider_usage: Option<serde_json::Value>,
}

impl AssistantTurn {
    pub fn from_text(text: String) -> Self {
        Self {
            text,
            stop_reason: "stop".into(),
            ..Self::default()
        }
    }
}

pub(crate) fn observed_service_tier(value:Option<&serde_json::Value>)->Result<Option<String>,crate::Error> {
    match value {
        None|Some(serde_json::Value::Null)=>Ok(None),
        Some(serde_json::Value::String(tier)) if !tier.is_empty()&&tier.len()<=64
            &&tier.trim()==tier&&!tier.chars().any(char::is_control)=>Ok(Some(tier.clone())),
        _=>Err(crate::Error::Model("invalid response service tier".into())),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderOrigin {
    pub provider: String,
    pub model: String,
    pub api: Api,
}

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub system_prompt: Option<String>,
    pub messages: Vec<ChatMsg>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Start,
    TextDelta(String),
    ThinkingDelta(String),
    ToolcallStart {
        id: String,
        name: String,
    },
    ToolcallDelta {
        id: String,
        delta: String,
    },
    Done {
        reason: String,
        text: String,
        thinking: String,
        usage: Option<crate::usage::Usage>,
    },
    Error(String),
}
