pub mod reasoning;
pub mod stream;
pub mod tool_call_text;
mod transport;

pub use reasoning::{reasoning_off_fields, strip_think_blocks, SplitDelta, ThinkFilter};
pub use stream::{RoundDelta, RoundOutput, RoundRequest, ThinkingMode, ToolCall, ToolDefinition};
pub use tool_call_text::ToolCallTextFilter;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use async_openai::{config::OpenAIConfig, error::OpenAIError, Client};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use thiserror::Error;
use url::Url;

use self::{reasoning::LAST_REASONING_TIER, transport::StatusPreservingTransport};

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ProviderError {
    #[error("Could not connect to provider")]
    Transport,
    #[error("Provider rate limited the request")]
    RateLimited,
    #[error("Provider returned a server error")]
    Server,
    #[error("Provider rejected authentication")]
    Authentication,
    #[error("Provider returned an invalid response")]
    Response,
    #[error("The model reached its token limit while reasoning and returned no answer")]
    ReasoningBudget,
    #[error("This model does not support tool calling")]
    ToolsUnsupported,
    #[error("The conversation exceeded the model's context window")]
    ContextExceeded,
}

impl ProviderError {
    pub fn transient(&self) -> bool {
        matches!(self, Self::Transport | Self::RateLimited | Self::Server)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModel {
    pub id: String,
    pub owned_by: Option<String>,
}

pub const TEMPERATURE: f64 = 0.0;
pub const SEED: i64 = 20_260_827;
pub const MAX_TOKENS: i64 = 16_384;
pub(super) const LENGTH_FINISH_REASON: &str = "length";

#[derive(Clone)]
pub struct Provider {
    pub(super) client: Client<OpenAIConfig>,
    reasoning_tier: Arc<AtomicUsize>,
}

pub struct ChatCompletionRequest<'a> {
    pub model: &'a str,
    pub messages: Value,
    pub response_format: Option<Value>,
    pub max_tokens: Option<i64>,
}

pub(super) struct SendRequest<'a> {
    pub(super) model: &'a str,
    pub(super) messages: &'a Value,
    pub(super) stream: bool,
    pub(super) max_tokens: i64,
    pub(super) response_format: Option<Value>,
    pub(super) tools: Option<Value>,
    pub(super) thinking: ThinkingMode,
}

