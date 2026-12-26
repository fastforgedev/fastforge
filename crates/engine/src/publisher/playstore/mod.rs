use crate::publisher::common::{
    argument_or_env, artifact_path, file_body, http_client, missing_env, resolve_app_version,
    to_publish_error,
};
use chrono::Utc;
use fastforge_core::{
    AppPublisher, PublishConfig, PublishError, PublishProgressCallback, PublishResult,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::File;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

pub struct PlayStorePublisher;

const PUBLISHER_NAME: &str = "playstore";
const PLAY_CONSOLE_URL_PREFIX: &str = "https://play.google.com/console/u/0/developers";
const ENV_PLAYSTORE_CREDENTIALS_FILE: &str = "PLAYSTORE_CREDENTIALS";
const ANDROID_PUBLISHER_SCOPE: &str = "https://www.googleapis.com/auth/androidpublisher";
const DEFAULT_GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

impl AppPublisher for PlayStorePublisher {
    fn new() -> Self {
        Self
    }

    fn name(&self) -> &str {
        PUBLISHER_NAME
    }

    fn is_supported_on_current_platform(&self) -> bool {
        true
    }

    fn perform_publish(
        &self,
        config: &PublishConfig,
        on_progress: Option<&PublishProgressCallback>,
    ) -> Result<PublishResult, PublishError> {
        let app_version = resolve_app_version(config)?.map(|version| version.text);
        let artifact_path = artifact_path(config)?;
        ensure_bundle_extension(artifact_path)?;
        let publish_config = PlayStoreConfig::from_config(config)?;
        let mapping_bytes = publish_config
            .mapping_file
            .as_deref()
            .map(|path| prepare_symbol_payload(Path::new(path), "proguard"))
            .transpose()?;
        let native_symbols_bytes = publish_config
            .native_symbols
            .as_deref()
            .map(|path| prepare_symbol_payload(Path::new(path), "nativeCode"))
            .transpose()?;
        let credentials = ServiceAccountCredentials::from_file(&publish_config.credentials_file)?;
        let client = http_client()?;
        let access_token = fetch_access_token(&client, &credentials)?;

        let edit_id = insert_edit(&client, &access_token, &publish_config.package_name)?;
        let version_code = upload_bundle(
            &client,
            &access_token,
            &publish_config.package_name,
            &edit_id,
            artifact_path,
            on_progress,
        )?;

        if let Some(bytes) = mapping_bytes {
            upload_deobfuscation_file(
                &client,
                &access_token,
                &publish_config.package_name,
                &edit_id,
                version_code,
                "proguard",
                bytes,
            )?;
        }
        if let Some(bytes) = native_symbols_bytes {
            upload_deobfuscation_file(
                &client,
                &access_token,
                &publish_config.package_name,
                &edit_id,
                version_code,
                "nativeCode",
                bytes,
            )?;
        }

        if let Some(track) = publish_config.track.as_deref().filter(|t| !t.is_empty()) {
            let release_name = build_release_name(artifact_path, app_version.as_deref());
            update_track(
                &client,
                &access_token,
                &publish_config.package_name,
                &edit_id,
                track,
                &release_name,
                version_code,
            )?;
        }

        commit_edit(
            &client,
            &access_token,
            &publish_config.package_name,
            &edit_id,
        )?;
        Ok(PublishResult {
            success: true,
            message: format!(
                "{PLAY_CONSOLE_URL_PREFIX}/?app={}",
                publish_config.package_name
            ),
        })
    }
}

#[derive(Debug)]
struct PlayStoreConfig {
    credentials_file: String,
    package_name: String,
    track: Option<String>,
    mapping_file: Option<String>,
    native_symbols: Option<String>,
}

impl PlayStoreConfig {
    fn from_config(config: &PublishConfig) -> Result<Self, PublishError> {
        let credentials_file = argument_or_env(
            config,
            &["credentials-file", "playstore-credentials-file"],
            &[ENV_PLAYSTORE_CREDENTIALS_FILE],
        )
        .ok_or_else(|| missing_env(ENV_PLAYSTORE_CREDENTIALS_FILE))?;
        let package_name = required_value(
            config,
            &["package-name", "playstore-package-name"],
            &[],
            "PlayStore package name",
        )?;
        let track = optional_value(config, &["track", "playstore-track"], &[]);
        let mapping_file = optional_value(
            config,
            &["mapping", "proguard-mapping", "playstore-mapping"],
            &[],
        )
        .filter(|value| !value.trim().is_empty());
        let native_symbols = optional_value(
            config,
            &[
                "native-symbols",
                "debug-symbols",
                "playstore-native-symbols",
            ],
            &[],
        )
        .filter(|value| !value.trim().is_empty());

        Ok(Self {
            credentials_file,
            package_name,
            track,
            mapping_file,
            native_symbols,
        })
    }
}

#[derive(Debug, Deserialize)]
struct ServiceAccountCredentials {
    client_email: String,
    private_key: String,
    token_uri: Option<String>,
}

impl ServiceAccountCredentials {
    fn from_file(path: &str) -> Result<Self, PublishError> {
        let file = File::open(path).map_err(to_publish_error)?;
        serde_json::from_reader(file).map_err(to_publish_error)
    }
}

#[derive(Debug, Serialize)]
struct AccessTokenClaims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: i64,
    exp: i64,
}

