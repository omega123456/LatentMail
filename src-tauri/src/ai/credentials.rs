use super::endpoint::AiEndpoint;
use crate::keychain::Keychain;

#[cfg(not(debug_assertions))]
const SHARED_KEYCHAIN_SERVICE: &str = "com.latentmail.ai-api-key";
#[cfg(debug_assertions)]
const SHARED_KEYCHAIN_SERVICE: &str = "com.latentmail.desktop.dev.ai-api-key";

#[cfg(not(debug_assertions))]
const EMBEDDING_KEYCHAIN_SERVICE: &str = "com.latentmail.ai-embedding-api-key";
#[cfg(debug_assertions)]
const EMBEDDING_KEYCHAIN_SERVICE: &str = "com.latentmail.desktop.dev.ai-embedding-api-key";

static SHARED_API_KEYS: Keychain = Keychain::new(SHARED_KEYCHAIN_SERVICE);
static EMBEDDING_API_KEYS: Keychain = Keychain::new(EMBEDDING_KEYCHAIN_SERVICE);

fn api_keys(endpoint: AiEndpoint) -> &'static Keychain {
    match endpoint {
        AiEndpoint::Shared => &SHARED_API_KEYS,
        AiEndpoint::Embedding => &EMBEDDING_API_KEYS,
    }
}

pub fn save(endpoint: AiEndpoint, account_id: &str, api_key: &str) -> Result<(), String> {
    api_keys(endpoint).save(account_id, api_key)
}

pub fn load(endpoint: AiEndpoint, account_id: &str) -> Result<Option<String>, String> {
    api_keys(endpoint).load(account_id)
}

pub fn clear(endpoint: AiEndpoint, account_id: &str) -> Result<(), String> {
    api_keys(endpoint).clear(account_id)
}

pub fn clear_all(account_id: &str) -> Result<(), String> {
    clear(AiEndpoint::Shared, account_id)?;
    clear(AiEndpoint::Embedding, account_id)
}
