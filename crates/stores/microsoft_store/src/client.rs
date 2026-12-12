use crate::types::{
    AppSubmission, Application, CreateFlightRequest, Flight, FlightSubmission, PackageRollout,
    PagedResponse, SubmissionStatusResponse,
};
use anyhow::{Context, Result, anyhow};
use reqwest::Response;
use serde::de::DeserializeOwned;
use serde_json::Value;

#[derive(Clone)]
pub struct MicrosoftStoreClient {
    api_base: String,
    http: reqwest::Client,
}

impl MicrosoftStoreClient {
    pub fn new(api_base: impl Into<String>, http: reqwest::Client) -> Self {
        let base = api_base.into();
        let normalized = base.trim_end_matches('/').to_string();
        Self {
            api_base: normalized,
            http,
        }
    }

    pub fn api_base(&self) -> &str {
        &self.api_base
    }

    fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{}{}", self.api_base, path)
        } else {
            format!("{}/{}", self.api_base, path)
        }
    }

    // ── Applications ──────────────────────────────────────────────────────────

    pub async fn list_applications(&self, limit: Option<usize>) -> Result<Vec<Application>> {
        let mut items = Vec::new();
        let mut next = Some(self.url("/v1.0/my/applications"));
        while let Some(url) = next {
            let page: PagedResponse<Application> = self
                .send_json(self.http.get(&url), "list applications")
                .await?;
            items.extend(page.value);
            if let Some(max) = limit
                && items.len() >= max
            {
                items.truncate(max);
                break;
            }
            next = page
                .next_link
                .filter(|link| !link.trim().is_empty())
                .map(|link| self.url(&link));
        }
        Ok(items)
    }

    pub async fn get_application(&self, app_id: &str) -> Result<Application> {
        let url = self.url(&format!("/v1.0/my/applications/{app_id}"));
        self.send_json(self.http.get(url), "get application").await
    }

    // ── App Submissions ───────────────────────────────────────────────────────

    pub async fn create_submission(&self, app_id: &str) -> Result<AppSubmission> {
        let url = self.url(&format!("/v1.0/my/applications/{app_id}/submissions"));
        self.send_json(self.http.post(url), "create submission")
            .await
    }

    pub async fn get_submission(&self, app_id: &str, submission_id: &str) -> Result<AppSubmission> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}"
        ));
        self.send_json(self.http.get(url), "get submission").await
    }

    pub async fn update_submission(
        &self,
        app_id: &str,
        submission_id: &str,
        submission: &AppSubmission,
    ) -> Result<AppSubmission> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}"
        ));
        self.send_json(self.http.put(url).json(submission), "update submission")
            .await
    }

    pub async fn delete_submission(&self, app_id: &str, submission_id: &str) -> Result<()> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}"
        ));
        self.send_empty(self.http.delete(url), "delete submission")
            .await
    }

    pub async fn commit_submission(&self, app_id: &str, submission_id: &str) -> Result<()> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}/commit"
        ));
        self.send_empty(self.http.post(url), "commit submission")
            .await
    }

    pub async fn get_submission_status(
        &self,
        app_id: &str,
        submission_id: &str,
    ) -> Result<SubmissionStatusResponse> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}/status"
        ));
        self.send_json(self.http.get(url), "get submission status")
            .await
    }

    // ── Gradual Package Rollout ───────────────────────────────────────────────

    pub async fn update_package_rollout_percentage(
        &self,
        app_id: &str,
        submission_id: &str,
        percentage: f64,
    ) -> Result<PackageRollout> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}/updatepackagerolloutpercentage"
        ));
        self.send_json(
            self.http.post(url).query(&[("percentage", percentage)]),
            "update package rollout percentage",
        )
        .await
    }

    pub async fn halt_package_rollout(
        &self,
        app_id: &str,
        submission_id: &str,
    ) -> Result<PackageRollout> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}/haltpackagerollout"
        ));
        self.send_json(self.http.post(url), "halt package rollout")
            .await
    }

    pub async fn finalize_package_rollout(
        &self,
        app_id: &str,
        submission_id: &str,
    ) -> Result<PackageRollout> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/submissions/{submission_id}/finalizepackagerollout"
        ));
        self.send_json(self.http.post(url), "finalize package rollout")
            .await
    }

    // ── Package Flights ───────────────────────────────────────────────────────

    pub async fn list_flights(&self, app_id: &str, limit: Option<usize>) -> Result<Vec<Flight>> {
        let mut items = Vec::new();
        let mut next = Some(self.url(&format!("/v1.0/my/applications/{app_id}/listflights")));
        while let Some(url) = next {
            let page: PagedResponse<Flight> =
                self.send_json(self.http.get(&url), "list flights").await?;
            items.extend(page.value);
            if let Some(max) = limit
                && items.len() >= max
            {
                items.truncate(max);
                break;
            }
            next = page
                .next_link
                .filter(|link| !link.trim().is_empty())
                .map(|link| self.url(&link));
        }
        Ok(items)
    }

    pub async fn get_flight(&self, app_id: &str, flight_id: &str) -> Result<Flight> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}"
        ));
        self.send_json(self.http.get(url), "get flight").await
    }

    pub async fn create_flight(
        &self,
        app_id: &str,
        request: &CreateFlightRequest,
    ) -> Result<Flight> {
        let url = self.url(&format!("/v1.0/my/applications/{app_id}/flights"));
        self.send_json(self.http.post(url).json(request), "create flight")
            .await
    }

    pub async fn delete_flight(&self, app_id: &str, flight_id: &str) -> Result<()> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}"
        ));
        self.send_empty(self.http.delete(url), "delete flight")
            .await
    }

    // ── Flight Submissions ────────────────────────────────────────────────────

    pub async fn create_flight_submission(
        &self,
        app_id: &str,
        flight_id: &str,
    ) -> Result<FlightSubmission> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions"
        ));
        self.send_json(self.http.post(url), "create flight submission")
            .await
    }

    pub async fn get_flight_submission(
        &self,
        app_id: &str,
        flight_id: &str,
        submission_id: &str,
    ) -> Result<FlightSubmission> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions/{submission_id}"
        ));
        self.send_json(self.http.get(url), "get flight submission")
            .await
    }

    pub async fn update_flight_submission(
        &self,
        app_id: &str,
        flight_id: &str,
        submission_id: &str,
        submission: &FlightSubmission,
    ) -> Result<FlightSubmission> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions/{submission_id}"
        ));
        self.send_json(
            self.http.put(url).json(submission),
            "update flight submission",
        )
        .await
    }

    pub async fn delete_flight_submission(
        &self,
        app_id: &str,
        flight_id: &str,
        submission_id: &str,
    ) -> Result<()> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions/{submission_id}"
        ));
        self.send_empty(self.http.delete(url), "delete flight submission")
            .await
    }

    pub async fn commit_flight_submission(
        &self,
        app_id: &str,
        flight_id: &str,
        submission_id: &str,
    ) -> Result<()> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions/{submission_id}/commit"
        ));
        self.send_empty(self.http.post(url), "commit flight submission")
            .await
    }

    pub async fn get_flight_submission_status(
        &self,
        app_id: &str,
        flight_id: &str,
        submission_id: &str,
    ) -> Result<SubmissionStatusResponse> {
        let url = self.url(&format!(
            "/v1.0/my/applications/{app_id}/flights/{flight_id}/submissions/{submission_id}/status"
        ));
        self.send_json(self.http.get(url), "get flight submission status")
            .await
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    async fn send_json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        action: &str,
    ) -> Result<T> {
        let response = request
            .send()
            .await
            .with_context(|| format!("Partner Center request failed ({action})"))?;
        let response = ensure_success(response, action).await?;
        let text = response
            .text()
            .await
            .with_context(|| format!("failed to read Partner Center response ({action})"))?;
        serde_json::from_str(&text)
            .with_context(|| format!("failed to decode Partner Center response ({action}): {text}"))
    }

    async fn send_empty(&self, request: reqwest::RequestBuilder, action: &str) -> Result<()> {
        let response = request
            .send()
            .await
            .with_context(|| format!("Partner Center request failed ({action})"))?;
        let _ = ensure_success(response, action).await?;
        Ok(())
    }
}

