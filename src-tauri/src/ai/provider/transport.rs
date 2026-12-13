use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use async_openai::{
    error::{ApiError, ApiErrorResponse, OpenAIError},
    middleware::HttpRequestFactory,
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use reqwest::{header::AUTHORIZATION, Response, StatusCode};
use tower::Service;

const STREAM_REQUEST_MARKER: &[u8] = b"\"stream\":true";
const TRUNCATION_SENTINEL_FRAME: &[u8] = b"\n\ndata: {\"streamEndedWithoutDoneMarker\":true}\n\n";
const PREVIEW_EDGE: usize = 4096;

#[derive(Clone)]
pub(super) struct StatusPreservingTransport {
    pub(super) client: reqwest::Client,
    pub(super) authorized: bool,
}

impl Service<HttpRequestFactory> for StatusPreservingTransport {
    type Response = Response;
    type Error = OpenAIError;
    type Future = Pin<Box<dyn Future<Output = Result<Response, OpenAIError>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, factory: HttpRequestFactory) -> Self::Future {
        Box::pin(forward_preserving_status(
            self.client.clone(),
            self.authorized,
            factory,
        ))
    }
}

async fn forward_preserving_status(
    client: reqwest::Client,
    authorized: bool,
    factory: HttpRequestFactory,
) -> Result<Response, OpenAIError> {
    let mut request = factory.build().await?;
    if !authorized {
        request.headers_mut().remove(AUTHORIZATION);
    }
    let streaming = asks_for_a_stream(&request);
    let route = format!("{} {}", request.method(), request.url());
    tracing::debug!(
        target: "ai",
        "request {route} {}",
        preview(request.body().and_then(reqwest::Body::as_bytes).unwrap_or_default())
    );
    let response = client.execute(request).await.map_err(|error| {
        tracing::debug!(target: "ai", "request {route} failed: {error}");
        OpenAIError::Reqwest(error)
    })?;
    let status = response.status();
    let parts = parts_of(&response);
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        tracing::debug!(target: "ai", "response {route} {status} {}", preview(body.as_bytes()));
        return Err(status_error(status, body));
    }
    if streaming {
        tracing::debug!(target: "ai", "response {route} {status} streaming");
        return Ok(rebuilt(
            parts,
            reqwest::Body::wrap_stream(with_trailing_sentinel(response.bytes_stream(), route)),
        ));
    }
    let body = response.bytes().await.map_err(OpenAIError::Reqwest)?;
    tracing::debug!(target: "ai", "response {route} {status} {}", preview(&body));
    Ok(rebuilt(parts, reqwest::Body::from(body)))
}

fn preview(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let Some((head, _)) = text.char_indices().nth(PREVIEW_EDGE) else {
        return text.into_owned();
    };
    let tail = text
        .char_indices()
        .nth_back(PREVIEW_EDGE)
        .map_or(head, |(at, _)| at.max(head));
    format!(
        "{}… [{} bytes elided] …{}",
        &text[..head],
        text[head..tail].len(),
        &text[tail..]
    )
}

fn asks_for_a_stream(request: &reqwest::Request) -> bool {
    request
        .body()
        .and_then(reqwest::Body::as_bytes)
        .is_some_and(|body| {
            body.windows(STREAM_REQUEST_MARKER.len())
                .any(|window| window == STREAM_REQUEST_MARKER)
        })
}

fn status_error(status: StatusCode, body: String) -> OpenAIError {
    OpenAIError::ApiError(ApiErrorResponse {
        status_code: status,
        api_error: ApiError {
            message: body,
            r#type: None,
            param: None,
            code: None,
        },
    })
}

fn parts_of(response: &Response) -> http::response::Parts {
    let (mut parts, ()) = http::Response::new(()).into_parts();
    parts.status = response.status();
    parts.version = response.version();
    parts.headers = response.headers().clone();
    parts
}

fn rebuilt(parts: http::response::Parts, body: reqwest::Body) -> Response {
    http::Response::from_parts(parts, body).into()
}

fn with_trailing_sentinel(
    stream: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    route: String,
) -> impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static {
    futures_util::stream::unfold(Some(Box::pin(stream)), move |state| {
        next_stream_frame(state, route.clone())
    })
}

async fn next_stream_frame<ByteStream>(
    state: Option<Pin<Box<ByteStream>>>,
    route: String,
) -> Option<(reqwest::Result<Bytes>, Option<Pin<Box<ByteStream>>>)>
where
    ByteStream: Stream<Item = reqwest::Result<Bytes>> + Send,
{
    let mut stream = state?;
    let Some(item) = stream.next().await else {
        return Some((Ok(Bytes::from_static(TRUNCATION_SENTINEL_FRAME)), None));
    };
    log_stream_item(&route, &item);
    Some((item, Some(stream)))
}

fn log_stream_item(route: &str, item: &reqwest::Result<Bytes>) {
    match item {
        Ok(bytes) => tracing::debug!(target: "ai", "stream {route} {}", preview(bytes)),
        Err(error) => tracing::debug!(target: "ai", "stream {route} failed: {error}"),
    }
}
