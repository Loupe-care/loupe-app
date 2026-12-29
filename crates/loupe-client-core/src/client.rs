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
}

/// Response from `POST /api/v1/auth/login` or `POST /api/v1/auth/register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
}

#[derive(Debug, Serialize)]
struct AuthRequest<'a> {
    email: &'a str,
    password: &'a str,
}

/// Response from `POST /api/v1/devices/challenge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceChallenge {
    pub challenge_id: String,
    pub nonce_b64: String,
    pub expires_at: String,
}

/// Request payload for `POST /api/v1/devices/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceClaimRequest {
    pub challenge_id: String,
    pub device_cert: DeviceCert,
    pub counter: u64,
    pub sig_b64: String,
    pub nickname: Option<String>,
}

/// Device record returned by `GET /api/v1/devices` and `POST /api/v1/devices/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub id: String,
    pub serial: String,
    pub hw_rev: String,
    pub nickname: Option<String>,
    pub lcal_sha256: String,
    pub last_seen_counter: u64,
    pub claimed_at: Option<String>,
}

/// Capture metadata returned by `GET /api/v1/captures` and `POST /api/v1/captures`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSummary {
    pub id: String,
    pub device_serial: String,
    pub capture_counter: u64,
    pub captured_at_utc: String,
    pub verified: bool,
    pub status: String,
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
    pub async fn register(&mut self, email: &str, password: &str) -> Result<AuthTokens, LoupeError> {
        let url = self.endpoint("/api/v1/auth/register")?;
        let resp = self
            .http
            .post(url)
            .json(&AuthRequest { email, password })
            .send()
            .await?;
        let tokens: AuthTokens = parse_json_response(resp).await?;
        self.auth_token = Some(tokens.access_token.clone());
        Ok(tokens)
    }

    /// Sign in and cache the bearer access token (`POST /api/v1/auth/login`).
    pub async fn login(&mut self, email: &str, password: &str) -> Result<AuthTokens, LoupeError> {
        let url = self.endpoint("/api/v1/auth/login")?;
        let resp = self
            .http
            .post(url)
            .json(&AuthRequest { email, password })
            .send()
            .await?;
        let tokens: AuthTokens = parse_json_response(resp).await?;
        self.auth_token = Some(tokens.access_token.clone());
        Ok(tokens)
    }

    /// Request a fresh 32-byte device claiming challenge (`POST /api/v1/devices/challenge`).
    pub async fn request_device_challenge(&self) -> Result<DeviceChallenge, LoupeError> {
        let url = self.endpoint("/api/v1/devices/challenge")?;
        let resp = self.apply_auth(self.http.post(url)).send().await?;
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
    pub async fn unlink_device(&self, device_id: &str) -> Result<(), LoupeError> {
        let url = self.endpoint(&format!("/api/v1/devices/{device_id}/unlink"))?;
        let resp = self.apply_auth(self.http.post(url)).send().await?;
        ensure_success(resp).await?;
        Ok(())
    }

    /// Upload a signed `.loupe` capture archive (`POST /api/v1/captures`).
    pub async fn upload_capture(
        &self,
        filename: &str,
        archive_bytes: Vec<u8>,
    ) -> Result<CaptureSummary, LoupeError> {
        let url = self.endpoint("/api/v1/captures")?;
        let part = multipart::Part::bytes(archive_bytes)
            .file_name(filename.to_string())
            .mime_str("application/x-tar")?;
        let form = multipart::Form::new().part("file", part);
        let resp = self
            .apply_auth(self.http.post(url))
            .multipart(form)
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// List captures belonging to the authenticated user (`GET /api/v1/captures`).
    pub async fn list_captures(&self) -> Result<Vec<CaptureSummary>, LoupeError> {
        let url = self.endpoint("/api/v1/captures")?;
        let resp = self.apply_auth(self.http.get(url)).send().await?;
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
    fn rejects_non_http_schemes() {
        let err = normalize_server_url("ftp://loupe.example.com").unwrap_err();
        assert!(matches!(err, LoupeError::InvalidServerUrl(_)));
    }
}
