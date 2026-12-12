use crate::auth::{API_BASE, MicrosoftStoreAuth};
use crate::client::MicrosoftStoreClient;
use anyhow::{Context as _, Result};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct MicrosoftStoreContext {
    pub api_base: String,
    pub auth: MicrosoftStoreAuth,
    pub http: reqwest::Client,
    /// Unauthenticated HTTP client for Azure Blob Storage SAS uploads and image
    /// downloads (sending an `Authorization: Bearer` header to an Azure SAS URL
    /// is rejected by Azure Storage).
    pub blob_http: reqwest::Client,
    pub client: MicrosoftStoreClient,
}

impl MicrosoftStoreContext {
    pub async fn from_env() -> Result<Self> {
        Self::new(MicrosoftStoreAuth::from_env()?).await
    }

    pub async fn new(auth: MicrosoftStoreAuth) -> Result<Self> {
        Self::new_with_base(auth, API_BASE).await
    }

    pub async fn new_with_base(
        auth: MicrosoftStoreAuth,
        api_base: impl Into<String>,
    ) -> Result<Self> {
        let api_base = api_base.into().trim_end_matches('/').to_string();
        let blob_http = reqwest::ClientBuilder::new()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .context("failed to build Microsoft Store blob HTTP client")?;
        let access_token = auth.access_token_with_client(&blob_http).await?;

        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access_token}"))
                .context("failed to build Microsoft Store Authorization header")?,
        );
        let http = reqwest::ClientBuilder::new()
            .connect_timeout(CONNECT_TIMEOUT)
            .default_headers(headers)
            .build()
            .context("failed to build Microsoft Store API HTTP client")?;
        let client = MicrosoftStoreClient::new(api_base.clone(), http.clone());
        Ok(Self {
            api_base,
            auth,
            http,
            blob_http,
            client,
        })
    }

    pub fn api_url(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path)
    }
}
