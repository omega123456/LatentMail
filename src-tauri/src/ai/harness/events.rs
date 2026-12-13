use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Runtime};

use crate::{
    ai::{
        harness::references::ReferenceEntry,
        provider::ProviderError,
        tools::{CatalogueDetail, ToolOutcomeStatus},
    },
    events::AI_CHAT_EVENT,
    storage::addresses::parse_mailbox,
    sync::to_millis,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventIdentity {
    pub request_id: String,
    pub session_id: String,
    pub account_id: String,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChatErrorKind {
    ProviderUnreachable,
    Authentication,
    RateLimited,
    ProviderError,
    InvalidResponse,
    ToolsUnsupported,
    ContextExceeded,
    ReasoningBudget,
}

impl From<&ProviderError> for ChatErrorKind {
    fn from(error: &ProviderError) -> Self {
        match error {
            ProviderError::Transport => Self::ProviderUnreachable,
            ProviderError::Authentication => Self::Authentication,
            ProviderError::RateLimited => Self::RateLimited,
            ProviderError::Server => Self::ProviderError,
            ProviderError::Response => Self::InvalidResponse,
            ProviderError::ToolsUnsupported => Self::ToolsUnsupported,
            ProviderError::ContextExceeded => Self::ContextExceeded,
            ProviderError::ReasoningBudget => Self::ReasoningBudget,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatError {
    pub kind: ChatErrorKind,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChatOutcome {
    Complete,
    Stopped,
    Failed,
    RoundLimit,
    SearchStalled,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModelPhase {
    Model,
    FinalAnswer,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CompactionScope {
    EarlierQuestions,
    CurrentQuestion,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CompactionMode {
    Summarised,
    Fallback,
    Failed,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatSource {
    pub reference: usize,
    pub sender_name: String,
    pub sender_address: String,
    pub subject: String,
    pub sent_at_millis: i64,
    pub message_id: String,
    pub thread_id: String,
}

impl ChatSource {
    pub fn from_reference(entry: &ReferenceEntry) -> Self {
        let (sender_name, sender_address) = match parse_mailbox(&entry.sender) {
            Some(mailbox) => (mailbox.name.unwrap_or_default(), mailbox.address),
            None => (String::new(), entry.sender.clone()),
        };
        Self {
            reference: entry.reference,
            sender_name: sender_name,
            sender_address: sender_address,
            subject: entry.subject.clone(),
            sent_at_millis: to_millis(entry.sent_at),
            message_id: entry.message_id.clone(),
            thread_id: entry.thread_id.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatEventPayload {
    Started,
    ModelWaiting {
        round: usize,
        phase: ModelPhase,
    },
    ThinkingDelta {
        part_id: String,
        round: usize,
        text: String,
    },
    ThinkingFinished {
        part_id: String,
        round: usize,
        duration_millis: i64,
        returned: bool,
    },
    TextDelta {
        part_id: String,
        round: usize,
        text: String,
    },
    ToolCallStarted {
        call_id: String,
        round: usize,
        calls_in_round: usize,
        tool: String,
        target: Option<String>,
        input: Value,
    },
    ToolCallFinished {
        call_id: String,
        round: usize,
        outcome: ToolOutcomeStatus,
        count: Option<usize>,
        preview: Vec<String>,
        more_count: usize,
        references: Vec<usize>,
        error: Option<String>,
        duration_millis: i64,
        catalogue: Option<CatalogueDetail>,
    },
    CompactionStarted {
        part_id: String,
        scope: CompactionScope,
        round: Option<usize>,
    },
    CompactionFinished {
        part_id: String,
        mode: CompactionMode,
        messages_before: usize,
        messages_after: usize,
        summary: Option<String>,
        folds_earlier_summary: bool,
    },
    ContextUsage {
        input_tokens: usize,
        context_window_tokens: usize,
        estimated: bool,
    },
    Sources {
        sources: Vec<ChatSource>,
    },
    Done {
        outcome: ChatOutcome,
        final_round: usize,
        error: Option<ChatError>,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvent {
    pub request_id: String,
    pub session_id: String,
    pub account_id: String,
    #[serde(flatten)]
    pub payload: ChatEventPayload,
}

impl ChatEvent {
    pub fn new(identity: &EventIdentity, payload: ChatEventPayload) -> Self {
        Self {
            request_id: identity.request_id.clone(),
            session_id: identity.session_id.clone(),
            account_id: identity.account_id.clone(),
            payload: payload,
        }
    }
}

pub struct ChatEventEmitter<R: Runtime> {
    app: AppHandle<R>,
    identity: EventIdentity,
}

impl<R: Runtime> Clone for ChatEventEmitter<R> {
    fn clone(&self) -> Self {
        Self {
            app: self.app.clone(),
            identity: self.identity.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoneEvent {
    pub outcome: ChatOutcome,
    pub final_round: usize,
    pub error_kind: Option<ChatErrorKind>,
}

impl<R: Runtime> ChatEventEmitter<R> {
    pub fn new(app: AppHandle<R>, identity: EventIdentity) -> Self {
        Self {
            app: app,
            identity: identity,
        }
    }

    pub fn emit(&self, payload: ChatEventPayload) {
        let event = ChatEvent::new(&self.identity, payload);
        if let Err(error) = self.app.emit(AI_CHAT_EVENT, event) {
            tracing::warn!(target: "ai", "failed to emit chat event: {error}");
        }
    }

    pub fn emit_done(&self, done: DoneEvent) {
        self.emit(ChatEventPayload::Done {
            outcome: done.outcome,
            final_round: done.final_round,
            error: done.error_kind.map(|kind| ChatError { kind: kind }),
        });
    }
}

pub fn elapsed_millis(started_at: DateTime<Utc>) -> i64 {
    (Utc::now() - started_at).num_milliseconds().max(0)
}
