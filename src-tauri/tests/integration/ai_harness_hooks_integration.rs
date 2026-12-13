use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use chrono::{DateTime, TimeZone, Utc};
use latentmail_lib::ai::{
    harness::{
        budget::HarnessLimits,
        hooks::{
            AcceptedCall, BareOrHook, BatchResult, CallCapHook, CandidateCall, HarnessHook,
            HookSet, Observation, PostRoundDecision, PreToolContext, PreToolDecision,
            QuerySizeHook, RepeatCallHook, SearchPage, SearchStallHook, ToolErrorRetryHook,
            ZeroResultNarrowingHook, ZeroResultStreakHook, MAX_SEARCH_TEXT_TERMS,
            ZERO_RESULT_STREAK_LIMIT,
        },
        session::SessionBeginRequest,
        start_with,
        transcript::{ExchangeStart, ToolCallRecord, ToolResultRecord, Transcript, TranscriptTurn},
        HarnessConfig, StartRunInput,
    },
    tools::{
        search_messages::{SearchMessagesArgs, SearchSort, SEARCH_MESSAGES_NAME},
        CanonicalInput, ToolDisplay, ToolFailure, ToolOutcome, LIST_TOOLS_NAME,
    },
};
use serde_json::{json, Value};
use wiremock::{MockServer, ResponseTemplate};

use super::ai_harness_loop_integration::{
    build_fixture, mount_script, sse_response, sse_text, sse_tool_calls, wait_for_done,
};
use crate::support::{day_ts, seed_accounts_and_labels, seed_email, SeedEmail};

const READ_MESSAGE: &str = "read_message";
const STALL_WARNING: &str = "Repeated searches added no new messages";
const STALL_REDIRECT: &str = "one untried search_messages page";
const NARROWING_DENIAL: &str = "found 0 emails. This search keeps all of its conditions";

fn fixed_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 13, 14, 0, 0).unwrap()
}

fn search_input(query: &str) -> CanonicalInput {
    CanonicalInput::from_value(json!({"query": query, "sort": "newest", "offset": 0}))
}

struct ContextParts {
    transcript: Transcript,
    catalogue_pinned: bool,
    earlier_in_round: Vec<AcceptedCall>,
    limits: HarnessLimits,
}

impl ContextParts {
    fn new() -> Self {
        Self {
            transcript: Transcript::new(),
            catalogue_pinned: false,
            earlier_in_round: Vec::new(),
            limits: HarnessLimits::default(),
        }
    }

    fn context(&self) -> PreToolContext<'_> {
        PreToolContext {
            transcript: &self.transcript,
            catalogue_pinned: self.catalogue_pinned,
            earlier_in_round: &self.earlier_in_round,
            limits: &self.limits,
            now: fixed_now(),
        }
    }
}

fn decide(hook: &dyn HarnessHook, tool: &str, input: &CanonicalInput) -> PreToolDecision {
    let parts = ContextParts::new();
    let call = CandidateCall {
        tool: tool,
        input: input,
        position: 0,
    };
    hook.before_call(&call, &parts.context())
}

fn search(query: &str) -> PreToolDecision {
    let input = search_input(query);
    HookSet::standard().before_call(
        &CandidateCall {
            tool: SEARCH_MESSAGES_NAME,
            input: &input,
            position: 0,
        },
        &ContextParts::new().context(),
    )
}

fn record(tool: &str, shown_references: Vec<usize>) -> ToolResultRecord {
    ToolResultRecord {
        call_id: format!("call-{tool}"),
        tool: tool.to_owned(),
        canonical_key: Some("{}".to_owned()),
        content: "Synthetic rows".to_owned(),
        shown_references: shown_references,
        intact: true,
    }
}

struct PageSpec<'a> {
    query: &'a str,
    sort: SearchSort,
    offset: usize,
    total: usize,
    shown: Vec<usize>,
}

