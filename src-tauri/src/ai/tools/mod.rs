pub mod current_context;
pub mod current_view;
pub mod list_labels;
pub mod list_tools;
pub mod lookup_contacts;
pub mod mailbox_overview;
pub mod read_attachment;
pub mod read_message;
pub mod read_thread;
pub mod rendering;
pub mod search_messages;
pub mod semantic_search;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Display,
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
    pin::Pin,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use futures_util::FutureExt;
use schemars::{generate::SchemaSettings, JsonSchema};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Runtime};

use crate::{
    ai::{
        harness::references::{AssignedReference, ReferenceStore},
        index,
        provider::ToolDefinition,
        AiService, IndexState,
    },
    storage::{AccountAiConfigRepository, Storage},
};

pub const LIST_TOOLS_NAME: &str = "list_tools";
pub const SEMANTIC_SEARCH_NAME: &str = "semantic_search";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalInput {
    pub json: Value,
    pub key: String,
}

impl CanonicalInput {
    pub fn from_serializable<Args: Serialize>(value: &Args) -> Result<Self, String> {
        let json = serde_json::to_value(value).map_err(|error| {
            ToolFailure::internal(ARGUMENTS_PREPARATION_FAILURE_MESSAGE, error).into_public_message()
        })?;
        Ok(Self::from_value(json))
    }

    pub fn from_value(value: Value) -> Self {
        let canonical = canonicalize_value(value);
        let key = serde_json::to_string(&canonical).unwrap_or_else(|_| "{}".to_owned());
        Self {
            json: canonical,
            key: key,
        }
    }
}

