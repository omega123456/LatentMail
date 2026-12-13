use serde::Deserialize;

use super::{credentials, provider::Provider};
use crate::storage::AccountAiConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiEndpoint {
    Shared,
    Embedding,
}

impl AiEndpoint {
    pub fn serving_embeddings(config: &AccountAiConfig) -> Self {
        if config.embedding_base_url.is_some() {
            return Self::Embedding;
        }
        Self::Shared
    }

    pub fn configured_root(self, config: &AccountAiConfig) -> Option<&str> {
        match self {
            Self::Shared => config.base_url.as_deref(),
            Self::Embedding => config.embedding_base_url.as_deref(),
        }
    }

    pub fn missing_root_message(self) -> &'static str {
        match self {
            Self::Shared => "Save an API root first",
            Self::Embedding => "Save an embedding endpoint first",
        }
    }

    pub fn provider(self, config: &AccountAiConfig) -> Result<Provider, String> {
        let root = self
            .configured_root(config)
            .ok_or_else(|| self.missing_root_message().to_owned())?;
        Provider::new(root, credentials::load(self, &config.account_id)?)
    }
}