fn page(spec: PageSpec<'_>) -> BatchResult {
    BatchResult {
        record: record(SEARCH_MESSAGES_NAME, spec.shown),
        observation: Observation::Page(SearchPage {
            arguments: SearchMessagesArgs {
                query: spec.query.to_owned(),
                sort: spec.sort,
                offset: spec.offset,
            },
            total: spec.total,
        }),
    }
}

fn newest_page(query: &str, total: usize, shown: Vec<usize>) -> BatchResult {
    page(PageSpec {
        query: query,
        sort: SearchSort::Newest,
        offset: 0,
        total: total,
        shown: shown,
    })
}

fn empty_page(query: &str) -> BatchResult {
    newest_page(query, 0, Vec::new())
}

fn failure(tool: &str) -> BatchResult {
    BatchResult {
        record: record(tool, Vec::new()),
        observation: Observation::Failure,
    }
}

fn denied(tool: &str) -> BatchResult {
    BatchResult {
        record: record(tool, Vec::new()),
        observation: Observation::Denied,
    }
}

fn unrelated(tool: &str) -> BatchResult {
    BatchResult {
        record: record(tool, vec![1]),
        observation: Observation::Unrelated,
    }
}

fn after(hook: &mut dyn HarnessHook, batch: Vec<BatchResult>) -> PostRoundDecision {
    let mut batch = batch;
    hook.after_round(&mut batch)
}

fn is_notice_containing(decision: &PostRoundDecision, text: &str) -> bool {
    matches!(decision, PostRoundDecision::Notice(notice) if notice.contains(text))
}

#[test]
fn the_call_cap_denies_only_calls_past_the_round_limit() {
    let parts = ContextParts::new();
    let input = search_input("drive");
    let limit = parts.limits.max_calls_per_round;
    let at = |position: usize| {
        CallCapHook.before_call(
            &CandidateCall {
                tool: SEARCH_MESSAGES_NAME,
                input: &input,
                position: position,
            },
            &parts.context(),
        )
    };
    assert_eq!(at(limit - 1), PreToolDecision::Allow);
    assert_eq!(
        at(limit),
        PreToolDecision::Deny("Too many tool calls at once. Call at most 5 tools per round.".to_owned())
    );
}

fn transcript_with_intact_call(tool: &str, canonical_key: &str, intact: bool) -> Transcript {
    let mut transcript = Transcript::new();
    transcript.push_exchange(ExchangeStart {
        question: "Q".to_owned(),
        context_reading: None,
    });
    transcript.push_turn(TranscriptTurn::ToolRound {
        interim_text: None,
        calls: vec![ToolCallRecord {
            call_id: "c1".to_owned(),
            tool: tool.to_owned(),
            raw_arguments: "{}".to_owned(),
            canonical_key: Some(canonical_key.to_owned()),
            input_json: json!({}),
        }],
        results: vec![ToolResultRecord {
            intact: intact,
            canonical_key: Some(canonical_key.to_owned()),
            ..record(tool, Vec::new())
        }],
    });
    transcript
}