#[derive(Debug, Deserialize)]
struct AccessTokenResponse {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct InsertEditResponse {
    id: String,
}

#[derive(Debug, Deserialize)]
struct UploadBundleResponse {
    #[serde(rename = "versionCode")]
    version_code: i64,
}

fn fetch_access_token(
    client: &Client,
    credentials: &ServiceAccountCredentials,
) -> Result<String, PublishError> {
    let token_uri = credentials
        .token_uri
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(DEFAULT_GOOGLE_TOKEN_URI);
    let issued_at = Utc::now().timestamp();
    let claims = AccessTokenClaims {
        iss: &credentials.client_email,
        scope: ANDROID_PUBLISHER_SCOPE,
        aud: token_uri,
        iat: issued_at,
        exp: issued_at + 3600,
    };
    let jwt = encode(
        &Header::new(Algorithm::RS256),
        &claims,
        &EncodingKey::from_rsa_pem(credentials.private_key.as_bytes()).map_err(to_publish_error)?,
    )
    .map_err(to_publish_error)?;

    let response = client
        .post(token_uri)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", jwt.as_str()),
        ])
        .send()
        .map_err(to_publish_error)?;

    if !response.status().is_success() {
        return Err(PublishError::HttpError(format!(
            "Failed to get PlayStore access token: status={}",
            response.status()
        )));
    }

    let body: AccessTokenResponse = response.json().map_err(to_publish_error)?;
    Ok(body.access_token)
}

fn insert_edit(
    client: &Client,
    access_token: &str,
    package_name: &str,
) -> Result<String, PublishError> {
    let url = format!(
        "https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/edits"
    );
    let response = client
        .post(url)
        .bearer_auth(access_token)
        .json(&json!({}))
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        return Err(PublishError::HttpError(format!(
            "Failed to create PlayStore edit: status={}",
            response.status()
        )));
    }
    let body: InsertEditResponse = response.json().map_err(to_publish_error)?;
    Ok(body.id)
}

fn upload_bundle(
    client: &Client,
    access_token: &str,
    package_name: &str,
    edit_id: &str,
    artifact_path: &str,
    on_progress: Option<&PublishProgressCallback>,
) -> Result<i64, PublishError> {
    let url = format!(
        "https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications/{package_name}/edits/{edit_id}/bundles?uploadType=media"
    );
    let body = file_body(artifact_path, on_progress)?;
    let response = client
        .post(url)
        .bearer_auth(access_token)
        .header("content-type", "application/octet-stream")
        .body(body)
        .send()
        .map_err(to_publish_error)?;

    if !response.status().is_success() {
        return Err(PublishError::HttpError(format!(
            "Failed to upload bundle to PlayStore: status={}",
            response.status()
        )));
    }

    let body: UploadBundleResponse = response.json().map_err(to_publish_error)?;
    Ok(body.version_code)
}

