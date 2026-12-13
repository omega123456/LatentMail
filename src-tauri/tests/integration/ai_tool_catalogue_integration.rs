use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use chrono::{Local, TimeZone};
use latentmail_lib::{
    ai::{
        harness::{
            budget::{
                estimate_tokens, DEFAULT_ROUND_LIMIT, SYSTEM_PROMPT_TOKEN_BUDGET,
                TOOL_REFERENCE_TOKEN_BUDGET,
            },
            prompt::{
                render_compaction_prompt, render_compaction_request, render_current_context,
                render_result_stub, render_summary_section, render_system_prompt,
                render_tool_reference, CompactionRequestInput, CurrentContextInput,
                SystemPromptInput,
            },
            references::{extract_citations, MessageIdentity, ReferenceStore, ReferenceTable},
        },
        tools::{
            display_target_safely, execute_safely, invalid_arguments_error, parse_json_args,
            parse_safely, semantic_index_usable, tool_schema, truncate_chars, unknown_tool_error,
            unparseable_arguments_error, CanonicalInput, DisplayedReferences, Tool, ToolContext, ToolDisplay,
            ToolFuture, ToolOutcome, ToolOutcomeStatus, ToolRegistry, LIST_TOOLS_NAME,
            SEMANTIC_SEARCH_NAME,
        },
        AiService, IndexState,
    },
    storage::{
        passage_body, similarity_from_distance, Account, AccountAiConfigRepository,
        AccountRepository, EmbeddingModelSpec, EmbeddingRepository, HtmlPresence, Message,
        MessageEmbedding, MessageRepository, Storage, CANDIDATE_BUDGET, SIMILARITY_FLOOR,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum SortOrder {
    Newest,
    Oldest,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SampleSearchArgs {
    #[schemars(description = "Search query string.")]
    #[serde(default)]
    query: String,
    #[schemars(description = "Result sort direction.")]
    #[serde(default = "default_sort")]
    sort: SortOrder,
    #[schemars(description = "Number of results to skip.")]
    #[serde(default)]
    offset: usize,
}

fn default_sort() -> SortOrder {
    SortOrder::Newest
}

struct FakeSearchTool;

impl<R: Runtime> Tool<R> for FakeSearchTool {
    fn name(&self) -> &'static str {
        SEMANTIC_SEARCH_NAME
    }

    fn description(&self) -> &'static str {
        "Search emails by meaning."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<SampleSearchArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: SampleSearchArgs =
            parse_json_args(SEMANTIC_SEARCH_NAME, raw_arguments, "{\"query\":\"invoice\"}")?;
        parsed.query = parsed.query.trim().to_owned();
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        input
            .json
            .get("query")
            .and_then(Value::as_str)
            .filter(|query| !query.is_empty())
            .map(str::to_owned)
    }

    fn execute<'a>(
        &'a self,
        _context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        let query = input
            .json
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Box::pin(async move {
            ToolOutcome::done(
                format!("Results for {query}: {}", "é".repeat(50)),
                ToolDisplay {
                    target: Some(query),
                    count: Some(1),
                    preview: vec!["[1] sample".into()],
                    more_count: 0,
                    references: DisplayedReferences {
                        newly_assigned: vec![1],
                        shown: vec![1],
                    },
                    error: None,
                    catalogue: None,
                },
            )
        })
    }
}

struct PanickingTool;

impl<R: Runtime> Tool<R> for PanickingTool {
    fn name(&self) -> &'static str {
        "panicking_tool"
    }

    fn description(&self) -> &'static str {
        "Always panics."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<latentmail_lib::ai::tools::list_tools::ListToolsArgs>()
    }

    fn parse(&self, _raw_arguments: &str) -> Result<CanonicalInput, String> {
        panic!("parse exploded")
    }

    fn display_target(
        &self,
        _input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        panic!("target exploded")
    }

    fn execute<'a>(
        &'a self,
        _context: &'a ToolContext<R>,
        _input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move {
            panic!("execute exploded");
        })
    }
}

fn assert_self_contained_schema(value: &Value) {
    let Some(object) = value.as_object() else {
        return;
    };
    assert!(
        !object.contains_key("$schema"),
        "schema must not contain $schema: {value}"
    );
    assert!(
        !object.contains_key("$ref"),
        "schema must not contain $ref: {value}"
    );
    assert!(
        !object.contains_key("$defs"),
        "schema must not contain $defs: {value}"
    );
    assert!(
        !object.contains_key("definitions"),
        "schema must not contain definitions: {value}"
    );
    for child in object.values() {
        assert_self_contained_schema(child);
    }
}