#[test]
fn repeat_calls_are_denied_within_the_round_the_question_and_for_a_pinned_catalogue() {
    let input = search_input("drive");
    let call = CandidateCall {
        tool: SEARCH_MESSAGES_NAME,
        input: &input,
        position: 1,
    };
    let mut parts = ContextParts::new();
    assert_eq!(RepeatCallHook.before_call(&call, &parts.context()), PreToolDecision::Allow);

    parts.earlier_in_round = vec![AcceptedCall {
        tool: SEARCH_MESSAGES_NAME.to_owned(),
        canonical_key: input.key.clone(),
    }];
    assert_eq!(
        RepeatCallHook.before_call(&call, &parts.context()),
        PreToolDecision::Deny(
            "You already called search_messages with this input in this round. Use that call's result."
                .to_owned()
        )
    );

    parts.earlier_in_round = vec![AcceptedCall {
        tool: READ_MESSAGE.to_owned(),
        canonical_key: input.key.clone(),
    }];
    assert_eq!(RepeatCallHook.before_call(&call, &parts.context()), PreToolDecision::Allow);

    parts.transcript = transcript_with_intact_call(SEARCH_MESSAGES_NAME, &input.key, true);
    assert_eq!(
        RepeatCallHook.before_call(&call, &parts.context()),
        PreToolDecision::Deny(
            "You already called search_messages with this input. Its result is earlier in the conversation."
                .to_owned()
        )
    );
    parts.transcript = transcript_with_intact_call(SEARCH_MESSAGES_NAME, &input.key, false);
    assert_eq!(RepeatCallHook.before_call(&call, &parts.context()), PreToolDecision::Allow);

    let empty = CanonicalInput::from_value(json!({}));
    let list_tools = CandidateCall {
        tool: LIST_TOOLS_NAME,
        input: &empty,
        position: 0,
    };
    assert_eq!(RepeatCallHook.before_call(&list_tools, &parts.context()), PreToolDecision::Allow);
    parts.catalogue_pinned = true;
    assert!(matches!(
        RepeatCallHook.before_call(&list_tools, &parts.context()),
        PreToolDecision::Deny(_)
    ));
}

#[test]
fn a_bare_or_is_denied_but_a_quoted_or_and_other_tools_are_allowed() {
    assert!(matches!(
        decide(&BareOrHook, SEARCH_MESSAGES_NAME, &search_input("nas OR ssd")),
        PreToolDecision::Deny(reason) if reason.contains("Run one search per word")
    ));
    for query in ["\"nas OR ssd\"", "nas or ssd", "nas ssd"] {
        assert_eq!(
            decide(&BareOrHook, SEARCH_MESSAGES_NAME, &search_input(query)),
            PreToolDecision::Allow
        );
    }
    assert_eq!(
        decide(&BareOrHook, READ_MESSAGE, &search_input("nas OR ssd")),
        PreToolDecision::Allow
    );
    let malformed = CanonicalInput::from_value(json!({"query": 7}));
    assert_eq!(decide(&BareOrHook, SEARCH_MESSAGES_NAME, &malformed), PreToolDecision::Allow);
}

#[test]
fn queries_with_more_text_terms_than_the_cap_are_denied() {
    let words: Vec<String> = (0..MAX_SEARCH_TEXT_TERMS).map(|index| format!("w{index}")).collect();
    let at_cap = format!("{} is:unread has:attachment label:Inbox", words.join(" "));
    assert_eq!(
        decide(&QuerySizeHook, SEARCH_MESSAGES_NAME, &search_input(&at_cap)),
        PreToolDecision::Allow
    );
    let over_cap = format!("{} -extra", words.join(" "));
    assert!(matches!(
        decide(&QuerySizeHook, SEARCH_MESSAGES_NAME, &search_input(&over_cap)),
        PreToolDecision::Deny(reason) if reason.contains("Use 1 to 3 key words")
    ));
}

#[test]
fn a_search_that_narrows_an_earlier_zero_result_search_is_denied() {
    let mut hook = ZeroResultNarrowingHook::default();
    let narrower = search_input("drive health -test -result");
    assert_eq!(decide(&hook, SEARCH_MESSAGES_NAME, &narrower), PreToolDecision::Allow);

    let round = vec![
        empty_page("drive health -test"),
        newest_page("drive", 3, vec![1, 2, 3]),
        failure(READ_MESSAGE),
    ];
    assert_eq!(after(&mut hook, round), PostRoundDecision::Continue);

    let PreToolDecision::Deny(reason) = decide(&hook, SEARCH_MESSAGES_NAME, &narrower) else {
        panic!("narrowing an empty search must be denied");
    };
    assert!(reason.starts_with("The search \"drive health -test\" found 0 emails."));
    assert!(reason.contains("tell the user you found nothing"));
    let same_query_oldest =
        CanonicalInput::from_value(json!({"query": "drive health -test", "sort": "oldest", "offset": 0}));
    assert!(matches!(
        decide(&hook, SEARCH_MESSAGES_NAME, &same_query_oldest),
        PreToolDecision::Deny(_)
    ));
    for allowed in ["drive health", "drive -test", "drive health -test in:trash", "drive report"] {
        assert_eq!(
            decide(&hook, SEARCH_MESSAGES_NAME, &search_input(allowed)),
            PreToolDecision::Allow,
            "{allowed}"
        );
    }

    hook.on_evidence_replaced();
    assert!(matches!(decide(&hook, SEARCH_MESSAGES_NAME, &narrower), PreToolDecision::Deny(_)));
}

