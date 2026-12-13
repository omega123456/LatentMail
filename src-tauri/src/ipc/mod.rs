pub mod command;

pub use command::{AccountIdRequest, AccountMessageRequest, AppServices, CommandPayload};

use crate::queue::{QueueEngine, QueueSummary};
use tauri::{AppHandle, Emitter, Runtime, Url};
#[cfg(not(feature = "test-utils"))]
use tauri_plugin_opener::OpenerExt;

#[derive(serde::Serialize)]
pub struct HealthCheck {
    status: &'static str,
}

pub fn health_response() -> HealthCheck {
    HealthCheck { status: "ok" }
}

fn open_validated_url<R: Runtime>(app: AppHandle<R>, url: &str) -> Result<(), String> {
    let url = validate_external_url(url)?;
    open_url(app, url)
}

fn log_frontend_message(level: FrontendLogLevel, message: &str) {
    match level {
        FrontendLogLevel::Debug => tracing::debug!(target: "frontend", "{message}"),
        FrontendLogLevel::Info => tracing::info!(target: "frontend", "{message}"),
        FrontendLogLevel::Warn => tracing::warn!(target: "frontend", "{message}"),
        FrontendLogLevel::Error => tracing::error!(target: "frontend", "{message}"),
    }
}

fn apply_queue_pause_state<R: Runtime>(
    app: &AppHandle<R>,
    queue: &QueueEngine,
    paused: bool,
) -> Result<QueueSummary, String> {
    if paused {
        queue.pause();
    }
    if !paused {
        queue.resume();
    }
    let summary = queue.summary();
    app.emit(crate::events::QUEUE_SUMMARY, &summary)
        .map_err(|error| error.to_string())?;
    Ok(summary)
}

#[tauri::command]
pub fn health_check() -> HealthCheck {
    health_response()
}

#[tauri::command]
pub fn open_external_url<R: Runtime>(app: AppHandle<R>, url: String) -> Result<(), String> {
    open_validated_url(app, &url)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrontendLogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[tauri::command]
pub fn write_frontend_log(level: FrontendLogLevel, message: String) {
    log_frontend_message(level, &message);
}

#[tauri::command]
pub fn pause_queue<R: Runtime>(services: AppServices<'_, R>) -> Result<QueueSummary, String> {
    apply_queue_pause_state(services.app(), services.queue()?.inner(), true)
}

#[tauri::command]
pub fn resume_queue<R: Runtime>(services: AppServices<'_, R>) -> Result<QueueSummary, String> {
    apply_queue_pause_state(services.app(), services.queue()?.inner(), false)
}

#[tauri::command]
pub fn read_queue_summary<R: Runtime>(
    services: AppServices<'_, R>,
) -> Result<QueueSummary, String> {
    Ok(services.queue()?.summary())
}

#[cfg(not(feature = "test-utils"))]
fn open_url<R: Runtime>(app: AppHandle<R>, url: Url) -> Result<(), String> {
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|error| error.to_string())
}

#[cfg(feature = "test-utils")]
fn open_url<R: Runtime>(_app: AppHandle<R>, _url: Url) -> Result<(), String> {
    Err("System-browser access is disabled in tests".to_owned())
}

pub fn validate_external_url(url: &str) -> Result<Url, String> {
    let url = Url::parse(url).map_err(|_| "URL must be absolute".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Only HTTP(S) URLs may be opened".to_owned());
    }

    Ok(url)
}

macro_rules! app_invoke_handler {
    () => {
        tauri::generate_handler![
            health_check,
            open_external_url,
            write_frontend_log,
            pause_queue,
            resume_queue,
            read_queue_summary,
            crate::auth::list_accounts,
            crate::auth::begin_sign_in,
            crate::auth::begin_reauthentication,
            crate::auth::remove_account,
            crate::ai::commands::read_ai_configs,
            crate::ai::commands::set_ai_enabled,
            crate::ai::commands::set_ai_base_url,
            crate::ai::commands::set_ai_api_key,
            crate::ai::commands::clear_ai_api_key,
            crate::ai::commands::clear_ai_embedding_endpoint,
            crate::ai::commands::test_ai_connection,
            crate::ai::commands::list_ai_models,
            crate::ai::commands::select_ai_chat_model,
            crate::ai::commands::select_ai_embedding_model,
            crate::ai::commands::set_ai_thinking,
            crate::ai::commands::set_ai_thinking_budget,
            crate::ai::commands::set_ai_context_window,
            crate::ai::commands::read_ai_index_status,
            crate::ai::commands::start_ai_index,
            crate::ai::commands::cancel_ai_index,
            crate::ai::commands::rebuild_ai_index,
            crate::ai::commands::start_ai_chat,
            crate::ai::commands::cancel_ai_chat,
            crate::settings::read_settings,
            crate::settings::write_setting,
            crate::logging::read_log_entries,
            crate::sync::commands::list_labels,
            crate::sync::commands::lookup_contacts,
            crate::sync::commands::reply_context,
            crate::sync::commands::stage_attachment_from_path,
            crate::sync::commands::stage_attachment_from_bytes,
            crate::sync::commands::release_staged_attachment,
            crate::sync::commands::save_compose_draft,
            crate::sync::commands::send_compose_draft,
            crate::sync::commands::discard_compose_draft,
            crate::sync::commands::hydrate_compose_draft,
            crate::sync::commands::list_threads,
            crate::sync::commands::load_conversation,
            crate::sync::commands::load_message_body,
            crate::sync::commands::fetch_message_body,
            crate::sync::commands::trigger_sync,
            crate::sync::commands::read_sync_status,
            crate::sync::commands::star_thread,
            crate::sync::commands::unstar_thread,
            crate::sync::commands::mark_thread_read,
            crate::sync::commands::mark_thread_unread,
            crate::sync::commands::mutate_threads,
            crate::sync::commands::mutate_messages,
            crate::sync::triage::delete_threads,
            crate::sync::triage::move_threads,
            crate::sync::triage::delete_messages,
            crate::sync::triage::move_messages,
            crate::search::search_threads,
            crate::search::search_total,
            crate::search::parse_search_query,
            crate::sync::commands::delete_draft,
            crate::sync::commands::create_label,
            crate::sync::commands::rename_label,
            crate::sync::commands::recolor_label,
            crate::sync::commands::delete_label,
            crate::sync::commands::read_traversal_status,
            crate::avatars::read_sender_avatar,
            crate::avatars::read_account_avatar,
            crate::queue::commands::read_queue_operations,
            crate::queue::commands::cancel_queue_operation,
            crate::queue::commands::retry_queue_operation,
            crate::queue::commands::retry_failed_operations,
            crate::queue::commands::clear_queue_history,
            crate::queue::commands::set_queue_paused,
            crate::attachments::commands::ensure_attachment_cached,
            crate::attachments::commands::read_attachment_bytes,
            crate::attachments::commands::read_attachment_text,
            crate::attachments::commands::save_attachment_to_path,
            crate::attachments::commands::stage_attachment_into_draft,
            crate::message_export::commands::read_message_source,
            crate::message_export::commands::save_message_source_to_path,
            crate::message_export::commands::save_message_html_to_path,
            crate::updater::check_for_update,
            crate::updater::install_update
        ]
    };
}

pub fn register<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(app_invoke_handler!())
}
