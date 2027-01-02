use reqwest::{multipart, Client, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::crypto::DeviceCert;
use crate::error::LoupeError;

/// Default Loupe Cloud server URL (Bitwarden-style default; users can override).
pub const DEFAULT_SERVER_URL: &str = "https://cloud.loupe.care";

/// Client-side server profile (`01_Architecture_and_Self_Hosting.md` §4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProfile {
    pub server_url: String,
    pub auth_token: Option<String>,
    pub refresh_token: Option<String>,
    pub local_only_mode: bool,
}

impl Default for ServerProfile {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_string(),
            auth_token: None,
            refresh_token: None,
            local_only_mode: false,
        }
    }
}

/// Response from `GET /api/v1/capabilities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerCapabilities {
    pub server_version: String,
    pub loupe_core_version: String,
    pub storage_mode: String,
    pub ai_feedback_enabled: bool,
    pub registration_open: bool,
    #[serde(default)]
    pub ops_enabled: bool,
}

/// Authenticated user profile returned by `GET /api/v1/auth/me` and auth responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSummary {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub role: String,
    #[serde(default)]
    pub subscription_tier: String,
    #[serde(default)]
    pub subscription_status: String,
    pub created_at: String,
}

/// Response from `POST /api/v1/auth/login`, `POST /api/v1/auth/register`, or `POST /api/v1/auth/refresh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub user: Option<UserSummary>,
}

#[derive(Debug, Serialize)]
struct RegisterRequest<'a> {
    email: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_name: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct LoginRequest<'a> {
    email: &'a str,
    password: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    totp_code: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct RefreshRequest<'a> {
    refresh_token: &'a str,
}

#[derive(Debug, Serialize)]
struct ChallengeRequest<'a> {
    purpose: &'a str,
}

#[derive(Debug, Serialize)]
struct UnlinkRequest<'a> {
    password: &'a str,
}

#[derive(Debug, Serialize)]
struct CreateBodySiteRequest<'a> {
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<&'a str>,
}

/// Generic status/detail response (e.g. `POST /api/v1/auth/forgot-password`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusMessageResponse {
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Serialize)]
struct ForgotPasswordRequest<'a> {
    email: &'a str,
}

/// Request payload for `POST /api/v1/ai/feedback` (stateless metrics-only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiFeedbackRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_site_label: Option<String>,
    pub metrics: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longitudinal_deltas: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_question: Option<String>,
}

/// Response payload from `POST /api/v1/ai/feedback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiFeedbackResponse {
    pub model: String,
    pub summary: String,
    pub disclaimer: String,
    pub stateless: bool,
}

/// Response from `POST /api/v1/devices/challenge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceChallenge {
    pub challenge_id: String,
    pub nonce_b64: String,
    #[serde(default)]
    pub purpose: String,
    pub expires_at: String,
}

/// Request payload for `POST /api/v1/devices/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceClaimRequest {
    pub challenge_id: String,
    pub device_cert: DeviceCert,
    pub counter: u64,
    pub sig_b64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware_version: Option<String>,
}

/// Device record returned by `GET /api/v1/devices` and `POST /api/v1/devices/claim`
/// (matches `loupe_api.schemas.DeviceResponse`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub id: String,
    pub serial_number: String,
    pub hw_rev: String,
    pub lcal_version: u32,
    pub lcal_sha256: String,
    pub last_counter: u64,
    pub firmware_version: Option<String>,
    pub nickname: Option<String>,
    pub owner_user_id: Option<String>,
    pub claimed_at: Option<String>,
    pub lifecycle_status: String,
    pub qc_passed: bool,
    pub created_at: String,
}

/// Body site record returned by `GET /api/v1/body-sites` and `POST /api/v1/body-sites`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodySiteSummary {
    pub id: String,
    pub label: String,
    pub notes: Option<String>,
    pub created_at: String,
}

