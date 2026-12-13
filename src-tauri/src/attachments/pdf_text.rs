use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    thread,
    time::Duration,
};

use thiserror::Error;
use tokio::sync::oneshot;

use crate::ai::tools::truncate_chars;

pub const MAX_PDF_INPUT_BYTES: usize = 20 * 1024 * 1024;
pub const DEFAULT_PDF_TIMEOUT: Duration = Duration::from_secs(15);
pub const PDF_OUTPUT_CAP_MULTIPLIER: usize = 20;
const PDF_WORKER_STACK_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PdfExtractOptions {
    pub timeout: Duration,
    pub max_chars: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PdfTextError {
    #[error("no extractable text (it may be a scanned image)")]
    NoExtractableText,
    #[error("could not extract text")]
    Failed,
}

pub async fn extract_text(
    bytes: Vec<u8>,
    options: PdfExtractOptions,
) -> Result<String, PdfTextError> {
    extract_with_runner(bytes, options, extract_pdf_bytes).await
}

pub async fn extract_with_runner<F>(
    bytes: Vec<u8>,
    options: PdfExtractOptions,
    runner: F,
) -> Result<String, PdfTextError>
where
    F: FnOnce(&[u8]) -> Result<String, String> + Send + 'static,
{
    if bytes.is_empty() || bytes.len() > MAX_PDF_INPUT_BYTES {
        return Err(PdfTextError::Failed);
    }
    let (sender, receiver) = oneshot::channel();
    let max_chars = options.max_chars;
    let spawn = thread::Builder::new()
        .name("pdf-extract".to_owned())
        .stack_size(PDF_WORKER_STACK_BYTES)
        .spawn(move || {
            let outcome = match catch_unwind(AssertUnwindSafe(|| runner(&bytes))) {
                Ok(Ok(text)) => finalize_text(&text, max_chars),
                Ok(Err(_)) | Err(_) => Err(PdfTextError::Failed),
            };
            let _ = sender.send(outcome);
        });
    if spawn.is_err() {
        return Err(PdfTextError::Failed);
    }
    match tokio::time::timeout(options.timeout, receiver).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) | Err(_) => Err(PdfTextError::Failed),
    }
}

fn extract_pdf_bytes(bytes: &[u8]) -> Result<String, String> {
    pdf_extract::extract_text_from_mem(bytes).map_err(|error| error.to_string())
}

fn finalize_text(raw: &str, max_chars: usize) -> Result<String, PdfTextError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PdfTextError::NoExtractableText);
    }
    Ok(truncate_chars(trimmed, max_chars))
}