impl Provider {
    pub fn new(base_url: &str, api_key: Option<String>) -> Result<Self, String> {
        let root = api_root(base_url)?;
        let authorized = api_key.as_deref().is_some_and(|key| !key.is_empty());
        let config = OpenAIConfig::new()
            .with_api_base(root.as_str().trim_end_matches('/'))
            .with_api_key(api_key.unwrap_or_default());
        let http = crate::http_client();
        Ok(Self {
            client: Client::build(http.clone(), config).with_http_service(
                StatusPreservingTransport {
                    client: http,
                    authorized: authorized,
                },
            ),
            reasoning_tier: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub async fn models(&self) -> Result<Vec<ProviderModel>, ProviderError> {
        let response: ModelsResponse = self
            .client
            .models()
            .list_byot()
            .await
            .map_err(|error| provider_error(error, false))?;
        Ok(response
            .data
            .into_iter()
            .map(|model| ProviderModel {
                id: model.id,
                owned_by: model.owned_by,
            })
            .collect())
    }

    pub async fn embed(
        &self,
        model: &str,
        input: Vec<String>,
    ) -> Result<Vec<Vec<f32>>, ProviderError> {
        let response: EmbeddingsResponse = self
            .client
            .embeddings()
            .create_byot(json!({"model": model, "input": input}))
            .await
            .map_err(|error| provider_error(error, false))?;
        Ok(response
            .data
            .into_iter()
            .map(|item| item.embedding)
            .collect())
    }

    pub async fn chat_completion(
        &self,
        request: ChatCompletionRequest<'_>,
    ) -> Result<String, ProviderError> {
        let response: ChatResponse = self
            .send(
                SendRequest {
                    model: request.model,
                    messages: &request.messages,
                    stream: false,
                    max_tokens: request.max_tokens.unwrap_or(MAX_TOKENS),
                    response_format: request.response_format,
                    tools: None,
                    thinking: ThinkingMode::Off,
                },
                |body| async move { self.client.chat().create_byot(body).await },
            )
            .await?;
        let choice = response.choices.into_iter().next();
        let reasoned = choice.as_ref().is_some_and(ChatChoice::reasoned);
        let truncated = choice.as_ref().is_some_and(ChatChoice::truncated);
        choice
            .and_then(|choice| choice.message.and_then(|message| message.content))
            .map(|content| strip_think_blocks(&content))
            .filter(|content| !content.is_empty())
            .ok_or_else(|| empty_answer(reasoned, truncated))
    }

    pub async fn stream_round(
        &self,
        request: RoundRequest<'_>,
        on_delta: &mut (dyn FnMut(RoundDelta<'_>) + Send),
    ) -> Result<RoundOutput, ProviderError> {
        stream::run_round(self, request, on_delta).await
    }

    pub(super) async fn send<Output, Call, Fut>(
        &self,
        request: SendRequest<'_>,
        call: Call,
    ) -> Result<Output, ProviderError>
    where
        Call: Fn(Value) -> Fut,
        Fut: std::future::Future<Output = Result<Output, OpenAIError>>,
    {
        let sent_tools = request.tools.is_some();
        if request.thinking == ThinkingMode::On {
            return call(chat_body(&request, None))
                .await
                .map_err(|error| provider_error(error, sent_tools));
        }
        let mut tier = self.reasoning_tier.load(Ordering::SeqCst);
        let mut attempt = call(chat_body(&request, Some(tier))).await;
        while should_step_down(&attempt, tier) {
            self.reasoning_tier.store(tier + 1, Ordering::SeqCst);
            tier = self.reasoning_tier.load(Ordering::SeqCst);
            attempt = call(chat_body(&request, Some(tier))).await;
        }
        attempt.map_err(|error| provider_error(error, sent_tools))
    }
}

fn should_step_down<Output>(attempt: &Result<Output, OpenAIError>, tier: usize) -> bool {
    let Err(error) = attempt else {
        return false;
    };
    if !is_bad_request(error) || is_context_exceeded_400(error) {
        return false;
    }
    tier < LAST_REASONING_TIER
}

fn chat_body(request: &SendRequest<'_>, reasoning_tier: Option<usize>) -> Value {
    let mut body = Map::new();
    body.insert("model".to_owned(), Value::String(request.model.to_owned()));
    body.insert("messages".to_owned(), request.messages.clone());
    body.insert("stream".to_owned(), Value::Bool(request.stream));
    body.insert("temperature".to_owned(), json!(TEMPERATURE));
    body.insert("seed".to_owned(), json!(SEED));
    body.insert("max_tokens".to_owned(), json!(request.max_tokens));
    if let Some(format) = request.response_format.clone() {
        body.insert("response_format".to_owned(), format);
    }
    if let Some(tools) = request.tools.clone() {
        body.insert("tools".to_owned(), tools);
    }
    if let Some(tier) = reasoning_tier {
        body.extend(reasoning_off_fields(tier));
    }
    Value::Object(body)
}

const CONTEXT_EXCEEDED_MARKERS: [&str; 7] = [
    "context length",
    "context_length_exceeded",
    "maximum context",
    "context window",
    "n_ctx",
    "too many tokens",
    "exceeds the context",
];

const TOOLS_UNSUPPORTED_MARKERS: [&str; 3] = ["tool", "function call", "function_call"];

fn is_bad_request(error: &OpenAIError) -> bool {
    matches!(error, OpenAIError::ApiError(response) if response.status_code.as_u16() == 400)
}

fn is_context_exceeded_400(error: &OpenAIError) -> bool {
    let OpenAIError::ApiError(response) = error else {
        return false;
    };
    if response.status_code.as_u16() != 400 {
        return false;
    }
    let lowered = response.api_error.message.to_ascii_lowercase();
    CONTEXT_EXCEEDED_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

fn classify_400(body: &str, sent_tools: bool) -> ProviderError {
    let lowered = body.to_ascii_lowercase();
    if CONTEXT_EXCEEDED_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
    {
        return ProviderError::ContextExceeded;
    }
    if sent_tools
        && TOOLS_UNSUPPORTED_MARKERS
            .iter()
            .any(|marker| lowered.contains(marker))
    {
        return ProviderError::ToolsUnsupported;
    }
    ProviderError::Response
}

pub fn api_root(input: &str) -> Result<Url, String> {
    let mut url = Url::parse(input).map_err(|_| "API root must be an absolute URL".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("API root must use HTTP or HTTPS".to_owned());
    }
    let has_credentials = !url.username().is_empty() || url.password().is_some();
    if has_credentials {
        return Err("API root must not contain credentials".to_owned());
    }
    let has_query_or_fragment = url.query().is_some() || url.fragment().is_some();
    if has_query_or_fragment {
        return Err("API root must not contain a query or fragment".to_owned());
    }
    if url.host_str().is_none() {
        return Err("API root must include a host".to_owned());
    }
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    Ok(url)
}

const STATUS_ERROR_RULES: &[(u16, u16, ProviderError)] = &[
    (401, 401, ProviderError::Authentication),
    (403, 403, ProviderError::Authentication),
    (429, 429, ProviderError::RateLimited),
    (500, 599, ProviderError::Server),
];

fn api_status_error(status: u16) -> ProviderError {
    STATUS_ERROR_RULES
        .iter()
        .find(|(min_code, max_code, _)| (*min_code..=*max_code).contains(&status))
        .map_or(ProviderError::Response, |(_, _, error)| error.clone())
}

pub(super) fn provider_error(error: OpenAIError, sent_tools: bool) -> ProviderError {
    match error {
        OpenAIError::ApiError(response) if response.status_code.as_u16() == 400 => {
            classify_400(&response.api_error.message, sent_tools)
        }
        OpenAIError::ApiError(response) => api_status_error(response.status_code.as_u16()),
        OpenAIError::Reqwest(_) | OpenAIError::StreamError(_) => ProviderError::Transport,
        _ => ProviderError::Response,
    }
}

pub(super) fn empty_answer(reasoned: bool, truncated: bool) -> ProviderError {
    tracing::debug!(target: "ai", "chat produced no answer (reasoned={reasoned}, truncated={truncated})");
    if reasoned && truncated {
        return ProviderError::ReasoningBudget;
    }
    ProviderError::Response
}

#[derive(Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelResponse>,
}

#[derive(Deserialize)]
struct ModelResponse {
    id: String,
    #[serde(default)]
    owned_by: Option<String>,
}

#[derive(Deserialize)]
struct EmbeddingsResponse {
    #[serde(default)]
    data: Vec<EmbeddingResponse>,
}

#[derive(Deserialize)]
struct EmbeddingResponse {
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatMessage>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
}

impl ChatMessage {
    fn reasoned(&self) -> bool {
        [self.reasoning.as_deref(), self.reasoning_content.as_deref()]
            .into_iter()
            .flatten()
            .any(|text| !text.is_empty())
    }
}

impl ChatChoice {
    fn reasoned(&self) -> bool {
        self.message.as_ref().is_some_and(ChatMessage::reasoned)
    }

    fn truncated(&self) -> bool {
        self.finish_reason.as_deref() == Some(LENGTH_FINISH_REASON)
    }
}
