use crate::support::{account, app};
use latentmail_lib::ai::{
    credentials, index, AiEndpoint, AiService, ApiKeyUpdate, BaseUrlUpdate, EmbeddingModelUpdate,
    EnabledUpdate, EndpointTarget,
};
use latentmail_lib::storage::{AccountRepository, Storage};
use wiremock::{
    matchers::{header, method, path},
    Mock, MockServer, ResponseTemplate,
};

const ACCOUNT_ID: &str = "embedding-endpoint";
const SHARED_KEY: &str = "shared-key";
const EMBEDDING_KEY: &str = "embedding-key";
const AUTHORIZATION: &str = "authorization";

struct Fixture {
    app: tauri::App<tauri::test::MockRuntime>,
    service: AiService,
    _directory: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("mail.sqlite")).unwrap();
    AccountRepository::upsert(
        &storage.connection().unwrap(),
        &account(ACCOUNT_ID, "embedding@example.com", "Embedding"),
    )
    .unwrap();
    credentials::clear_all(ACCOUNT_ID).unwrap();
    Fixture {
        app: app(),
        service: AiService::new(storage),
        _directory: directory,
    }
}

fn target(endpoint: AiEndpoint) -> EndpointTarget {
    EndpointTarget {
        account_id: ACCOUNT_ID.into(),
        endpoint: endpoint,
    }
}

async fn save_endpoint(fixture: &Fixture, endpoint: AiEndpoint, base_url: String) {
    fixture
        .service
        .set_base_url(
            fixture.app.handle(),
            BaseUrlUpdate {
                target: target(endpoint),
                base_url: base_url,
            },
        )
        .await
        .unwrap();
}

async fn save_key(fixture: &Fixture, endpoint: AiEndpoint, api_key: &str) {
    fixture
        .service
        .set_api_key(
            fixture.app.handle(),
            ApiKeyUpdate {
                target: target(endpoint),
                api_key: api_key.into(),
            },
        )
        .await
        .unwrap();
}

async fn provider_server(model_ids: &[&str]) -> MockServer {
    let server = MockServer::start().await;
    let models: Vec<_> = model_ids
        .iter()
        .map(|id| serde_json::json!({ "id": id }))
        .collect();
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "data": models })),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{ "embedding": [1.0, 2.0] }]
        })))
        .mount(&server)
        .await;
    server
}

fn api_root(server: &MockServer) -> String {
    format!("{}/v1", server.uri())
}

async fn embed_once(fixture: &Fixture) {
    fixture
        .service
        .embedding_provider(ACCOUNT_ID)
        .await
        .unwrap()
        .embed("embed", vec!["probe".into()])
        .await
        .unwrap();
}

async fn embedding_request_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/v1/embeddings")
        .count()
}

async fn last_authorization(server: &MockServer) -> Option<String> {
    let requests = server.received_requests().await.unwrap();
    let last = requests.last().unwrap();
    last.headers
        .get(AUTHORIZATION)
        .map(|value| value.to_str().unwrap().to_owned())
}

#[tokio::test]
async fn without_an_override_embeddings_use_the_shared_endpoint_and_key() {
    let fixture = fixture();
    let shared = provider_server(&["chat", "embed"]).await;
    save_endpoint(&fixture, AiEndpoint::Shared, api_root(&shared)).await;
    save_key(&fixture, AiEndpoint::Shared, SHARED_KEY).await;

    embed_once(&fixture).await;

    assert_eq!(embedding_request_count(&shared).await, 1);
    assert_eq!(
        last_authorization(&shared).await,
        Some(format!("Bearer {SHARED_KEY}"))
    );
    assert_eq!(
        fixture
            .service
            .list_models(&target(AiEndpoint::Embedding))
            .await
            .unwrap_err(),
        "Save an embedding endpoint first"
    );
}

