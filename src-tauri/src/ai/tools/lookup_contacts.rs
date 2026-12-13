use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Runtime;

use crate::contacts;

use super::{
    decode_canonical_input, invalid_arguments_error, parse_json_args, rendering::rows_preview,
    tool_schema, CanonicalInput, DisplayedReferences, Tool, ToolContext, ToolDisplay, ToolFailure,
    ToolFuture, ToolOutcome,
};

pub const LOOKUP_CONTACTS_NAME: &str = "lookup_contacts";
const MIN_NAME_CHARS: usize = 2;
const MAX_NAME_CHARS: usize = 100;
const EXAMPLE: &str = r#"{"name":"Anna"}"#;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LookupContactsArgs {
    #[schemars(description = "Part of the person's name or email address, 2 to 100 characters.")]
    pub name: String,
}

pub struct LookupContactsTool;

impl<R: Runtime> Tool<R> for LookupContactsTool {
    fn name(&self) -> &'static str {
        LOOKUP_CONTACTS_NAME
    }

    fn description(&self) -> &'static str {
        "Find known contacts by part of their name or email address."
    }

    fn parameters_schema(&self) -> Value {
        tool_schema::<LookupContactsArgs>()
    }

    fn parse(&self, raw_arguments: &str) -> Result<CanonicalInput, String> {
        let mut parsed: LookupContactsArgs =
            parse_json_args(LOOKUP_CONTACTS_NAME, raw_arguments, EXAMPLE)?;
        parsed.name = parsed.name.trim().to_owned();
        let len = parsed.name.chars().count();
        if len < MIN_NAME_CHARS {
            return Err(invalid_arguments_error(
                LOOKUP_CONTACTS_NAME,
                "name must be at least 2 characters",
                EXAMPLE,
            ));
        }
        if len > MAX_NAME_CHARS {
            return Err(invalid_arguments_error(
                LOOKUP_CONTACTS_NAME,
                "name must be at most 100 characters",
                EXAMPLE,
            ));
        }
        CanonicalInput::from_serializable(&parsed)
    }

    fn display_target(
        &self,
        input: &CanonicalInput,
        _context: &ToolContext<R>,
    ) -> Option<String> {
        input
            .json
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }

    fn execute<'a>(
        &'a self,
        context: &'a ToolContext<R>,
        input: &'a CanonicalInput,
    ) -> ToolFuture<'a> {
        Box::pin(async move { execute_lookup_contacts(context, input).await })
    }
}

async fn execute_lookup_contacts<R: Runtime>(
    context: &ToolContext<R>,
    input: &CanonicalInput,
) -> ToolOutcome {
    let args: LookupContactsArgs =
        match decode_canonical_input(LOOKUP_CONTACTS_NAME, input, EXAMPLE) {
            Ok(value) => value,
            Err(failure) => return ToolOutcome::failed(failure, None),
        };
    let account_id = context.account_id.clone();
    let fragment = args.name.clone();
    let loaded = context
        .storage
        .run(move |connection| contacts::lookup_by_name(connection, &account_id, &fragment))
        .await;
    match loaded {
        Ok(rows) => render_contacts(args.name, rows),
        Err(error) => ToolOutcome::failed(ToolFailure::storage(error), Some(args.name)),
    }
}

fn render_contacts(name: String, found: Vec<contacts::Contact>) -> ToolOutcome {
    if found.is_empty() {
        return ToolOutcome::done(
            format!("No contacts matched \"{name}\". Search with from:{name} instead."),
            ToolDisplay {
                target: Some(name),
                count: Some(0),
                preview: Vec::new(),
                more_count: 0,
                references: DisplayedReferences::default(),
                error: None,
                catalogue: None,
            },
        );
    }
    let mut lines = vec![format!("Contacts matching \"{name}\" ({}):", found.len())];
    let mut preview_rows = Vec::with_capacity(found.len());
    for contact in &found {
        let formatted = format_contact(contact);
        lines.push(format!("- {formatted}"));
        preview_rows.push(formatted);
    }
    let (preview, more_count) = rows_preview(&preview_rows, found.len());
    ToolOutcome::done(
        lines.join("\n"),
        ToolDisplay {
            target: Some(name),
            count: Some(found.len()),
            preview: preview,
            more_count: more_count,
            references: DisplayedReferences::default(),
            error: None,
            catalogue: None,
        },
    )
}

fn format_contact(contact: &contacts::Contact) -> String {
    match contact
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{name} <{}>", contact.address),
        None => contact.address.clone(),
    }
}