fn build_context(
    semantic_available: bool,
    available_tools: Vec<String>,
    result_char_cap: usize,
) -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    ToolContext<tauri::test::MockRuntime>,
) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(
        &storage.connection().unwrap(),
        &Account {
            id: "account".into(),
            email: "me@example.com".into(),
            display_name: "Me".into(),
            avatar_url: None,
            history_id: None,
            needs_reauthentication: false,
            created_at: 1,
            updated_at: 1,
        },
    )
    .unwrap();
    let service = AiService::new(storage.clone());
    let app = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let context = ToolContext {
        app: app.handle().clone(),
        storage: storage,
        service: service,
        account_id: "account".into(),
        account_email: "me@example.com".into(),
        open_thread_id: Some("thread-1".into()),
        references: ReferenceStore::new(),
        result_char_cap: result_char_cap,
        pdf_timeout: Duration::from_secs(15),
        semantic_available: semantic_available,
        available_tools: available_tools,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    (directory, app, context)
}

const BASE_TOOL_NAMES: &[&str] = &[
    "current_context",
    "current_view",
    "list_labels",
    "list_tools",
    "lookup_contacts",
    "mailbox_overview",
    "read_attachment",
    "read_message",
    "read_thread",
    "search_messages",
];

#[test]
fn registry_schemas_are_self_contained_and_catalogue_fingerprints_gate_semantic_search() {
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry();
    let expected_without_semantic: Vec<String> =
        BASE_TOOL_NAMES.iter().map(|name| (*name).to_owned()).collect();
    let mut expected_with_semantic = expected_without_semantic.clone();
    expected_with_semantic.push(SEMANTIC_SEARCH_NAME.to_owned());

    assert!(registry.get(LIST_TOOLS_NAME).is_some());
    assert!(registry.get(SEMANTIC_SEARCH_NAME).is_some());

    let without_semantic = registry.catalogue(false);
    assert!(!without_semantic.semantic_available());
    assert_eq!(without_semantic.names(), expected_without_semantic);
    assert_eq!(without_semantic.model_tool_names().len(), 9);
    assert!(without_semantic.get(SEMANTIC_SEARCH_NAME).is_none());

    let with_semantic = registry.catalogue(true);
    assert!(with_semantic.semantic_available());
    assert_eq!(with_semantic.names(), expected_with_semantic);
    assert_eq!(with_semantic.model_tool_names().len(), 10);
    assert_ne!(without_semantic.fingerprint(), with_semantic.fingerprint());
    assert_eq!(
        with_semantic.diff(&without_semantic.model_tool_names()),
        (vec![SEMANTIC_SEARCH_NAME.to_owned()], Vec::new())
    );
    assert_eq!(
        without_semantic.diff(&with_semantic.model_tool_names()),
        (Vec::new(), vec![SEMANTIC_SEARCH_NAME.to_owned()])
    );

    let definitions = with_semantic.definitions();
    assert_eq!(definitions.len(), 11);
    for definition in &definitions {
        assert!(!definition.description.is_empty());
        assert_eq!(definition.parameters["type"], "object");
        assert!(definition.parameters["properties"].is_object());
        assert_self_contained_schema(&definition.parameters);
    }
    let semantic_def = definitions
        .iter()
        .find(|def| def.name == SEMANTIC_SEARCH_NAME)
        .unwrap();
    assert!(semantic_def.parameters["properties"]["query"]["description"].is_string());
    let read_def = definitions
        .iter()
        .find(|def| def.name == "read_message")
        .unwrap();
    assert!(read_def.parameters["properties"]["ref"].is_object());
}

