use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use latentmail_lib::attachments::pdf_text::{
    extract_text, extract_with_runner, PdfExtractOptions, PdfTextError, DEFAULT_PDF_TIMEOUT,
    MAX_PDF_INPUT_BYTES,
};

const SINGLE_PAGE_PDF: &[u8] = include_bytes!("../fixtures/pdf/single-page-text.pdf");
const MULTI_PAGE_PDF: &[u8] = include_bytes!("../fixtures/pdf/multi-page-text.pdf");
const IMAGE_ONLY_PDF: &[u8] = include_bytes!("../fixtures/pdf/image-only.pdf");
const TRUNCATED_PDF: &[u8] = include_bytes!("../fixtures/pdf/truncated.pdf");

fn default_options() -> PdfExtractOptions {
    PdfExtractOptions {
        timeout: DEFAULT_PDF_TIMEOUT,
        max_chars: 10_000,
    }
}

#[tokio::test]
async fn pdf_fixtures_extract_single_page_multi_page_image_only_and_truncated_outcomes() {
    let single = extract_text(SINGLE_PAGE_PDF.to_vec(), default_options())
        .await
        .expect("single-page text fixture must extract");
    assert!(
        single.contains("Northgrid electricity bill total 112.40 GBP"),
        "unexpected single-page text: {single:?}"
    );

    let multi = extract_text(MULTI_PAGE_PDF.to_vec(), default_options())
        .await
        .expect("multi-page text fixture must extract");
    let first_pos = multi
        .find("First page invoice summary")
        .expect("page 1 sentence missing");
    let second_pos = multi
        .find("Second page payment schedule")
        .expect("page 2 sentence missing");
    assert!(first_pos < second_pos, "pages must stay in order");

    let image_only = extract_text(IMAGE_ONLY_PDF.to_vec(), default_options())
        .await
        .unwrap_err();
    assert_eq!(image_only, PdfTextError::NoExtractableText);
    assert_eq!(
        image_only.to_string(),
        "no extractable text (it may be a scanned image)"
    );

    let truncated = extract_text(TRUNCATED_PDF.to_vec(), default_options())
        .await
        .unwrap_err();
    assert_eq!(truncated, PdfTextError::Failed);
    assert_eq!(truncated.to_string(), "could not extract text");

    let empty = extract_text(Vec::new(), default_options())
        .await
        .unwrap_err();
    assert_eq!(empty, PdfTextError::Failed);
}

#[tokio::test]
async fn pdf_isolation_enforces_input_cap_output_cap_panic_guard_and_timeout() {
    let called = Arc::new(AtomicBool::new(false));
    let called_clone = Arc::clone(&called);
    let oversized = vec![b'x'; MAX_PDF_INPUT_BYTES + 1];
    let oversized_result = extract_with_runner(oversized, default_options(), move |_| {
        called_clone.store(true, Ordering::SeqCst);
        Ok("should not run".to_owned())
    })
    .await;
    assert_eq!(oversized_result, Err(PdfTextError::Failed));
    assert!(
        !called.load(Ordering::SeqCst),
        "oversize PDF must be rejected without invoking extractor"
    );

    let capped = extract_with_runner(
        b"%PDF-stub".to_vec(),
        PdfExtractOptions {
            timeout: DEFAULT_PDF_TIMEOUT,
            max_chars: 12,
        },
        |_| Ok("  héllo wörld beyond limit  ".to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(capped.chars().count(), 12);
    assert_eq!(capped, "héllo wörld ");

    let whitespace_only = extract_with_runner(
        b"%PDF-stub".to_vec(),
        PdfExtractOptions {
            timeout: DEFAULT_PDF_TIMEOUT,
            max_chars: 100,
        },
        |_| Ok("  \n\t  ".to_owned()),
    )
    .await;
    assert_eq!(whitespace_only, Err(PdfTextError::NoExtractableText));

    let panicked = extract_with_runner(
        b"%PDF-stub".to_vec(),
        PdfExtractOptions {
            timeout: DEFAULT_PDF_TIMEOUT,
            max_chars: 100,
        },
        |_| panic!("simulated lopdf stack panic"),
    )
    .await;
    assert_eq!(panicked, Err(PdfTextError::Failed));

    let timed_out = extract_with_runner(
        b"%PDF-stub".to_vec(),
        PdfExtractOptions {
            timeout: Duration::from_millis(30),
            max_chars: 100,
        },
        |_| {
            std::thread::sleep(Duration::from_millis(250));
            Ok("late text".to_owned())
        },
    )
    .await;
    assert_eq!(timed_out, Err(PdfTextError::Failed));
}