#[tokio::test]
async fn an_override_routes_embeddings_and_its_own_key_away_from_the_shared_endpoint() {
    let fixture = fixture();
    let shared = provider_server(&["chat", "other"]).await;
    let embedding = provider_server(&["embed"]).await;
    Mock::given(method("POST"))
        .and(path("/v1/embeddings"))
        .and(header(
            AUTHORIZATION,
            format!("Bearer {SHARED_KEY}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&embedding)
        .await;
    save_endpoint(&fixture, AiEndpoint::Shared, api_root(&shared)).await;
    save_key(&fixture, AiEndpoint::Shared, SHARED_KEY).await;
    save_endpoint(&fixture, AiEndpoint::Embedding, api_root(&embedding)).await;
    save_key(&fixture, AiEndpoint::Embedding, EMBEDDING_KEY).await;

    embed_once(&fixture).await;

    assert_eq!(embedding_request_count(&shared).await, 0);
    assert_eq!(embedding_request_count(&embedding).await, 1);
    assert_eq!(
        last_authorization(&embedding).await,
        Some(format!("Bearer {EMBEDDING_KEY}"))
    );
    let shared_models = fixture
        .service
        .list_models(&target(AiEndpoint::Shared))
        .await
        .unwrap();
    let embedding_models = fixture
        .service
        .test_connection(&target(AiEndpoint::Embedding))
        .await
        .unwrap();
    assert_eq!(shared_models.len(), 2);
    assert_eq!(embedding_models, 1);
}

#[tokio::test]
async fn an_override_without_its_own_key_never_sends_the_shared_key() {
    let fixture = fixture();
    let shared = provider_server(&["chat"]).await;
    let embedding = provider_server(&["embed"]).await;
    save_endpoint(&fixture, AiEndpoint::Shared, api_root(&shared)).await;
    save_key(&fixture, AiEndpoint::Shared, SHARED_KEY).await;
    save_endpoint(&fixture, AiEndpoint::Embedding, api_root(&embedding)).await;

    embed_once(&fixture).await;

    let authorization = last_authorization(&embedding).await.unwrap_or_default();
    assert!(!authorization.contains(SHARED_KEY));
}

#[tokio::test]
async fn the_config_reports_the_override_and_clearing_it_removes_url_and_key() {
    let fixture = fixture();
    let shared = provider_server(&["chat"]).await;
    let embedding = provider_server(&["embed"]).await;
    save_endpoint(&fixture, AiEndpoint::Shared, api_root(&shared)).await;
    save_endpoint(&fixture, AiEndpoint::Embedding, api_root(&embedding)).await;
    save_key(&fixture, AiEndpoint::Embedding, EMBEDDING_KEY).await;

    let configured = fixture.service.configs().await.unwrap().remove(0);
    assert_eq!(
        configured.embedding_base_url.as_deref(),
        Some(format!("{}/", api_root(&embedding)).as_str())
    );
    assert!(configured.has_embedding_api_key);
    assert!(!configured.has_api_key);

    fixture
        .service
        .clear_embedding_endpoint(fixture.app.handle(), ACCOUNT_ID)
        .await
        .unwrap();

    let cleared = fixture.service.configs().await.unwrap().remove(0);
    assert_eq!(cleared.embedding_base_url, None);
    assert!(!cleared.has_embedding_api_key);
    embed_once(&fixture).await;
    assert_eq!(embedding_request_count(&shared).await, 1);
    assert_eq!(embedding_request_count(&embedding).await, 0);
}

#[tokio::test]
async fn clearing_one_endpoint_key_keeps_the_other() {
    let fixture = fixture();
    save_key(&fixture, AiEndpoint::Shared, SHARED_KEY).await;
    save_key(&fixture, AiEndpoint::Embedding, EMBEDDING_KEY).await;

    fixture
        .service
        .clear_api_key(fixture.app.handle(), target(AiEndpoint::Embedding))
        .await
        .unwrap();

    assert_eq!(
        credentials::load(AiEndpoint::Shared, ACCOUNT_ID).unwrap(),
        Some(SHARED_KEY.into())
    );
    assert_eq!(
        credentials::load(AiEndpoint::Embedding, ACCOUNT_ID).unwrap(),
        None
    );
}

#[tokio::test]
async fn clearing_the_override_of_a_missing_account_is_rejected() {
    let fixture = fixture();

    assert_eq!(
        fixture
            .service
            .clear_embedding_endpoint(fixture.app.handle(), "missing")
            .await
            .unwrap_err(),
        "Account does not exist"
    );
}

#[tokio::test]
async fn the_index_is_ready_with_only_an_embedding_override_and_no_shared_root() {
    let fixture = fixture();
    let embedding = provider_server(&["embed"]).await;
    fixture
        .service
        .set_enabled(
            fixture.app.handle(),
            EnabledUpdate {
                account_id: ACCOUNT_ID.into(),
                enabled: true,
            },
        )
        .await
        .unwrap();
    fixture
        .service
        .set_embedding_model(
            fixture.app.handle(),
            EmbeddingModelUpdate {
                account_id: ACCOUNT_ID.into(),
                model: "embed".into(),
                dimensions: 2,
            },
        )
        .await
        .unwrap();
    assert!(!fixture.service.index_ready(ACCOUNT_ID).await.unwrap());

    save_endpoint(&fixture, AiEndpoint::Embedding, api_root(&embedding)).await;

    assert!(fixture.service.index_ready(ACCOUNT_ID).await.unwrap());
    assert_eq!(
        fixture.service.chat_provider(ACCOUNT_ID).await.err(),
        Some("Save an API root first".to_owned())
    );
}

#[tokio::test]
async fn removing_the_account_clears_both_endpoint_keys() {
    let fixture = fixture();
    save_key(&fixture, AiEndpoint::Shared, SHARED_KEY).await;
    save_key(&fixture, AiEndpoint::Embedding, EMBEDDING_KEY).await;

    index::cleanup(&fixture.service, ACCOUNT_ID.into())
        .await
        .unwrap();

    assert_eq!(
        credentials::load(AiEndpoint::Shared, ACCOUNT_ID).unwrap(),
        None
    );
    assert_eq!(
        credentials::load(AiEndpoint::Embedding, ACCOUNT_ID).unwrap(),
        None
    );
}