#[tokio::test]
async fn list_tools_renders_reference_for_availability_and_rejects_unknown_arguments() {
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeSearchTool));
    let tool = registry.get(LIST_TOOLS_NAME).unwrap();

    let canonical_empty = tool.parse("").unwrap();
    let canonical_object = tool.parse("  {}  ").unwrap();
    assert_eq!(canonical_empty, canonical_object);

    let parse_error = tool.parse("{\"unexpected\":true}").unwrap_err();
    assert!(parse_error.contains("Invalid arguments for list_tools"));
    assert!(parse_error.contains("Example: {}"));

    let (_dir_a, _app_a, context_without) = build_context(false, vec![LIST_TOOLS_NAME.into()], 50_000);
    assert!(tool.display_target(&canonical_empty, &context_without).is_none());
    let outcome_without = execute_safely(
        Arc::clone(&tool),
        context_without,
        canonical_empty.clone(),
    )
    .await;
    assert_eq!(outcome_without.status, ToolOutcomeStatus::Done);
    assert!(!outcome_without.content.contains("## semantic_search"));
    assert!(outcome_without
        .content
        .contains("7. Keyword searches found nothing: try different or fewer words."));
    assert_eq!(outcome_without.display.count, Some(0));
    assert!(outcome_without
        .display
        .catalogue
        .as_ref()
        .unwrap()
        .tool_names
        .is_empty());

    let (_dir_b, _app_b, context_with) = build_context(
        true,
        vec![LIST_TOOLS_NAME.into(), SEMANTIC_SEARCH_NAME.into()],
        50_000,
    );
    let outcome_with = execute_safely(tool, context_with, canonical_empty).await;
    assert_eq!(outcome_with.status, ToolOutcomeStatus::Done);
    assert!(outcome_with.content.contains("## semantic_search"));
    assert!(outcome_with
        .content
        .contains("7. Keyword searches found nothing, or the question describes a topic in vague words: call semantic_search."));
    assert_eq!(outcome_with.display.count, Some(1));
    assert_eq!(
        outcome_with.display.catalogue.unwrap().tool_names,
        vec![SEMANTIC_SEARCH_NAME.to_owned()]
    );
}

#[tokio::test]
async fn canonical_parsing_target_derivation_char_capping_and_panic_containment_work() {
    let search_tool: Arc<dyn Tool<tauri::test::MockRuntime>> = Arc::new(FakeSearchTool);
    let first = search_tool
        .parse("{\"offset\":0,\"query\":\"  electricity  \"}")
        .unwrap();
    let second = search_tool
        .parse("{\"query\":\"electricity\",\"sort\":\"newest\"}")
        .unwrap();
    assert_eq!(first, second);
    let nested_a = CanonicalInput::from_value(serde_json::json!({"b": [1, {"z": 2, "a": 1}], "a": true}));
    let nested_b = CanonicalInput::from_value(serde_json::json!({"a": true, "b": [1, {"a": 1, "z": 2}]}));
    assert_eq!(nested_a, nested_b);

    let (_dir, _app, context) = build_context(true, vec![SEMANTIC_SEARCH_NAME.into()], 25);
    assert_eq!(
        search_tool.display_target(&first, &context).as_deref(),
        Some("electricity")
    );
    let outcome = execute_safely(search_tool, context.clone(), first).await;
    assert_eq!(outcome.status, ToolOutcomeStatus::Done);
    assert_eq!(outcome.content.chars().count(), 25);
    assert_eq!(truncate_chars("hello", 10), "hello");

    let panic_tool: Arc<dyn Tool<tauri::test::MockRuntime>> = Arc::new(PanickingTool);
    assert!(parse_safely(panic_tool.as_ref(), "{}").is_err());
    assert!(display_target_safely(
        panic_tool.as_ref(),
        &CanonicalInput::from_value(serde_json::json!({})),
        &context
    )
    .is_none());
    let panicked = execute_safely(
        panic_tool,
        context,
        CanonicalInput::from_value(serde_json::json!({})),
    )
    .await;
    assert_eq!(panicked.status, ToolOutcomeStatus::Failed);
    assert!(panicked.content.contains("panicking_tool"));

    let unknown = unknown_tool_error("delete_mail", &["list_tools".into()]);
    assert_eq!(unknown.status, ToolOutcomeStatus::Failed);
    assert!(unknown.content.contains("delete_mail"));
    assert!(unknown.content.contains("list_tools"));

    let invalid = invalid_arguments_error("lookup_contacts", "name too short", "{\"name\":\"Anna\"}");
    assert!(invalid.contains("lookup_contacts"));
    assert!(invalid.contains("name too short"));
    assert!(invalid.contains("Example: {\"name\":\"Anna\"}"));

    let unparseable = unparseable_arguments_error("read_message", "missing ref", "{\"ref\":1}");
    assert_eq!(unparseable.status, ToolOutcomeStatus::Failed);
    assert_eq!(unparseable.display.error.as_deref(), Some(unparseable.content.as_str()));
}

