pub mod addresses;
pub mod ai_config;
pub mod embeddings;
pub mod reconcile_staging;
mod repositories;
pub mod retrieval;

pub use ai_config::{
    AccountAiConfig, AccountAiConfigRepository, EmbeddingModelSpec, ThinkingLevel,
    DEFAULT_CONTEXT_WINDOW_TOKENS, HIGH_THINKING_BUDGET_TOKENS, LOW_THINKING_BUDGET_TOKENS,
    MAX_CONTEXT_WINDOW_TOKENS, MAX_THINKING_BUDGET_TOKENS, MEDIUM_THINKING_BUDGET_TOKENS,
    MIN_CONTEXT_WINDOW_TOKENS, MIN_THINKING_BUDGET_TOKENS, XHIGH_THINKING_BUDGET_TOKENS,
};
pub use embeddings::{
    EmbeddingBacklog, EmbeddingCounts, EmbeddingRepository, MessageEmbedding, NearestPassage,
    NearestQuery,
};
pub use reconcile_staging::{StagedIds, StagedLabelIds, StagingCounts};
pub use repositories::{
    truncate_body, Account, AccountMessageOverview, AccountRepository, Attachment,
    AttachmentRepository, AvatarCacheOutcome, AvatarCacheRecord, AvatarCacheRepository,
    ComposeDraftMetadata, ComposeDraftMetadataRepository, ComposeMessageContext, ConversationBody,
    ConversationEntryScope, ConversationMessage, HtmlPresence, InlinePart, InlinePartData, Label,
    LabelColor, LabelKey, LabelMembershipChange, LabelNameCheck, LabelNameError, LabelRepository,
    LabelRowStatements, MembershipStatements, Message, MessageBodyUpdate, MessageKey,
    MessageRepository, MessageSearchPageQuery, MessageSearchRow, MessageSearchSort,
    MutationHistoryUpdate, Operation, OperationRepository, RecipientRoles, RecipientRolesUpdate,
    ReconciliationMessage, ReconciliationStatements, SearchCountQuery, SearchMatchSummary,
    SearchPageQuery, SearchRepository, SettingEntry, SettingRepository, TerminalOutcome, Thread,
    ThreadIdentity, ThreadKey, ThreadListRow, ThreadPageCursor, ThreadPageQuery, ThreadRepository,
    TraversalCursor, TraversalCursorRepository, TraversalKind,
};
pub use retrieval::{
    passage_body, similarity_from_distance, CandidatePassage, CandidateQuery, PassageSource,
    RetrievalFilters, RetrievalRepository, CANDIDATE_BUDGET, SIMILARITY_FLOOR,
};

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use rusqlite::Connection;
use thiserror::Error;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const STATEMENT_CACHE_CAPACITY: usize = 66;
const AUTO_VACUUM_INCREMENTAL: i64 = 2;
const VACUUM_INTERVAL_HOURS: i64 = 6;

pub fn vacuum_interval() -> Duration {
    chrono::Duration::hours(VACUUM_INTERVAL_HOURS)
        .to_std()
        .expect("six hours is a positive duration")
}

fn configure(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
    Ok(())
}

fn register_vec() {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| unsafe {
        let init: unsafe extern "C" fn(
            *mut rusqlite::ffi::sqlite3,
            *mut *mut i8,
            *const rusqlite::ffi::sqlite3_api_routines,
        ) -> i32 = std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ());
        rusqlite::ffi::sqlite3_auto_extension(Some(init));
    });
}

fn configure_database(connection: &Connection) -> rusqlite::Result<()> {
    configure(connection)?;
    connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    connection.pragma_update(None, "journal_mode", "WAL")
}

mod embedded {
    use refinery::embed_migrations;

    embed_migrations!("./migrations");
}

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("migration error: {0}")]
    Migration(#[from] refinery::Error),
    #[error("database task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

#[derive(Clone, Debug)]
pub struct Storage {
    path: Arc<PathBuf>,
}

impl Storage {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        register_vec();
        let storage = Self {
            path: Arc::new(path.as_ref().to_path_buf()),
        };
        let mut connection = Connection::open(storage.path.as_ref())?;
        configure_database(&connection)?;
        embedded::migrations::runner().run(&mut connection)?;
        Ok(storage)
    }

    pub fn in_memory() -> Result<Connection, StorageError> {
        register_vec();
        let mut connection = Connection::open_in_memory()?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
        embedded::migrations::runner().run(&mut connection)?;
        Ok(connection)
    }

    pub fn connection(&self) -> Result<Connection, StorageError> {
        register_vec();
        let connection = Connection::open(self.path.as_ref())?;
        configure(&connection)?;
        Ok(connection)
    }

    pub async fn run<T, F>(&self, task: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, rusqlite::Error> + Send + 'static,
    {
        let path = Arc::clone(&self.path);
        register_vec();
        tokio::task::spawn_blocking(move || {
            let connection = Connection::open(path.as_ref())?;
            configure(&connection)?;
            task(&connection)
        })
        .await?
        .map_err(StorageError::from)
    }

    pub async fn vacuum(&self) -> Result<u64, StorageError> {
        self.run(run_incremental_vacuum).await
    }
}

fn run_incremental_vacuum(connection: &Connection) -> rusqlite::Result<u64> {
    let mode: i64 = connection.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
    if mode != AUTO_VACUUM_INCREMENTAL {
        tracing::warn!(
            target: "storage",
            mode,
            "database is not in incremental auto-vacuum mode, no pages can be reclaimed"
        );
        return Ok(0);
    }
    let reclaimed: u64 = connection.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    let mut statement = connection.prepare("PRAGMA incremental_vacuum(0)")?;
    let mut rows = statement.query([])?;
    while rows.next()?.is_some() {}
    Ok(reclaimed)
}