/// Capture record returned by `GET /api/v1/captures` and nested in upload/results responses
/// (matches `loupe_api.schemas.CaptureResponse`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureSummary {
    pub id: String,
    pub user_id: String,
    pub device_id: String,
    pub body_site_id: Option<String>,
    pub capture_counter: u64,
    pub captured_at_utc: String,
    pub archive_storage_key: String,
    pub archive_size_bytes: u64,
    pub archive_sha256: String,
    pub signature_verified: bool,
    #[serde(default)]
    pub telemetry_json: serde_json::Value,
    pub created_at: String,
}

/// Response from `POST /api/v1/captures`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureUploadResponse {
    pub capture: CaptureSummary,
    pub job_id: i64,
    pub analysis_result_id: String,
}

/// Reconstruction/analysis result record (`loupe_api.schemas.AnalysisResultResponse`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisResultSummary {
    pub id: String,
    pub capture_id: String,
    pub pipeline_kind: String,
    pub pipeline_version: String,
    pub status: String,
    #[serde(default)]
    pub metrics_json: serde_json::Value,
    #[serde(default)]
    pub artifacts_json: serde_json::Value,
    pub ai_feedback_md: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

/// Response from `GET /api/v1/captures/{capture_id}/results`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureResultsResponse {
    pub capture: CaptureSummary,
    pub results: Vec<AnalysisResultSummary>,
}

/// HTTP client for Loupe Cloud or any self-hosted `loupe-server` instance.
#[derive(Debug, Clone)]
pub struct LoupeServerClient {
    base_url: Url,
    auth_token: Option<String>,
    http: Client,
}

impl LoupeServerClient {
    /// Create a new client pointed at `server_url` (e.g. `https://cloud.loupe.care`
    /// or `https://loupe.home.arpa`).
    pub fn new(server_url: impl AsRef<str>) -> Result<Self, LoupeError> {
        let base_url = normalize_server_url(server_url.as_ref())?;
        let http = Client::builder()
            .user_agent(concat!("loupe-client-core/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            base_url,
            auth_token: None,
            http,
        })
    }

    /// Attach a bearer JWT access token to subsequent requests.
    pub fn with_auth_token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Update the active server URL (Bitwarden-style server switching).
    pub fn set_server_url(&mut self, server_url: impl AsRef<str>) -> Result<(), LoupeError> {
        self.base_url = normalize_server_url(server_url.as_ref())?;
        Ok(())
    }

    /// Current normalized base URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Current bearer access token, if set.
    pub fn auth_token(&self) -> Option<&str> {
        self.auth_token.as_deref()
    }

    fn endpoint(&self, path: &str) -> Result<Url, LoupeError> {
        let trimmed = path.trim_start_matches('/');
        Ok(self.base_url.join(trimmed)?)
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(ref token) = self.auth_token {
            req.bearer_auth(token)
        } else {
            req
        }
    }

    /// Discover server version and enabled features (`GET /api/v1/capabilities`).
    pub async fn discover_capabilities(&self) -> Result<ServerCapabilities, LoupeError> {
        let url = self.endpoint("/api/v1/capabilities")?;
        let resp = self.http.get(url).send().await?;
        parse_json_response(resp).await
    }

    /// Register a new user account (`POST /api/v1/auth/register`).
    pub async fn register(
        &mut self,
        email: &str,
        password: &str,
        display_name: Option<&str>,
    ) -> Result<AuthTokens, LoupeError> {
        let url = self.endpoint("/api/v1/auth/register")?;
        let resp = self
            .http
            .post(url)
            .json(&RegisterRequest {
                email,
                password,
                display_name,
            })
            .send()
            .await?;
        let tokens: AuthTokens = parse_json_response(resp).await?;
        self.auth_token = Some(tokens.access_token.clone());
        Ok(tokens)
    }