fn seed_indexed_message(storage: &Storage) {
    let connection = storage.connection().unwrap();
    AccountAiConfigRepository::set_enabled(&connection, "account", true).unwrap();
    AccountAiConfigRepository::set_embedding_model(
        &connection,
        "account",
        EmbeddingModelSpec {
            model: "embed",
            dimensions: 2,
        },
    )
    .unwrap();
    EmbeddingRepository::create(&connection, "account", 2).unwrap();
    MessageRepository::write_full_state(
        &connection,
        &Message {
            account_id: "account".into(),
            id: "m1".into(),
            thread_id: "t1".into(),
            rfc_message_id: None,
            sender: "sender@example.com".into(),
            recipients: "me@example.com".into(),
            subject: "Subject".into(),
            sent_at: 100,
            snippet: "Snippet".into(),
            html_body: None,
            plain_body: Some("Body".into()),
            has_attachments: false,
            is_unread: false,
            is_starred: false,
            history_id: 1,
            truncated_body: Some("Body".into()),
            html_presence: HtmlPresence::Absent,
        },
    )
    .unwrap();
    let message_seq: i64 = connection
        .query_row(
            "SELECT seq FROM messages WHERE account_id='account' AND id='m1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    EmbeddingRepository::write(
        &connection,
        "account",
        &[MessageEmbedding {
            message_seq: message_seq,
            chunk_index: 0,
            vector: vec![1.0, 0.0],
        }],
    )
    .unwrap();
}

#[tokio::test]
async fn catalogue_for_account_reflects_semantic_index_usability() {
    let (_dir, _app, context) = build_context(false, vec![], 10_000);
    let registry = ToolRegistry::<tauri::test::MockRuntime>::default_registry()
        .with_tool(Arc::new(FakeSearchTool));

    assert!(!semantic_index_usable(&context.service, "account").await.unwrap());
    assert!(!registry
        .catalogue_for_account(&context.service, "account")
        .await
        .unwrap()
        .semantic_available());

    seed_indexed_message(&context.storage);

    assert!(semantic_index_usable(&context.service, "account").await.unwrap());
    assert!(registry
        .catalogue_for_account(&context.service, "account")
        .await
        .unwrap()
        .semantic_available());

    context.service.set_index_state("account", IndexState::Partial).unwrap();
    assert!(semantic_index_usable(&context.service, "account").await.unwrap());

    context.service.set_index_state("account", IndexState::Building).unwrap();
    assert!(!semantic_index_usable(&context.service, "account").await.unwrap());
}

fn sample_identity(id: &str, subject: &str, sent_at: i64) -> MessageIdentity {
    MessageIdentity {
        message_id: id.into(),
        thread_id: format!("thr-{id}"),
        sender: "Anna <anna@example.com>".into(),
        subject: subject.into(),
        sent_at: sent_at,
    }
}

#[test]
fn reference_table_and_store_assign_stable_numbers_and_extract_sorted_citations() {
    let mut table = ReferenceTable::new();
    assert!(table.is_empty());
    let first = table.assign(sample_identity("msg-1", "Budget", 1_700_000_000));
    assert_eq!((first.reference, first.newly_assigned), (1, true));
    let duplicate = table.assign(sample_identity("msg-1", "Budget", 1_700_000_000));
    assert_eq!((duplicate.reference, duplicate.newly_assigned), (1, false));
    let second = table.assign(sample_identity("msg-2", "Invoice", 1_700_000_100));
    assert_eq!(second.reference, 2);
    assert_eq!(table.len(), 2);
    assert!(table.contains(2) && !table.contains(0) && !table.contains(3));
    assert_eq!(table.reference_for_message("msg-2"), Some(2));
    assert_eq!(table.get(1).unwrap().subject, "Budget");
    assert_eq!(
        extract_citations("See [2], [[1]], [0], [], [abc], [99], and [2] again."),
        vec![1, 2, 99]
    );
    let cited = table.cited_entries("Quoted [2] before [1] and invalid [99].");
    assert_eq!(
        cited.iter().map(|entry| entry.reference).collect::<Vec<_>>(),
        vec![1, 2]
    );

    let store = ReferenceStore::new();
    assert!(store.is_empty().unwrap());
    let assigned = store.assign(sample_identity("msg-a", "Hi", 10)).unwrap();
    assert_eq!(assigned.reference, 1);
    assert!(store.contains(1).unwrap() && store.len().unwrap() == 1);
    assert_eq!(store.reference_for_message("msg-a").unwrap(), Some(1));
    assert_eq!(store.get(1).unwrap().unwrap().message_id, "msg-a");
    assert_eq!(store.cited_entries("Reply [1] [5]").unwrap().len(), 1);
    store.clear().unwrap();
    assert!(store.is_empty().unwrap());
}