async fn ensure_success(response: Response, action: &str) -> Result<Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let detail = format_partner_center_error(&body);
    if detail.is_empty() {
        Err(anyhow!("Partner Center {action} failed: {status}"))
    } else {
        Err(anyhow!(
            "Partner Center {action} failed: {status} — {detail}"
        ))
    }
}

pub fn format_partner_center_error(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return trimmed.to_string();
    };
    let root = value.get("error").unwrap_or(&value);
    let code = root.get("code").and_then(Value::as_str).unwrap_or_default();
    let message = root
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let mut parts = Vec::new();
    if !code.is_empty() && !message.is_empty() {
        parts.push(format!("{code}: {message}"));
    } else if !message.is_empty() {
        parts.push(message.to_string());
    } else if !code.is_empty() {
        parts.push(code.to_string());
    }

    if let Some(details) = root.get("details").and_then(Value::as_array) {
        let nested = details
            .iter()
            .filter_map(|item| {
                let d_code = item.get("code").and_then(Value::as_str).unwrap_or_default();
                let d_msg = item
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("details").and_then(Value::as_str))
                    .unwrap_or_default();
                match (d_code.is_empty(), d_msg.is_empty()) {
                    (false, false) => Some(format!("{d_code}: {d_msg}")),
                    (true, false) => Some(d_msg.to_string()),
                    (false, true) => Some(d_code.to_string()),
                    (true, true) => None,
                }
            })
            .collect::<Vec<_>>();
        if !nested.is_empty() {
            parts.push(format!("[{}]", nested.join("; ")));
        }
    }

    if parts.is_empty() {
        trimmed.to_string()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_partner_center_error_payloads() {
        let body = r#"{
            "code": "InvalidOperation",
            "message": "A pending submission already exists.",
            "details": [{"code": "PendingSubmissionExists", "message": "Delete existing draft first"}]
        }"#;
        assert_eq!(
            format_partner_center_error(body),
            "InvalidOperation: A pending submission already exists. [PendingSubmissionExists: Delete existing draft first]"
        );

        let wrapped = r#"{"error":{"code":"Unauthorized","message":"Token expired"}}"#;
        assert_eq!(
            format_partner_center_error(wrapped),
            "Unauthorized: Token expired"
        );
    }
}