    /// Sign in and cache the bearer access token (`POST /api/v1/auth/login`).
    /// Authenticate with email + password (and optional TOTP/backup code) (`POST /api/v1/auth/login`).
    pub async fn login(&mut self, email: &str, password: &str) -> Result<AuthTokens, LoupeError> {
        self.login_with_totp(email, password, None).await
    }

    /// Authenticate with email + password + optional 6-digit TOTP or backup code.
    pub async fn login_with_totp(
        &mut self,
        email: &str,
        password: &str,
        totp_code: Option<&str>,
    ) -> Result<AuthTokens, LoupeError> {
        let url = self.endpoint("/api/v1/auth/login")?;
        let resp = self
            .http
            .post(url)
            .json(&LoginRequest {
                email,
                password,
                totp_code: totp_code.map(str::trim).filter(|c| !c.is_empty()),
            })
            .send()
            .await?;
        let tokens: AuthTokens = parse_json_response(resp).await?;
        self.auth_token = Some(tokens.access_token.clone());
        Ok(tokens)
    }

    /// Refresh access and refresh tokens (`POST /api/v1/auth/refresh`).
    pub async fn refresh_tokens(&mut self, refresh_token: &str) -> Result<AuthTokens, LoupeError> {
        let url = self.endpoint("/api/v1/auth/refresh")?;
        let resp = self
            .http
            .post(url)
            .json(&RefreshRequest { refresh_token })
            .send()
            .await?;
        let tokens: AuthTokens = parse_json_response(resp).await?;
        self.auth_token = Some(tokens.access_token.clone());
        Ok(tokens)
    }