fn assert_compaction_prompt_rendering() {
    let compaction = render_compaction_prompt("me@example.com", 1_950);
    assert!(!compaction.contains("{{"));
    assert!(compaction.contains("me@example.com") && compaction.contains("1950"));

    let with_question = render_compaction_request(&CompactionRequestInput {
        summary_word_limit: 950,
        current_question: Some("Did the bill go up?"),
        transcript: "USER:\nHello",
    });
    assert!(!with_question.contains("{{"));
    assert!(with_question.contains("Did the bill go up?") && with_question.contains("USER:\nHello"));

    let without_question = render_compaction_request(&CompactionRequestInput {
        summary_word_limit: 950,
        current_question: None,
        transcript: "USER:\nHello",
    });
    assert!(!without_question.contains("{{") && !without_question.contains("\n\n\n"));

    let summary_section = render_summary_section("QUESTIONS AND ANSWERS\n- none");
    assert!(!summary_section.contains("{{") && summary_section.contains("QUESTIONS AND ANSWERS"));
    assert_eq!(
        render_result_stub("search_messages", &[3, 5, 9]),
        "[Earlier result removed to save space. Tool: search_messages. Emails it showed: [3], [5], [9]. Call the tool again if you need this text.]"
    );
    assert_eq!(
        render_result_stub("list_labels", &[]),
        "[Earlier result removed to save space. Tool: list_labels. Emails it showed: none. Call the tool again if you need this text.]"
    );
    assert_eq!(estimate_tokens(""), 0);
}

#[test]
fn prompts_render_every_placeholder_cleanly_and_stay_within_token_budgets() {
    let system = render_system_prompt(&SystemPromptInput {
        user_email: "long.account.name@company-domain.example.com",
        round_limit: DEFAULT_ROUND_LIMIT,
    });
    assert!(!system.contains("{{"));
    assert!(system.contains("long.account.name@company-domain.example.com"));
    assert!(system.contains("the app calls current_context for you"));
    assert!(!system.contains("Current date and time"));
    assert!(!system.contains("email open right now"));
    assert!(system.contains("at most 25 rounds"));
    assert!(estimate_tokens(&system) < SYSTEM_PROMPT_TOKEN_BUDGET);

    let now = Local.with_ymd_and_hms(2026, 12, 12, 14, 5, 0).unwrap();
    let context_open = render_current_context(&CurrentContextInput {
        now: now,
        has_open_email: true,
    });
    let utc_offset = now.format("%:z").to_string();
    assert_eq!(
        context_open,
        format!(
            "Current date and time: Saturday, 2026-12-12, 14:05 (UTC{utc_offset})\nThe user has an email open right now. If the question could be about it, call current_view."
        )
    );
    let context_closed = render_current_context(&CurrentContextInput {
        now: now,
        has_open_email: false,
    });
    assert!(context_closed.ends_with("\nThe user has no email open right now."));

    let tools_with_semantic = render_tool_reference(true);
    assert!(!tools_with_semantic.contains("{{"));
    assert!(tools_with_semantic.contains("## semantic_search"));
    assert!(estimate_tokens(&tools_with_semantic) < TOOL_REFERENCE_TOKEN_BUDGET);

    let tools_without_semantic = render_tool_reference(false);
    assert!(!tools_without_semantic.contains("{{"));
    assert!(!tools_without_semantic.contains("## semantic_search"));
    assert!(!tools_without_semantic.contains("\n\n\n"));

    assert_compaction_prompt_rendering();
}

#[test]
fn moved_storage_retrieval_constants_and_passage_helpers_preserve_behaviour() {
    assert_eq!(CANDIDATE_BUDGET, 1360);
    assert!((SIMILARITY_FLOOR - 0.5).abs() < f64::EPSILON);
    assert!((similarity_from_distance(0.25) - 0.75).abs() < f64::EPSILON);
    assert_eq!(passage_body(0, "From: a\nSubject: b\n\nActual body"), "Actual body");
    assert_eq!(passage_body(0, "No header break"), "No header break");
    assert_eq!(passage_body(1, "Keep\n\nEverything"), "Keep\n\nEverything");
}