fn canonicalize_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map
                .into_iter()
                .map(|(entry_key, entry_val)| (entry_key, canonicalize_value(entry_val)))
                .collect();
            let mut normalized = Map::new();
            for (entry_key, entry_val) in sorted {
                normalized.insert(entry_key, entry_val);
            }
            Value::Object(normalized)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonicalize_value).collect()),
        scalar => scalar,
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolOutcomeStatus {
    Done,
    Failed,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogueDetail {
    pub tool_names: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub first_run: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayedReferences {
    pub newly_assigned: Vec<usize>,
    pub shown: Vec<usize>,
}

impl DisplayedReferences {
    pub fn existing(reference: usize) -> Self {
        Self {
            newly_assigned: Vec::new(),
            shown: vec![reference],
        }
    }

    pub fn record(&mut self, assigned: AssignedReference) {
        if assigned.newly_assigned {
            self.newly_assigned.push(assigned.reference);
        }
        if !self.shown.contains(&assigned.reference) {
            self.shown.push(assigned.reference);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolDisplay {
    pub target: Option<String>,
    pub count: Option<usize>,
    pub preview: Vec<String>,
    pub more_count: usize,
    pub references: DisplayedReferences,
    pub error: Option<String>,
    pub catalogue: Option<CatalogueDetail>,
}

pub const STORAGE_FAILURE_MESSAGE: &str = "Could not read the local mailbox. Try again.";
pub const REFERENCE_TABLE_FAILURE_MESSAGE: &str =
    "Could not read this conversation's email references. Try again.";
pub const BODY_DOWNLOAD_FAILURE_MESSAGE: &str = "Could not download email body. Try again later.";
pub const ATTACHMENT_DOWNLOAD_FAILURE_MESSAGE: &str =
    "Could not download the attachment. Try again later.";
pub const ARGUMENTS_PREPARATION_FAILURE_MESSAGE: &str =
    "Could not prepare these tool arguments. Try the call again.";
pub const EMBEDDING_FAILURE_MESSAGE: &str =
    "Meaning-based search is unavailable right now. Use search_messages instead.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InternalFailure {
    public_message: String,
    diagnostic: String,
}

impl InternalFailure {
    fn into_logged_public_message(self) -> String {
        tracing::warn!(
            target: "ai",
            "tool failure reported as \"{}\": {}",
            self.public_message,
            self.diagnostic
        );
        self.public_message
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolFailure {
    Public(String),
    Internal(InternalFailure),
}

impl ToolFailure {
    pub fn public(message: impl Into<String>) -> Self {
        Self::Public(message.into())
    }

    pub fn internal(public_message: impl Into<String>, diagnostic: impl Display) -> Self {
        Self::Internal(InternalFailure {
            public_message: public_message.into(),
            diagnostic: diagnostic.to_string(),
        })
    }

    pub fn storage(diagnostic: impl Display) -> Self {
        Self::internal(STORAGE_FAILURE_MESSAGE, diagnostic)
    }

    pub fn reference_table(diagnostic: impl Display) -> Self {
        Self::internal(REFERENCE_TABLE_FAILURE_MESSAGE, diagnostic)
    }

    pub fn into_public_message(self) -> String {
        match self {
            Self::Public(message) => message,
            Self::Internal(failure) => failure.into_logged_public_message(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOutcome {
    pub status: ToolOutcomeStatus,
    pub content: String,
    pub display: ToolDisplay,
}

impl ToolOutcome {
    pub fn done(content: String, display: ToolDisplay) -> Self {
        Self {
            status: ToolOutcomeStatus::Done,
            content: content,
            display: display,
        }
    }

    pub fn failed(failure: ToolFailure, target: Option<String>) -> Self {
        let message = failure.into_public_message();
        Self {
            status: ToolOutcomeStatus::Failed,
            content: message.clone(),
            display: ToolDisplay {
                target: target,
                count: None,
                preview: Vec::new(),
                more_count: 0,
                references: DisplayedReferences::default(),
                error: Some(message),
                catalogue: None,
            },
        }
    }

    pub fn with_capped_content(mut self, max_chars: usize) -> Self {
        self.content = truncate_chars(&self.content, max_chars);
        self
    }
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    let Some((boundary, _)) = text.char_indices().nth(max_chars) else {
        return text.to_owned();
    };
    text[..boundary].to_owned()
}

pub struct ToolContext<R: Runtime> {
    pub app: AppHandle<R>,
    pub storage: Storage,
    pub service: AiService,
    pub account_id: String,
    pub account_email: String,
    pub open_thread_id: Option<String>,
    pub references: ReferenceStore,
    pub result_char_cap: usize,
    pub pdf_timeout: Duration,
    pub semantic_available: bool,
    pub available_tools: Vec<String>,
    pub cancel: Arc<AtomicBool>,
}

impl<R: Runtime> Clone for ToolContext<R> {
    fn clone(&self) -> Self {
        Self {
            app: self.app.clone(),
            storage: self.storage.clone(),
            service: self.service.clone(),
            account_id: self.account_id.clone(),
            account_email: self.account_email.clone(),
            open_thread_id: self.open_thread_id.clone(),
            references: self.references.clone(),
            result_char_cap: self.result_char_cap,
            pdf_timeout: self.pdf_timeout,
            semantic_available: self.semantic_available,
            available_tools: self.available_tools.clone(),
            cancel: Arc::clone(&self.cancel),
        }
    }
}

pub type ToolFuture<'a> = Pin<Box<dyn Future<Output = ToolOutcome> + Send + 'a>>;

pub trait Tool<R: Runtime>: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn parameters_schema(&self) -> Value;
    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String>;
    fn display_target(&self, input: &CanonicalInput, context: &ToolContext<R>) -> Option<String>;
    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a>;

    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name().to_owned(),
            description: self.description().to_owned(),
            parameters: self.parameters_schema(),
        }
    }
}

pub fn tool_schema<Args: JsonSchema>() -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.meta_schema = None;
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<Args>();
    let mut value = schema.to_value();
    clean_schema(&mut value, true);
    ensure_object_properties(&mut value);
    value
}

fn clean_schema(value: &mut Value, is_root: bool) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    object.remove("$schema");
    object.remove("$defs");
    object.remove("definitions");
    if is_root {
        object.remove("title");
    }
    for child in object.values_mut() {
        clean_schema(child, false);
    }
}

fn ensure_object_properties(value: &mut Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if object.get("type").and_then(Value::as_str) == Some("object") && !object.contains_key("properties")
    {
        object.insert("properties".to_owned(), Value::Object(Map::new()));
    }
}

pub fn invalid_arguments_error(tool_name: &str, problem: &str, example: &str) -> String {
    format!("Invalid arguments for {tool_name}: {problem}. Example: {example}")
}

pub fn unparseable_arguments_error(tool_name: &str, problem: &str, example: &str) -> ToolOutcome {
    ToolOutcome::failed(
        ToolFailure::public(invalid_arguments_error(tool_name, problem, example)),
        None,
    )
}

pub fn decode_canonical_input<Args: DeserializeOwned>(
    tool_name: &str,
    input: &CanonicalInput,
    example: &str,
) -> Result<Args, ToolFailure> {
    serde_json::from_value(input.json.clone()).map_err(|error| {
        ToolFailure::public(invalid_arguments_error(tool_name, &error.to_string(), example))
    })
}

pub fn unknown_tool_error(tool_name: &str, available: &[String]) -> ToolOutcome {
    let list = available.join(", ");
    ToolOutcome::failed(
        ToolFailure::public(format!(
            "Unknown tool \"{tool_name}\". Available tools: {list}. Use one of the listed tool names."
        )),
        None,
    )
}

pub fn parse_json_args<Args: DeserializeOwned>(
    tool_name: &str,
    raw_arguments: &str,
    example: &str,
) -> Result<Args, String> {
    let trimmed = raw_arguments.trim();
    let payload = match trimmed.is_empty() {
        true => "{}",
        false => trimmed,
    };
    serde_json::from_str::<Args>(payload)
        .map_err(|error| invalid_arguments_error(tool_name, &error.to_string(), example))
}

pub fn parse_safely<R: Runtime>(
    tool: &dyn Tool<R>,
    raw_arguments: &str,
) -> Result<CanonicalInput, String> {
    let tool_name = tool.name();
    match catch_unwind(AssertUnwindSafe(|| tool.parse(raw_arguments))) {
        Ok(result) => result,
        Err(_) => Err(ToolFailure::internal(
            format!("Tool {tool_name} failed while parsing arguments"),
            "panic while parsing arguments",
        )
        .into_public_message()),
    }
}

pub fn display_target_safely<R: Runtime>(
    tool: &dyn Tool<R>,
    input: &CanonicalInput,
    context: &ToolContext<R>,
) -> Option<String> {
    catch_unwind(AssertUnwindSafe(|| tool.display_target(input, context)))
        .ok()
        .flatten()
}

pub async fn execute_safely<R: Runtime + 'static>(
    tool: Arc<dyn Tool<R>>,
    context: ToolContext<R>,
    input: CanonicalInput,
) -> ToolOutcome {
    let tool_name = tool.name();
    let target = display_target_safely(tool.as_ref(), &input, &context);
    let char_cap = context.result_char_cap;
    let execution = AssertUnwindSafe(async { tool.execute(&context, &input).await });
    match execution.catch_unwind().await {
        Ok(outcome) => outcome.with_capped_content(char_cap),
        Err(_) => ToolOutcome::failed(
            ToolFailure::internal(
                format!("Tool {tool_name} failed unexpectedly"),
                "panic during execution",
            ),
            target,
        ),
    }
}

pub struct ToolRegistry<R: Runtime> {
    tools: BTreeMap<&'static str, Arc<dyn Tool<R>>>,
}

impl<R: Runtime> Clone for ToolRegistry<R> {
    fn clone(&self) -> Self {
        Self {
            tools: self.tools.clone(),
        }
    }
}

impl<R: Runtime> Default for ToolRegistry<R> {
    fn default() -> Self {
        Self::default_registry()
    }
}

impl<R: Runtime> ToolRegistry<R> {
    pub fn empty() -> Self {
        Self {
            tools: BTreeMap::new(),
        }
    }

    pub fn default_registry() -> Self {
        let mut registry = Self::empty();
        registry.register(Arc::new(list_tools::ListToolsTool));
        registry.register(Arc::new(current_context::CurrentContextTool));
        registry.register(Arc::new(current_view::CurrentViewTool));
        registry.register(Arc::new(mailbox_overview::MailboxOverviewTool));
        registry.register(Arc::new(list_labels::ListLabelsTool));
        registry.register(Arc::new(lookup_contacts::LookupContactsTool));
        registry.register(Arc::new(search_messages::SearchMessagesTool));
        registry.register(Arc::new(semantic_search::SemanticSearchTool));
        registry.register(Arc::new(read_message::ReadMessageTool));
        registry.register(Arc::new(read_thread::ReadThreadTool));
        registry.register(Arc::new(read_attachment::ReadAttachmentTool));
        registry
    }

    pub fn register(&mut self, tool: Arc<dyn Tool<R>>) {
        self.tools.insert(tool.name(), tool);
    }

    pub fn with_tool(mut self, tool: Arc<dyn Tool<R>>) -> Self {
        self.register(tool);
        self
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool<R>>> {
        self.tools.get(name).cloned()
    }

    pub fn catalogue(&self, semantic_available: bool) -> ToolCatalogue<R> {
        let filtered: BTreeMap<&'static str, Arc<dyn Tool<R>>> = self
            .tools
            .iter()
            .filter(|(name, _)| semantic_available || **name != SEMANTIC_SEARCH_NAME)
            .map(|(name, tool)| (*name, Arc::clone(tool)))
            .collect();
        let fingerprint = filtered
            .keys()
            .copied()
            .collect::<Vec<_>>()
            .join(",");
        ToolCatalogue {
            tools: filtered,
            semantic_available: semantic_available,
            fingerprint: fingerprint,
        }
    }

    pub async fn catalogue_for_account(
        &self,
        service: &AiService,
        account_id: &str,
    ) -> Result<ToolCatalogue<R>, String> {
        let usable = semantic_index_usable(service, account_id).await?;
        Ok(self.catalogue(usable))
    }
}

pub struct ToolCatalogue<R: Runtime> {
    tools: BTreeMap<&'static str, Arc<dyn Tool<R>>>,
    semantic_available: bool,
    fingerprint: String,
}

impl<R: Runtime> Clone for ToolCatalogue<R> {
    fn clone(&self) -> Self {
        Self {
            tools: self.tools.clone(),
            semantic_available: self.semantic_available,
            fingerprint: self.fingerprint.clone(),
        }
    }
}

impl<R: Runtime> ToolCatalogue<R> {
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub fn semantic_available(&self) -> bool {
        self.semantic_available
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool<R>>> {
        self.tools.get(name).cloned()
    }

    pub fn names(&self) -> Vec<String> {
        self.tools.keys().map(|name| (*name).to_owned()).collect()
    }

    pub fn model_tool_names(&self) -> Vec<String> {
        self.tools
            .keys()
            .filter(|name| **name != LIST_TOOLS_NAME)
            .map(|name| (*name).to_owned())
            .collect()
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools.values().map(|tool| tool.definition()).collect()
    }

    pub fn diff(&self, previous_model_tools: &[String]) -> (Vec<String>, Vec<String>) {
        let current: BTreeSet<String> = self.model_tool_names().into_iter().collect();
        let previous: BTreeSet<String> = previous_model_tools.iter().cloned().collect();
        let added = current.difference(&previous).cloned().collect();
        let removed = previous.difference(&current).cloned().collect();
        (added, removed)
    }
}

pub async fn semantic_index_usable(service: &AiService, account_id: &str) -> Result<bool, String> {
    let id = account_id.to_owned();
    let has_config = service
        .storage()
        .run(move |connection| Ok(AccountAiConfigRepository::get(connection, &id)?.is_some()))
        .await
        .map_err(|error| error.to_string())?;
    if !has_config {
        return Ok(false);
    }
    if service.needs_rebuild(account_id).await? {
        return Ok(false);
    }
    let state = index::status(service, account_id.to_owned()).await?.state;
    Ok(matches!(state, IndexState::Complete | IndexState::Partial))
}
