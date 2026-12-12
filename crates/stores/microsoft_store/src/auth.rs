use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use std::fs;

pub const TENANT_ID_ENV: &str = "MICROSOFT_STORE_TENANT_ID";
pub const CLIENT_ID_ENV: &str = "MICROSOFT_STORE_CLIENT_ID";
pub const CLIENT_SECRET_ENV: &str = "MICROSOFT_STORE_CLIENT_SECRET";
pub const CREDENTIALS_ENV: &str = "MICROSOFT_STORE_CREDENTIALS";

pub const API_BASE: &str = "https://manage.devcenter.microsoft.com";
pub const DEFAULT_RESOURCE: &str = "https://manage.devcenter.microsoft.com";
pub const PARTNER_CENTER_PRODUCTS_URL: &str = "https://partner.microsoft.com/dashboard/products";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MicrosoftStoreCredentials {
    #[serde(alias = "tenantId")]
    pub tenant_id: String,
    #[serde(alias = "clientId")]
    pub client_id: String,
    #[serde(alias = "clientSecret")]
    pub client_secret: String,
    #[serde(default, alias = "tokenEndpoint")]
    pub token_endpoint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MicrosoftStoreAuth {
    pub credentials: MicrosoftStoreCredentials,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
}

impl MicrosoftStoreAuth {
    pub fn new(credentials: MicrosoftStoreCredentials) -> Result<Self> {
        validate_credentials(&credentials)?;
        Ok(Self { credentials })
    }

    pub fn from_env() -> Result<Self> {
        if let Some(raw) = non_empty_env(CREDENTIALS_ENV) {
            let credentials = parse_credentials(&raw)?;
            return Self::new(credentials);
        }

        let tenant_id = required_env(TENANT_ID_ENV)?;
        let client_id = required_env(CLIENT_ID_ENV)?;
        let client_secret = required_env(CLIENT_SECRET_ENV)?;
        Self::new(MicrosoftStoreCredentials {
            tenant_id,
            client_id,
            client_secret,
            token_endpoint: None,
        })
    }

    pub fn auth_type(&self) -> &'static str {
        "client_credentials"
    }

    pub fn token_url(&self) -> String {
        if let Some(endpoint) = self
            .credentials
            .token_endpoint
            .as_deref()
            .filter(|v| !v.trim().is_empty())
        {
            return endpoint.to_string();
        }
        format!(
            "https://login.microsoftonline.com/{}/oauth2/token",
            self.credentials.tenant_id
        )
    }

    pub async fn access_token(&self) -> Result<String> {
        let client = reqwest::Client::new();
        self.access_token_with_client(&client).await
    }

    pub async fn access_token_with_client(&self, client: &reqwest::Client) -> Result<String> {
        let url = self.token_url();
        let response = client
            .post(&url)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.credentials.client_id.as_str()),
                ("client_secret", self.credentials.client_secret.as_str()),
                ("resource", DEFAULT_RESOURCE),
            ])
            .send()
            .await
            .context("failed to request Microsoft Entra ID OAuth2 token")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!(
                "failed to obtain Microsoft Store access token: {status}\n{body}"
            ));
        }

        let token: TokenResponse = response
            .json()
            .await
            .context("failed to decode Microsoft Entra ID OAuth2 token response")?;
        if token.access_token.trim().is_empty() {
            return Err(anyhow!("Microsoft Entra ID returned an empty access_token"));
        }
        Ok(token.access_token)
    }
}

pub fn parse_credentials(value: &str) -> Result<MicrosoftStoreCredentials> {
    let trimmed = value.trim();
    if trimmed.starts_with('{') {
        let credentials: MicrosoftStoreCredentials = serde_json::from_str(trimmed)
            .context("failed to parse Microsoft Store credentials JSON")?;
        validate_credentials(&credentials)?;
        return Ok(credentials);
    }

    let content = fs::read_to_string(trimmed).with_context(|| {
        format!(
            "{CREDENTIALS_ENV} must contain credentials JSON or a path to a JSON file: {trimmed}"
        )
    })?;
    let credentials: MicrosoftStoreCredentials = serde_json::from_str(&content)
        .with_context(|| format!("failed to parse Microsoft Store credentials file: {trimmed}"))?;
    validate_credentials(&credentials)?;
    Ok(credentials)
}

fn validate_credentials(credentials: &MicrosoftStoreCredentials) -> Result<()> {
    if credentials.tenant_id.trim().is_empty() {
        return Err(anyhow!("Microsoft Store credentials missing tenant_id"));
    }
    if credentials.client_id.trim().is_empty() {
        return Err(anyhow!("Microsoft Store credentials missing client_id"));
    }
    if credentials.client_secret.trim().is_empty() {
        return Err(anyhow!("Microsoft Store credentials missing client_secret"));
    }
    Ok(())
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn required_env(name: &str) -> Result<String> {
    non_empty_env(name).ok_or_else(|| {
        anyhow!(
            "missing Microsoft Store credentials: set {TENANT_ID_ENV}, {CLIENT_ID_ENV}, and {CLIENT_SECRET_ENV} (or {CREDENTIALS_ENV})"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn parses_snake_and_camel_case_credentials_json() {
        let snake =
            parse_credentials(r#"{"tenant_id":"t-1","client_id":"c-1","client_secret":"s-1"}"#)
                .unwrap();
        assert_eq!(snake.tenant_id, "t-1");
        assert_eq!(snake.client_id, "c-1");
        assert_eq!(snake.client_secret, "s-1");

        let camel =
            parse_credentials(r#"{"tenantId":"t-2","clientId":"c-2","clientSecret":"s-2"}"#)
                .unwrap();
        assert_eq!(camel.tenant_id, "t-2");
        assert_eq!(camel.client_id, "c-2");
        assert_eq!(camel.client_secret, "s-2");
    }

    #[test]
    fn parses_credentials_from_file() {
        let mut file = NamedTempFile::new().unwrap();
        write!(
            file,
            r#"{{"tenant_id":"t-file","client_id":"c-file","client_secret":"s-file"}}"#
        )
        .unwrap();

        let credentials = parse_credentials(file.path().to_str().unwrap()).unwrap();
        assert_eq!(credentials.tenant_id, "t-file");
        assert_eq!(credentials.client_id, "c-file");
        assert_eq!(credentials.client_secret, "s-file");
    }

    #[test]
    fn rejects_empty_credential_fields() {
        let err = parse_credentials(r#"{"tenant_id":"","client_id":"c","client_secret":"s"}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("tenant_id"));
    }

    #[test]
    fn builds_default_and_custom_token_urls() {
        let auth = MicrosoftStoreAuth::new(MicrosoftStoreCredentials {
            tenant_id: "00000000-0000-0000-0000-000000000001".to_string(),
            client_id: "client".to_string(),
            client_secret: "secret".to_string(),
            token_endpoint: None,
        })
        .unwrap();
        assert_eq!(
            auth.token_url(),
            "https://login.microsoftonline.com/00000000-0000-0000-0000-000000000001/oauth2/token"
        );

        let custom = MicrosoftStoreAuth::new(MicrosoftStoreCredentials {
            tenant_id: "t".to_string(),
            client_id: "c".to_string(),
            client_secret: "s".to_string(),
            token_endpoint: Some("http://127.0.0.1:9999/oauth2/token".to_string()),
        })
        .unwrap();
        assert_eq!(custom.token_url(), "http://127.0.0.1:9999/oauth2/token");
    }
}