fn update_track(
    client: &Client,
    access_token: &str,
    package_name: &str,
    edit_id: &str,
    track: &str,
    release_name: &str,
    version_code: i64,
) -> Result<(), PublishError> {
    let url = format!(
        "https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/edits/{edit_id}/tracks/{track}"
    );
    let body = json!({
        "track": track,
        "releases": [{
            "name": release_name,
            "versionCodes": [version_code.to_string()],
            "status": "completed"
        }]
    });
    let response = client
        .put(url)
        .bearer_auth(access_token)
        .json(&body)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(PublishError::HttpError(format!(
            "Failed to update PlayStore track `{track}`: status={}{}",
            status,
            error_detail(response)
        )));
    }
    Ok(())
}

fn commit_edit(
    client: &Client,
    access_token: &str,
    package_name: &str,
    edit_id: &str,
) -> Result<(), PublishError> {
    let url = format!(
        "https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/edits/{edit_id}:commit"
    );
    let response = client
        .post(url)
        .bearer_auth(access_token)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(PublishError::HttpError(format!(
            "Failed to commit PlayStore edit: status={}{}",
            status,
            error_detail(response)
        )));
    }
    Ok(())
}

/// The API's error message, prefixed for appending to a status, such as the
/// valid track names when a track does not exist (Internal testing is
/// `internal`, Closed testing `alpha` or a custom track name).
fn error_detail(response: reqwest::blocking::Response) -> String {
    let body = response.text().unwrap_or_default();
    let message = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or(body);
    match message.trim() {
        "" => String::new(),
        message => format!(": {message}"),
    }
}

fn build_release_name(path: &str, app_version: Option<&str>) -> String {
    if let Some(file_name) = Path::new(path).file_name().and_then(|name| name.to_str()) {
        let parts: Vec<&str> = file_name.split('-').collect();
        if let Some(version_part) = parts.get(1) {
            let versions: Vec<&str> = version_part.split('+').collect();
            if versions.len() == 2 {
                return format!("{} ({})", versions[1], versions[0]);
            }
        }
    }
    app_version.unwrap_or("release").to_string()
}

fn ensure_bundle_extension(path: &str) -> Result<(), PublishError> {
    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if extension != "aab" {
        return Err(PublishError::General(format!(
            "PlayStore publisher only supports `.aab` bundles, got `{path}`."
        )));
    }
    Ok(())
}

fn required_value(
    config: &PublishConfig,
    argument_keys: &[&str],
    env_keys: &[&str],
    field_name: &str,
) -> Result<String, PublishError> {
    optional_value(config, argument_keys, env_keys)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| PublishError::MissingArgument(field_name.to_string()))
}

fn upload_deobfuscation_file(
    client: &Client,
    access_token: &str,
    package_name: &str,
    edit_id: &str,
    version_code: i64,
    file_type: &str,
    bytes: Vec<u8>,
) -> Result<(), PublishError> {
    let url = format!(
        "https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications/{package_name}/edits/{edit_id}/apks/{version_code}/deobfuscationFiles/{file_type}?uploadType=media"
    );
    let response = client
        .post(url)
        .bearer_auth(access_token)
        .header("content-type", "application/octet-stream")
        .body(bytes)
        .send()
        .map_err(to_publish_error)?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(PublishError::HttpError(format!(
            "Failed to upload PlayStore `{file_type}` symbols for versionCode {version_code}: status={}{}",
            status,
            error_detail(response)
        )));
    }
    Ok(())
}

