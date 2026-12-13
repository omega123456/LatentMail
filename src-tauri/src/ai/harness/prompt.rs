use chrono::{DateTime, Local};

const SYSTEM_TEMPLATE: &str = include_str!("../../../prompts/assistant-system.md");
const TOOLS_TEMPLATE: &str = include_str!("../../../prompts/assistant-tools.md");
const SEMANTIC_BLOCK: &str = include_str!("../../../prompts/assistant-tools-semantic.md");
const COMPACTION_TEMPLATE: &str = include_str!("../../../prompts/assistant-compaction.md");
const COMPACTION_REQUEST_TEMPLATE: &str =
    include_str!("../../../prompts/assistant-compaction-request.md");
const SUMMARY_SECTION_TEMPLATE: &str = include_str!("../../../prompts/assistant-summary-section.md");
const RESULT_STUB_TEMPLATE: &str = include_str!("../../../prompts/assistant-result-stub.md");
const CURRENT_CONTEXT_TEMPLATE: &str =
    include_str!("../../../prompts/assistant-current-context.md");

const OPEN_EMAIL_PRESENT: &str =
    "The user has an email open right now. If the question could be about it, call current_view.";
const OPEN_EMAIL_ABSENT: &str = "The user has no email open right now.";

const SEMANTIC_RULE_AVAILABLE: &str = "7. Keyword searches found nothing, or the question describes a topic in vague words: call semantic_search.";
const SEMANTIC_RULE_UNAVAILABLE: &str =
    "7. Keyword searches found nothing: try different or fewer words.";

pub struct SystemPromptInput<'a> {
    pub user_email: &'a str,
    pub round_limit: usize,
}

pub struct CurrentContextInput {
    pub now: DateTime<Local>,
    pub has_open_email: bool,
}

pub struct CompactionRequestInput<'a> {
    pub summary_word_limit: usize,
    pub current_question: Option<&'a str>,
    pub transcript: &'a str,
}

pub fn format_current_datetime(now: DateTime<Local>) -> String {
    now.format("%A, %Y-%m-%d, %H:%M (UTC%:z)").to_string()
}

pub fn render_system_prompt(input: &SystemPromptInput<'_>) -> String {
    SYSTEM_TEMPLATE
        .replace("{{USER_EMAIL}}", input.user_email)
        .replace("{{ROUND_LIMIT}}", &input.round_limit.to_string())
}

pub fn render_current_context(input: &CurrentContextInput) -> String {
    let open_email = match input.has_open_email {
        true => OPEN_EMAIL_PRESENT,
        false => OPEN_EMAIL_ABSENT,
    };
    CURRENT_CONTEXT_TEMPLATE
        .trim_end()
        .replace("{{CURRENT_DATETIME}}", &format_current_datetime(input.now))
        .replace("{{OPEN_EMAIL}}", open_email)
}

pub fn render_tool_reference(semantic_available: bool) -> String {
    let (semantic_tool, semantic_rule) = match semantic_available {
        true => (SEMANTIC_BLOCK.trim_end(), SEMANTIC_RULE_AVAILABLE),
        false => ("", SEMANTIC_RULE_UNAVAILABLE),
    };
    let rendered = TOOLS_TEMPLATE
        .replace("{{SEMANTIC_TOOL}}", semantic_tool)
        .replace("{{SEMANTIC_RULE}}", semantic_rule);
    collapse_extra_blank_lines(&rendered)
}

pub fn render_compaction_prompt(user_email: &str, summary_word_limit: usize) -> String {
    COMPACTION_TEMPLATE
        .replace("{{USER_EMAIL}}", user_email)
        .replace("{{SUMMARY_WORD_LIMIT}}", &summary_word_limit.to_string())
}

pub fn render_compaction_request(input: &CompactionRequestInput<'_>) -> String {
    let current_question = input
        .current_question
        .map(|question| {
            format!(
                "The user's current question, which is NOT part of this summary, is: \"{question}\". Keep anything that helps answer it."
            )
        })
        .unwrap_or_default();
    let rendered = COMPACTION_REQUEST_TEMPLATE
        .replace(
            "{{SUMMARY_WORD_LIMIT}}",
            &input.summary_word_limit.to_string(),
        )
        .replace("{{CURRENT_QUESTION}}", &current_question)
        .replace("{{TRANSCRIPT}}", input.transcript);
    collapse_extra_blank_lines(&rendered)
}

pub fn render_summary_section(summary: &str) -> String {
    SUMMARY_SECTION_TEMPLATE.replace("{{SUMMARY}}", summary)
}

pub fn render_result_stub(tool: &str, references: &[usize]) -> String {
    let refs = match references.is_empty() {
        true => "none".to_owned(),
        false => references
            .iter()
            .map(|number| format!("[{number}]"))
            .collect::<Vec<_>>()
            .join(", "),
    };
    RESULT_STUB_TEMPLATE
        .trim_end()
        .replace("{{TOOL}}", tool)
        .replace("{{REFERENCES}}", &refs)
}

fn collapse_extra_blank_lines(text: &str) -> String {
    let mut result = text.to_owned();
    while result.contains("\n\n\n") {
        result = result.replace("\n\n\n", "\n\n");
    }
    result
}
