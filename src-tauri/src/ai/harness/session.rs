use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};

use chrono::Utc;
use tokio::sync::Notify;

use crate::ai::harness::{
    references::ReferenceStore,
    transcript::{PinnedCatalogue, Transcript},
};

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct SessionBeginRequest<'a> {
    pub account_id: &'a str,
    pub session_id: &'a str,
    pub question: &'a str,
    pub open_thread_id: Option<&'a str>,
}

#[derive(Clone, Default)]
pub struct ConversationState {
    pub transcript: Transcript,
    pub references: ReferenceStore,
    pub pinned_catalogue: Option<PinnedCatalogue>,
    pub summary: Option<String>,
    pub system_prompt: Option<String>,
}

pub struct ConversationCommit {
    pub request_id: String,
    pub transcript: Transcript,
    pub pinned_catalogue: Option<PinnedCatalogue>,
    pub summary: Option<String>,
    pub system_prompt: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub account_id: String,
    pub has_active: bool,
    pub transcript: Transcript,
    pub pinned_catalogue: Option<PinnedCatalogue>,
    pub summary: Option<String>,
    pub system_prompt: Option<String>,
    pub reference_count: usize,
}

pub struct SessionRun {
    pub request_id: String,
    pub session_id: String,
    pub account_id: String,
    pub question: String,
    pub open_thread_id: Option<String>,
    pub cancel: Arc<AtomicBool>,
    pub cancel_notify: Arc<Notify>,
    pub conversation: ConversationState,
}

struct ActiveRequest {
    request_id: String,
    cancel: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
}

impl ActiveRequest {
    fn signal_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel_notify.notify_waiters();
    }
}

#[derive(Default)]
struct SessionState {
    active: Option<ActiveRequest>,
    latest_request_id: Option<String>,
    session_id: String,
    account_id: String,
    conversation: ConversationState,
}

impl SessionState {
    fn belongs_to(&self, session_id: &str, account_id: &str) -> bool {
        self.session_id == session_id && self.account_id == account_id
    }

    fn is_latest_request(&self, request_id: &str) -> bool {
        self.latest_request_id.as_deref() == Some(request_id)
    }

    fn start_conversation(&mut self, session_id: &str, account_id: &str) {
        *self = SessionState {
            session_id: session_id.to_owned(),
            account_id: account_id.to_owned(),
            ..SessionState::default()
        };
    }
}

#[derive(Clone, Default)]
pub struct SessionRegistry {
    state: Arc<Mutex<SessionState>>,
}

impl SessionRegistry {
    pub fn begin(&self, request: SessionBeginRequest<'_>) -> Result<SessionRun, String> {
        let mut state = self.lock()?;
        if state.active.is_some() {
            return Err("A question is already being answered".to_owned());
        }
        if !state.belongs_to(request.session_id, request.account_id) {
            state.start_conversation(request.session_id, request.account_id);
        }
        let request_id = next_request_id();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_notify = Arc::new(Notify::new());
        state.active = Some(ActiveRequest {
            request_id: request_id.clone(),
            cancel: Arc::clone(&cancel),
            cancel_notify: Arc::clone(&cancel_notify),
        });
        state.latest_request_id = Some(request_id.clone());
        let conversation = state.conversation.clone();
        Ok(SessionRun {
            request_id: request_id,
            session_id: request.session_id.to_owned(),
            account_id: request.account_id.to_owned(),
            question: request.question.to_owned(),
            open_thread_id: request.open_thread_id.map(str::to_owned),
            cancel: cancel,
            cancel_notify: cancel_notify,
            conversation: conversation,
        })
    }

    pub fn commit_conversation(&self, commit: ConversationCommit) -> Result<bool, String> {
        let mut state = self.lock()?;
        if !state.is_latest_request(&commit.request_id) {
            return Ok(false);
        }
        state.conversation.transcript = commit.transcript;
        state.conversation.pinned_catalogue = commit.pinned_catalogue;
        state.conversation.summary = commit.summary;
        state.conversation.system_prompt = Some(commit.system_prompt);
        Ok(true)
    }

    pub fn cancel(&self, request_id: &str) -> Result<bool, String> {
        let mut state = self.lock()?;
        let matched = state
            .active
            .as_ref()
            .is_some_and(|active| active.request_id == request_id);
        if !matched {
            return Ok(false);
        }
        if let Some(active) = state.active.take() {
            active.signal_cancel();
        }
        Ok(true)
    }

    pub fn retire(&self, request_id: &str) -> Result<bool, String> {
        let mut state = self.lock()?;
        let matched = state
            .active
            .as_ref()
            .is_some_and(|active| active.request_id == request_id);
        if matched {
            state.active = None;
        }
        Ok(matched)
    }

    pub fn clear_account(&self, account_id: &str) -> Result<(), String> {
        let mut state = self.lock()?;
        if state.account_id != account_id {
            return Ok(());
        }
        if let Some(active) = state.active.take() {
            active.signal_cancel();
        }
        *state = SessionState::default();
        Ok(())
    }

    pub fn snapshot(&self) -> Result<SessionSnapshot, String> {
        let state = self.lock()?;
        let reference_count = state.conversation.references.len()?;
        Ok(SessionSnapshot {
            session_id: state.session_id.clone(),
            account_id: state.account_id.clone(),
            has_active: state.active.is_some(),
            transcript: state.conversation.transcript.clone(),
            pinned_catalogue: state.conversation.pinned_catalogue.clone(),
            summary: state.conversation.summary.clone(),
            system_prompt: state.conversation.system_prompt.clone(),
            reference_count: reference_count,
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, SessionState>, String> {
        self.state
            .lock()
            .map_err(|_| "AI session registry lock poisoned".to_owned())
    }
}

pub async fn wait_for_cancel(cancel: &AtomicBool, notify: &Notify) {
    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cancel.load(Ordering::SeqCst) {
        return;
    }
    notified.await;
}

fn next_request_id() -> String {
    format!(
        "chat-{}-{}",
        Utc::now().timestamp_millis(),
        REQUEST_COUNTER.fetch_add(1, Ordering::SeqCst)
    )
}