fn prepare_symbol_payload(path: &Path, file_type: &str) -> Result<Vec<u8>, PublishError> {
    if !path.exists() {
        return Err(PublishError::General(format!(
            "PlayStore `{file_type}` symbol path does not exist: {}",
            path.display()
        )));
    }
    if file_type == "nativeCode" && path.is_dir() {
        return zip_symbols_directory(path);
    }
    if !path.is_file() {
        return Err(PublishError::General(format!(
            "PlayStore `{file_type}` symbol path must be a regular file: {}",
            path.display()
        )));
    }
    if file_type == "nativeCode"
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("zip"))
    {
        return Err(PublishError::General(format!(
            "PlayStore `nativeCode` symbol file must be a `.zip` archive (or directory): {}",
            path.display()
        )));
    }
    let bytes = std::fs::read(path).map_err(to_publish_error)?;
    if bytes.is_empty() {
        return Err(PublishError::General(format!(
            "PlayStore `{file_type}` symbol file is empty: {}",
            path.display()
        )));
    }
    Ok(bytes)
}

fn zip_symbols_directory(dir: &Path) -> Result<Vec<u8>, PublishError> {
    let mut files = Vec::new();
    collect_symbol_files(dir, dir, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return Err(PublishError::General(format!(
            "PlayStore native symbols directory contains no files: {}",
            dir.display()
        )));
    }
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (relative_name, full_path) in files {
        writer
            .start_file(&relative_name, options)
            .map_err(to_publish_error)?;
        let data = std::fs::read(&full_path).map_err(to_publish_error)?;
        writer.write_all(&data).map_err(to_publish_error)?;
    }
    let cursor = writer.finish().map_err(to_publish_error)?;
    Ok(cursor.into_inner())
}

fn collect_symbol_files(
    root: &Path,
    current: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), PublishError> {
    let mut entries = std::fs::read_dir(current)
        .map_err(to_publish_error)?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(to_publish_error)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_symbol_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path.strip_prefix(root).map_err(to_publish_error)?;
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel_posix, path));
        }
    }
    Ok(())
}

fn optional_value(
    config: &PublishConfig,
    argument_keys: &[&str],
    env_keys: &[&str],
) -> Option<String> {
    argument_or_env(config, argument_keys, env_keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn parses_mapping_and_native_symbols_config() {
        let mut publish_arguments = HashMap::new();
        publish_arguments.insert("credentials-file".to_string(), "sa.json".to_string());
        publish_arguments.insert("package-name".to_string(), "com.example.app".to_string());
        publish_arguments.insert("mapping".to_string(), "build/mapping.txt".to_string());
        publish_arguments.insert(
            "native-symbols".to_string(),
            "build/native-debug-symbols.zip".to_string(),
        );
        let cfg = PlayStoreConfig::from_config(&PublishConfig {
            publish_arguments: Some(publish_arguments),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(cfg.mapping_file.as_deref(), Some("build/mapping.txt"));
        assert_eq!(
            cfg.native_symbols.as_deref(),
            Some("build/native-debug-symbols.zip")
        );
    }

    #[test]
    fn prepares_proguard_and_zips_native_symbol_directory() {
        let dir = tempfile::tempdir().unwrap();
        let mapping = dir.path().join("mapping.txt");
        std::fs::write(&mapping, b"com.example.Main -> a:\n").unwrap();
        assert_eq!(
            prepare_symbol_payload(&mapping, "proguard").unwrap(),
            b"com.example.Main -> a:\n"
        );

        let syms = dir.path().join("symbols");
        std::fs::create_dir_all(syms.join("arm64-v8a")).unwrap();
        std::fs::write(syms.join("arm64-v8a").join("libapp.so"), b"ELF").unwrap();
        let zipped = prepare_symbol_payload(&syms, "nativeCode").unwrap();
        assert_eq!(&zipped[0..2], b"PK");
    }
}