    /// Fetch the authenticated user profile (`GET /api/v1/auth/me`).
    pub async fn get_me(&self) -> Result<UserSummary, LoupeError> {
        let url = self.endpoint("/api/v1/auth/me")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Request a fresh 32-byte device claiming challenge (`POST /api/v1/devices/challenge`).
    pub async fn request_device_challenge(&self) -> Result<DeviceChallenge, LoupeError> {
        let url = self.endpoint("/api/v1/devices/challenge")?;
        let resp = self
            .apply_auth(self.http.post(url))
            .json(&ChallengeRequest { purpose: "claim" })
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// Submit a hardware-signed challenge response to claim a Loupe (`POST /api/v1/devices/claim`).
    pub async fn claim_device(
        &self,
        req: &DeviceClaimRequest,
    ) -> Result<DeviceSummary, LoupeError> {
        let url = self.endpoint("/api/v1/devices/claim")?;
        let resp = self.apply_auth(self.http.post(url)).json(req).send().await?;
        parse_json_response(resp).await
    }

    /// List all Loupe devices bound to the authenticated user (`GET /api/v1/devices`).
    pub async fn list_devices(&self) -> Result<Vec<DeviceSummary>, LoupeError> {
        let url = self.endpoint("/api/v1/devices")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Unlink a Loupe from the authenticated user (`POST /api/v1/devices/{id}/unlink`).
    pub async fn unlink_device(
        &self,
        device_id: &str,
        password: &str,
    ) -> Result<DeviceSummary, LoupeError> {
        let url = self.endpoint(&format!("/api/v1/devices/{device_id}/unlink"))?;
        let resp = self
            .apply_auth(self.http.post(url))
            .json(&UnlinkRequest { password })
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// List user body sites (`GET /api/v1/body-sites`).
    pub async fn list_body_sites(&self) -> Result<Vec<BodySiteSummary>, LoupeError> {
        let url = self.endpoint("/api/v1/body-sites")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Create a new body site (`POST /api/v1/body-sites`).
    pub async fn create_body_site(
        &self,
        label: &str,
        notes: Option<&str>,
    ) -> Result<BodySiteSummary, LoupeError> {
        let url = self.endpoint("/api/v1/body-sites")?;
        let resp = self
            .apply_auth(self.http.post(url))
            .json(&CreateBodySiteRequest { label, notes })
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// Upload a signed `.loupe` capture archive (`POST /api/v1/captures`).
    pub async fn upload_capture(
        &self,
        filename: &str,
        archive_bytes: Vec<u8>,
        body_site_id: Option<&str>,
    ) -> Result<CaptureUploadResponse, LoupeError> {
        let url = self.endpoint("/api/v1/captures")?;
        let part = multipart::Part::bytes(archive_bytes)
            .file_name(filename.to_string())
            .mime_str("application/x-tar")?;
        let mut form = multipart::Form::new().part("file", part);
        if let Some(site_id) = body_site_id.filter(|s| !s.trim().is_empty()) {
            form = form.text("body_site_id", site_id.trim().to_string());
        }
        let resp = self
            .apply_auth(self.http.post(url))
            .multipart(form)
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// List captures belonging to the authenticated user (`GET /api/v1/captures`).
    pub async fn list_captures(&self) -> Result<Vec<CaptureSummary>, LoupeError> {
        self.list_captures_filtered(None, None).await
    }

    /// List captures optionally filtered by `body_site_id` and/or `device_id`.
    pub async fn list_captures_filtered(
        &self,
        body_site_id: Option<&str>,
        device_id: Option<&str>,
    ) -> Result<Vec<CaptureSummary>, LoupeError> {
        let mut url = self.endpoint("/api/v1/captures")?;
        {
            let mut qp = url.query_pairs_mut();
            if let Some(sid) = body_site_id.map(str::trim).filter(|s| !s.is_empty()) {
                qp.append_pair("body_site_id", sid);
            }
            if let Some(did) = device_id.map(str::trim).filter(|s| !s.is_empty()) {
                qp.append_pair("device_id", did);
            }
        }
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Retrieve capture metadata and reconstructed analysis results (`GET /api/v1/captures/{id}/results`).
    pub async fn get_capture_results(
        &self,
        capture_id: &str,
    ) -> Result<CaptureResultsResponse, LoupeError> {
        let url = self.endpoint(&format!("/api/v1/captures/{capture_id}/results"))?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Download a reconstructed PNG artifact (`GET /api/v1/captures/{cid}/results/{rid}/artifacts/{name}`).
    pub async fn get_result_artifact(
        &self,
        capture_id: &str,
        result_id: &str,
        artifact_name: &str,
    ) -> Result<Vec<u8>, LoupeError> {
        let url = self.endpoint(&format!(
            "/api/v1/captures/{capture_id}/results/{result_id}/artifacts/{artifact_name}"
        ))?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        let resp = ensure_success(resp).await?;
        Ok(resp.bytes().await?.to_vec())
    }

    /// Request a password-reset email (`POST /api/v1/auth/forgot-password`).
    pub async fn forgot_password(&self, email: &str) -> Result<StatusMessageResponse, LoupeError> {
        let url = self.endpoint("/api/v1/auth/forgot-password")?;
        let resp = self
            .http
            .post(url)
            .json(&ForgotPasswordRequest { email })
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// Download the authenticated user's GDPR account export (`GET /api/v1/auth/me/export`).
    pub async fn export_my_data(&self) -> Result<serde_json::Value, LoupeError> {
        let url = self.endpoint("/api/v1/auth/me/export")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Permanently delete the authenticated user's account (`DELETE /api/v1/auth/me`).
    pub async fn delete_my_account(
        &self,
        password: Option<&str>,
    ) -> Result<StatusMessageResponse, LoupeError> {
        let url = self.endpoint("/api/v1/auth/me")?;
        let mut builder = self.apply_auth(self.http.delete(url));
        if let Some(pw) = password {
            builder = builder.json(&serde_json::json!({ "password": pw }));
        }
        let resp = builder.send().await?;
        parse_json_response(resp).await
    }

    /// Fetch MFA status (TOTP + registered passkeys) (`GET /api/v1/auth/mfa/status`).
    pub async fn get_mfa_status(&self) -> Result<serde_json::Value, LoupeError> {
        let url = self.endpoint("/api/v1/auth/mfa/status")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Begin TOTP authenticator setup (`POST /api/v1/auth/totp/setup`).
    pub async fn totp_setup(&self) -> Result<serde_json::Value, LoupeError> {
        let url = self.endpoint("/api/v1/auth/totp/setup")?;
        let resp = self.apply_auth(self.http.post(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Confirm TOTP setup with a 6-digit code (`POST /api/v1/auth/totp/confirm`).
    pub async fn totp_confirm(&self, code: &str) -> Result<serde_json::Value, LoupeError> {
        let url = self.endpoint("/api/v1/auth/totp/confirm")?;
        let resp = self
            .apply_auth(self.http.post(url))
            .json(&serde_json::json!({ "code": code.trim() }))
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// Disable TOTP authenticator (`POST /api/v1/auth/totp/disable`).
    pub async fn totp_disable(
        &self,
        password: &str,
        code: Option<&str>,
    ) -> Result<StatusMessageResponse, LoupeError> {
        let url = self.endpoint("/api/v1/auth/totp/disable")?;
        let resp = self
            .apply_auth(self.http.post(url))
            .json(&serde_json::json!({
                "password": password,
                "code": code.map(str::trim).filter(|c| !c.is_empty()),
            }))
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// Remove a registered passkey (`DELETE /api/v1/auth/passkeys/{id}`).
    pub async fn delete_passkey(&self, passkey_id: &str) -> Result<StatusMessageResponse, LoupeError> {
        let url = self.endpoint(&format!("/api/v1/auth/passkeys/{passkey_id}"))?;
        let resp = self.apply_auth(self.http.delete(url)).send().await?;
        parse_json_response(resp).await
    }

    /// Request stateless cosmetic appearance feedback (`POST /api/v1/ai/feedback`).
    pub async fn request_ai_feedback(
        &self,
        req: &AiFeedbackRequest,
        byo_api_key: Option<&str>,
    ) -> Result<AiFeedbackResponse, LoupeError> {
        let url = self.endpoint("/api/v1/ai/feedback")?;
        let mut builder = self.apply_auth(self.http.post(url)).json(req);
        if let Some(key) = byo_api_key.map(str::trim).filter(|k| !k.is_empty()) {
            builder = builder.header("X-AI-Api-Key", key);
        }
        let resp = builder.send().await?;
        parse_json_response(resp).await
    }
}

/// Validate and normalize a user-entered server URL (adding trailing `/` for clean joins).
pub fn normalize_server_url(raw: &str) -> Result<Url, LoupeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LoupeError::InvalidServerUrl("server URL is empty".into()));
    }
    let mut url = Url::parse(trimmed)?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(LoupeError::InvalidServerUrl(format!(
                "unsupported scheme '{other}' (expected http or https)"
            )));
        }
    }
    if !url.path().ends_with('/') {
        let new_path = format!("{}/", url.path());
        url.set_path(&new_path);
    }
    Ok(url)
}

async fn ensure_success(resp: reqwest::Response) -> Result<reqwest::Response, LoupeError> {
    let status = resp.status();
    if status.is_success() || status == StatusCode::NO_CONTENT {
        Ok(resp)
    } else {
        let body = resp.text().await.unwrap_or_default();
        Err(LoupeError::ServerError {
            status: status.as_u16(),
            body,
        })
    }
}

async fn parse_json_response<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, LoupeError> {
    let resp = ensure_success(resp).await?;
    Ok(resp.json::<T>().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_custom_server_urls() {
        let u = normalize_server_url("https://loupe.example.com").unwrap();
        assert_eq!(u.as_str(), "https://loupe.example.com/");

        let client = LoupeServerClient::new("http://localhost:8000/").unwrap();
        assert_eq!(
            client.endpoint("/api/v1/capabilities").unwrap().as_str(),
            "http://localhost:8000/api/v1/capabilities"
        );
    }

    #[test]
    fn deserializes_status_and_ai_feedback_responses() {
        let st: StatusMessageResponse = serde_json::from_str(
            r#"{"status":"ok","detail":"If an account matches that email, a reset link was sent."}"#,
        )
        .unwrap();
        assert_eq!(st.status, "ok");

        let ai: AiFeedbackResponse = serde_json::from_str(
            r#"{"model":"gpt-4o-mini","summary":"Looks calm and even.","disclaimer":"Cosmetic appearance insights only.","stateless":true}"#,
        )
        .unwrap();
        assert!(ai.stateless);
        assert_eq!(ai.model, "gpt-4o-mini");
    }

    #[test]
    fn rejects_non_http_schemes() {
        let err = normalize_server_url("ftp://loupe.example.com").unwrap_err();
        assert!(matches!(err, LoupeError::InvalidServerUrl(_)));
    }

    #[test]
    fn deserializes_loupe_server_auth_response() {
        let raw = r#"{
            "user": {
                "id": "11111111-1111-1111-1111-111111111111",
                "email": "test@loupe.care",
                "display_name": "Test User",
                "role": "user",
                "subscription_tier": "free",
                "subscription_status": "none",
                "created_at": "2026-12-30T00:00:00Z"
            },
            "access_token": "acc.jwt.tok",
            "refresh_token": "ref.jwt.tok",
            "token_type": "bearer",
            "expires_in": 3600
        }"#;
        let parsed: AuthTokens = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.access_token, "acc.jwt.tok");
        assert_eq!(parsed.expires_in, Some(3600));
        assert_eq!(parsed.user.unwrap().email, "test@loupe.care");
    }

    #[test]
    fn deserializes_loupe_server_device_and_body_site() {
        let dev_raw = r#"{
            "id": "22222222-2222-2222-2222-222222222222",
            "serial_number": "LOUPE-D2-000001",
            "hw_rev": "Loupe-Main-RevE",
            "lcal_version": 1,
            "lcal_sha256": "abc123",
            "last_counter": 5,
            "firmware_version": "0.1.0",
            "nickname": "Bench Unit",
            "owner_user_id": "11111111-1111-1111-1111-111111111111",
            "claimed_at": "2026-12-30T00:01:00Z",
            "lifecycle_status": "active",
            "qc_passed": true,
            "created_at": "2026-12-30T00:00:00Z"
        }"#;
        let dev: DeviceSummary = serde_json::from_str(dev_raw).unwrap();
        assert_eq!(dev.serial_number, "LOUPE-D2-000001");
        assert_eq!(dev.last_counter, 5);

        let site_raw = r#"{
            "id": "33333333-3333-3333-3333-333333333333",
            "label": "Left Forearm",
            "notes": "Baseline spot",
            "created_at": "2026-12-30T00:02:00Z"
        }"#;
        let site: BodySiteSummary = serde_json::from_str(site_raw).unwrap();
        assert_eq!(site.label, "Left Forearm");
    }

    #[test]
    fn deserializes_loupe_server_capture_upload_and_results() {
        let upload_raw = r#"{
            "capture": {
                "id": "44444444-4444-4444-4444-444444444444",
                "user_id": "11111111-1111-1111-1111-111111111111",
                "device_id": "22222222-2222-2222-2222-222222222222",
                "body_site_id": "33333333-3333-3333-3333-333333333333",
                "capture_counter": 42,
                "captured_at_utc": "2026-12-30T00:03:00Z",
                "archive_storage_key": "captures/u/d/c.loupe",
                "archive_size_bytes": 123456,
                "archive_sha256": "deadbeef",
                "signature_verified": true,
                "telemetry_json": {"battery_mv": 4000},
                "created_at": "2026-12-30T00:03:01Z"
            },
            "job_id": 7,
            "analysis_result_id": "55555555-5555-5555-5555-555555555555"
        }"#;
        let upload: CaptureUploadResponse = serde_json::from_str(upload_raw).unwrap();
        assert_eq!(upload.job_id, 7);
        assert!(upload.capture.signature_verified);

        let results_raw = r#"{
            "capture": {
                "id": "44444444-4444-4444-4444-444444444444",
                "user_id": "11111111-1111-1111-1111-111111111111",
                "device_id": "22222222-2222-2222-2222-222222222222",
                "body_site_id": null,
                "capture_counter": 42,
                "captured_at_utc": "2026-12-30T00:03:00Z",
                "archive_storage_key": "captures/u/d/c.loupe",
                "archive_size_bytes": 123456,
                "archive_sha256": "deadbeef",
                "signature_verified": true,
                "telemetry_json": {},
                "created_at": "2026-12-30T00:03:01Z"
            },
            "results": [{
                "id": "55555555-5555-5555-5555-555555555555",
                "capture_id": "44444444-4444-4444-4444-444444444444",
                "pipeline_kind": "loupe_core_server",
                "pipeline_version": "0.1.0",
                "status": "completed",
                "metrics_json": {"erythema_index": 0.42},
                "artifacts_json": {"preview": "preview.png"},
                "ai_feedback_md": "Normal baseline.",
                "error_message": null,
                "created_at": "2026-12-30T00:03:01Z",
                "completed_at": "2026-12-30T00:03:05Z"
            }]
        }"#;
        let results: CaptureResultsResponse = serde_json::from_str(results_raw).unwrap();
        assert_eq!(results.results[0].status, "completed");
        assert_eq!(results.results[0].metrics_json["erythema_index"], 0.42);
    }

    #[test]
    fn unauthorized_error_helper_detects_401() {
        let err_401 = LoupeError::ServerError {
            status: 401,
            body: r#"{"detail":"Token expired"}"#.into(),
        };
        assert!(err_401.is_unauthorized());

        let err_403 = LoupeError::ServerError {
            status: 403,
            body: r#"{"detail":"Forbidden"}"#.into(),
        };
        assert!(!err_403.is_unauthorized());
    }

    #[tokio::test]
    async fn refresh_tokens_rotates_bearer_and_retries_after_401() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");

                let (status_line, body) = if first_line.starts_with("POST /api/v1/auth/refresh ") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"access_token":"fresh-access","refresh_token":"fresh-refresh","token_type":"bearer","expires_in":3600}"#,
                    )
                } else if first_line.starts_with("GET /api/v1/auth/me ")
                    && (req.contains("authorization: Bearer fresh-access")
                        || req.contains("Authorization: Bearer fresh-access"))
                {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"id":"11111111-1111-1111-1111-111111111111","email":"alice@loupe.care","display_name":"Alice","role":"user","subscription_tier":"free","subscription_status":"none","created_at":"2026-12-30T00:00:00Z"}"#,
                    )
                } else {
                    (
                        "HTTP/1.1 401 Unauthorized",
                        r#"{"detail":"Token expired"}"#,
                    )
                };

                let resp = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let mut client = LoupeServerClient::new(format!("http://{addr}"))
            .unwrap()
            .with_auth_token("expired-access");

        // Initial call fails with 401 Unauthorized
        let err = client.get_me().await.unwrap_err();
        assert!(err.is_unauthorized());

        // Refresh rotates both access and refresh tokens
        let rotated = client.refresh_tokens("old-refresh").await.unwrap();
        assert_eq!(rotated.access_token, "fresh-access");
        assert_eq!(rotated.refresh_token.as_deref(), Some("fresh-refresh"));
        assert_eq!(client.auth_token(), Some("fresh-access"));

        // Retried call succeeds with the rotated access token
        let me = client.get_me().await.unwrap();
        assert_eq!(me.email, "alice@loupe.care");

        server.await.unwrap();
    }
}