#[test]
fn three_distinct_zero_result_searches_in_a_row_force_an_answer() {
    let mut hook = ZeroResultStreakHook::default();
    assert_eq!(after(&mut hook, vec![empty_page("a"), empty_page("a")]), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![denied(SEARCH_MESSAGES_NAME), failure(READ_MESSAGE)]), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![empty_page("b"), newest_page("c", 2, vec![1])]), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![empty_page("d"), empty_page("e")]), PostRoundDecision::Continue);
    assert_eq!(ZERO_RESULT_STREAK_LIMIT, 3);
    assert_eq!(after(&mut hook, vec![empty_page("f")]), PostRoundDecision::Answer);
}

#[test]
fn two_failures_of_one_tool_in_a_row_get_one_notice_per_streak() {
    let mut hook = ToolErrorRetryHook::default();
    assert_eq!(after(&mut hook, vec![failure(READ_MESSAGE)]), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![denied(READ_MESSAGE), failure(SEARCH_MESSAGES_NAME)]), PostRoundDecision::Continue);
    let notice = after(&mut hook, vec![failure(READ_MESSAGE)]);
    assert_eq!(
        notice,
        PostRoundDecision::Notice(
            "read_message returned an error twice in a row. Do not try it again the same way. Use another tool, or tell the user what went wrong."
                .to_owned()
        )
    );
    assert_eq!(after(&mut hook, vec![failure(READ_MESSAGE)]), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![unrelated(READ_MESSAGE), failure(READ_MESSAGE)]), PostRoundDecision::Continue);
    let both = after(&mut hook, vec![failure(READ_MESSAGE), failure(SEARCH_MESSAGES_NAME)]);
    assert!(is_notice_containing(&both, "read_message returned an error twice"));
    assert!(is_notice_containing(&both, "search_messages returned an error twice"));
    assert_eq!(after(&mut hook, vec![newest_page("x", 1, vec![1]), failure(SEARCH_MESSAGES_NAME)]), PostRoundDecision::Continue);
}

#[test]
fn search_stall_warns_redirects_and_answers_when_no_new_message_shows() {
    let mut hook = SearchStallHook::default();
    assert_eq!(after(&mut hook, vec![newest_page("drive", 30, (1..=10).collect())]), PostRoundDecision::Continue);
    let other_query_same_rows = page(PageSpec {
        query: "drive health",
        sort: SearchSort::Oldest,
        offset: 0,
        total: 12,
        shown: (1..=10).collect(),
    });
    assert_eq!(after(&mut hook, vec![other_query_same_rows]), PostRoundDecision::Continue);
    let warning = after(&mut hook, vec![denied(SEARCH_MESSAGES_NAME), empty_page("none")]);
    assert!(is_notice_containing(&warning, STALL_WARNING));

    let mut suppressed = vec![newest_page("drive -x", 10, vec![3, 4])];
    let redirect = hook.after_round(&mut suppressed);
    assert!(is_notice_containing(&redirect, STALL_REDIRECT));
    assert!(is_notice_containing(&redirect, r#""query":"drive""#));
    assert!(is_notice_containing(&redirect, r#""offset":10"#));
    assert_eq!(
        suppressed[0].record.content,
        "10 matches. No new messages. Earlier references: [3, 4]."
    );
    assert_eq!(after(&mut hook, vec![denied(SEARCH_MESSAGES_NAME)]), PostRoundDecision::Answer);
}

#[test]
fn reads_failures_and_new_messages_count_as_progress_and_replaced_evidence_resets() {
    let mut hook = SearchStallHook::default();
    let seen = || newest_page("drive", 2, vec![1, 2]);
    assert_eq!(after(&mut hook, vec![seen()]), PostRoundDecision::Continue);
    for progress in [unrelated(READ_MESSAGE), failure(READ_MESSAGE), newest_page("nas", 3, vec![3])] {
        assert_eq!(after(&mut hook, vec![seen()]), PostRoundDecision::Continue);
        assert_eq!(after(&mut hook, vec![seen(), progress]), PostRoundDecision::Continue);
    }
    assert_eq!(after(&mut hook, Vec::new()), PostRoundDecision::Continue);
    assert_eq!(after(&mut hook, vec![seen()]), PostRoundDecision::Continue);
    assert!(is_notice_containing(&after(&mut hook, vec![seen()]), STALL_WARNING));

    hook.on_evidence_replaced();
    let mut fresh = vec![seen()];
    assert_eq!(hook.after_round(&mut fresh), PostRoundDecision::Continue);
    assert_eq!(fresh[0].record.content, "Synthetic rows");
    assert_eq!(after(&mut hook, vec![seen()]), PostRoundDecision::Continue);
    assert!(is_notice_containing(&after(&mut hook, vec![seen()]), STALL_WARNING));
    assert_eq!(after(&mut hook, vec![seen()]), PostRoundDecision::Answer);
}

struct ScriptedHook {
    before: PreToolDecision,
    after: PostRoundDecision,
    evidence_resets: Arc<AtomicUsize>,
}

impl HarnessHook for ScriptedHook {
    fn before_call(&self, _call: &CandidateCall<'_>, _context: &PreToolContext<'_>) -> PreToolDecision {
        self.before.clone()
    }

    fn after_round(&mut self, _batch: &mut [BatchResult]) -> PostRoundDecision {
        self.after.clone()
    }

    fn on_evidence_replaced(&mut self) {
        self.evidence_resets.fetch_add(1, Ordering::SeqCst);
    }
}

struct PassiveHook;

impl HarnessHook for PassiveHook {}

fn scripted(before: PreToolDecision, after: PostRoundDecision, resets: &Arc<AtomicUsize>) -> Box<dyn HarnessHook> {
    Box::new(ScriptedHook {
        before: before,
        after: after,
        evidence_resets: Arc::clone(resets),
    })
}

#[test]
fn a_hook_set_takes_the_first_denial_any_answer_and_joins_notices() {
    let resets = Arc::new(AtomicUsize::new(0));
    let deny = |reason: &str| PreToolDecision::Deny(reason.to_owned());
    let notice = |text: &str| PostRoundDecision::Notice(text.to_owned());
    let mut set = HookSet::new(vec![
        Box::new(PassiveHook),
        scripted(PreToolDecision::Allow, notice("first"), &resets),
        scripted(deny("one"), PostRoundDecision::Continue, &resets),
        scripted(deny("two"), notice("second"), &resets),
    ]);
    let input = search_input("drive");
    let call = CandidateCall {
        tool: SEARCH_MESSAGES_NAME,
        input: &input,
        position: 0,
    };
    assert_eq!(set.before_call(&call, &ContextParts::new().context()), deny("one"));
    assert_eq!(after(&mut PassiveHook, Vec::new()), PostRoundDecision::Continue);
    let mut batch = Vec::new();
    assert_eq!(set.after_round(&mut batch), notice("first\n\nsecond"));
    set.on_evidence_replaced();
    assert_eq!(resets.load(Ordering::SeqCst), 3);

    let mut answering = HookSet::new(vec![
        scripted(PreToolDecision::Allow, notice("ignored"), &resets),
        scripted(PreToolDecision::Allow, PostRoundDecision::Answer, &resets),
    ]);
    assert_eq!(answering.before_call(&call, &ContextParts::new().context()), PreToolDecision::Allow);
    assert_eq!(answering.after_round(&mut batch), PostRoundDecision::Answer);
    let mut quiet = HookSet::new(vec![Box::new(PassiveHook)]);
    assert_eq!(quiet.after_round(&mut batch), PostRoundDecision::Continue);
}

#[test]
fn the_standard_set_denies_bare_or_and_oversized_searches_and_allows_plain_ones() {
    assert!(matches!(search("ssd OR nas"), PreToolDecision::Deny(reason) if reason.contains("no OR")));
    assert!(matches!(
        search("a b c d e f g h i"),
        PreToolDecision::Deny(reason) if reason.contains("too many words")
    ));
    assert_eq!(search("drive health"), PreToolDecision::Allow);
}

#[test]
fn executed_outcomes_map_to_pages_failures_and_unrelated_results() {
    let arguments = SearchMessagesArgs {
        query: "drive".to_owned(),
        ..SearchMessagesArgs::default()
    };
    let counted = ToolOutcome::done(
        String::new(),
        ToolDisplay {
            count: Some(4),
            ..ToolDisplay::default()
        },
    );
    let uncounted = ToolOutcome::done(String::new(), ToolDisplay::default());
    let failed = ToolOutcome::failed(ToolFailure::public("Unavailable"), None);
    let page_total = |observation: Observation| match observation {
        Observation::Page(page) => Some(page.total),
        _ => None,
    };
    assert_eq!(page_total(Observation::executed(SEARCH_MESSAGES_NAME, Some(arguments.clone()), &counted)), Some(4));
    assert!(matches!(
        Observation::executed(SEARCH_MESSAGES_NAME, Some(arguments.clone()), &uncounted),
        Observation::Failure
    ));
    assert!(matches!(Observation::executed(SEARCH_MESSAGES_NAME, None, &counted), Observation::Failure));
    assert!(matches!(
        Observation::executed(SEARCH_MESSAGES_NAME, Some(arguments), &failed),
        Observation::Failure
    ));
    assert!(matches!(Observation::executed(READ_MESSAGE, None, &failed), Observation::Failure));
    assert!(matches!(Observation::executed(READ_MESSAGE, None, &counted), Observation::Unrelated));
}

struct DriveFamily {
    id_prefix: &'static str,
    subject: &'static str,
    snippet: &'static str,
    day: u32,
}

const DRIVE_FAMILIES: [DriveFamily; 3] = [
    DriveFamily {
        id_prefix: "ssd",
        subject: "Subject: Drive Health Check Report for SSD",
        snippet: "test",
        day: 1,
    },
    DriveFamily {
        id_prefix: "nas",
        subject: "Subject: Drive Health Check Report for NAS",
        snippet: "",
        day: 10,
    },
    DriveFamily {
        id_prefix: "backup",
        subject: "Subject: Drive Health Check Report for Backup",
        snippet: "${result}",
        day: 20,
    },
];
const REPORT_MONTHS: u32 = 12;
const REPORT_YEAR: i32 = 2025;

fn seed_drive_reports(storage: &latentmail_lib::storage::Storage) {
    seed_accounts_and_labels(storage);
    let connection = storage.connection().unwrap();
    for family in &DRIVE_FAMILIES {
        for month in 1..=REPORT_MONTHS {
            seed_email(
                &connection,
                SeedEmail {
                    account_id: "acc-1",
                    id: &format!("{}-{month:02}", family.id_prefix),
                    sender: "monitor@example.com",
                    recipients: "me@example.com",
                    subject: family.subject,
                    body: family.snippet,
                    sent_at: day_ts(REPORT_YEAR, month, family.day),
                    labels: &["INBOX"],
                    has_attachment: false,
                },
            );
        }
    }
}

fn sort_twins(round: usize, query: &str) -> ResponseTemplate {
    let newest = json!({"query": query, "sort": "newest", "offset": 0}).to_string();
    let oldest = json!({"query": query, "sort": "oldest", "offset": 0}).to_string();
    let newest_id = format!("r{round}-newest");
    let oldest_id = format!("r{round}-oldest");
    sse_response(&sse_tool_calls(
        None,
        vec![
            (newest_id.as_str(), SEARCH_MESSAGES_NAME, newest.as_str()),
            (oldest_id.as_str(), SEARCH_MESSAGES_NAME, oldest.as_str()),
        ],
    ))
}

const INCIDENT_QUERIES: [&str; 7] = [
    "drive health",
    "drive health -test",
    "drive health -test -result",
    "drive health -test -result -\"no preview\"",
    "drive health -test -result -\"no preview\" -\"Subject: Subject: Drive Health Check Report for\"",
    "drive health -test -result -\"no preview\" -\"Subject: Subject: Drive Health Check Report for\" -NAS",
    "drive health -test -result -\"no preview\" -\"Subject: Subject: Drive Health Check Report for\" -NAS -ssd",
];

async fn replay_incident() -> (Vec<Value>, Vec<Value>) {
    let server = MockServer::start().await;
    let mut script: Vec<ResponseTemplate> = INCIDENT_QUERIES
        .iter()
        .enumerate()
        .map(|(index, query)| sort_twins(index + 1, query))
        .collect();
    script.push(sse_response(&sse_text("The NAS reports look healthy [1].")));
    let captured = mount_script(&server, script).await;
    let fixture = build_fixture(&format!("{}/v1", server.uri())).await;
    seed_drive_reports(&fixture.service.storage());
    start_with(
        StartRunInput {
            app: fixture.app.handle().clone(),
            service: &fixture.service,
            request: SessionBeginRequest {
                account_id: "acc-1",
                session_id: "sess-1",
                question: "How healthy is my SSD?",
                open_thread_id: None,
            },
            thinking_override: None,
        },
        HarnessConfig::default(),
    )
    .await
    .unwrap();
    let events = wait_for_done(&fixture.events, 1).await;
    let requests = captured.lock().unwrap().clone();
    (requests, events)
}

fn prompt(requests: &[Value], round: usize) -> String {
    requests[round - 1]["messages"].to_string()
}

#[tokio::test]
async fn the_logged_sort_twin_loop_is_forced_to_answer_at_round_eight() {
    let (requests, events) = replay_incident().await;
    let done = events.last().unwrap();
    assert_eq!(done["outcome"], "searchStalled");
    assert_eq!(done["finalRound"], 8);
    assert_eq!(requests.len(), 8);
    let last_message = requests[7]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last_message["content"], "Answer now.");

    assert!(requests.iter().all(|request| !request.to_string().contains("(no preview)")));
    let first_round = prompt(&requests, 2);
    assert!(first_round.contains(
        "Found 36 matching emails, sent 2025-01-01 to 2025-12-20 (showing 1-10, newest first):"
    ));
    assert!(first_round.contains("(showing 1-10, oldest first):"));
    assert!(prompt(&requests, 4).contains("Found 12 matching emails, sent 2025-01-10 to 2025-12-10"));

    assert!(!prompt(&requests, 5).contains(STALL_WARNING));
    assert_eq!(prompt(&requests, 6).matches(STALL_WARNING).count(), 1);
    assert_eq!(prompt(&requests, 7).matches(STALL_REDIRECT).count(), 1);
    assert_eq!(prompt(&requests, 8).matches(NARROWING_DENIAL).count(), 2);
    let denied_rows = events
        .iter()
        .filter(|event| event["kind"] == "toolCallFinished" && event["round"] == 7)
        .filter(|event| event["outcome"] == "failed")
        .count();
    assert_eq!(denied_rows, 2);
}
