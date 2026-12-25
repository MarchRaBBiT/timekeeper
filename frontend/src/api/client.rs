use crate::api::types::*;
use crate::config;
use crate::utils::storage as storage_utils;
use chrono::NaiveDate;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use reqwest::{Client, StatusCode};
use std::cell::RefCell;
use uuid::Uuid;

#[cfg(all(test, not(target_arch = "wasm32")))]
use std::collections::HashMap;
#[cfg(all(test, not(target_arch = "wasm32")))]
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone)]
pub struct ApiClient {
    client: Client,
    base_url: Option<String>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    responder: Option<Arc<dyn TestResponder>>,
    #[cfg(all(test, not(target_arch = "wasm32")))]
    refresh_overrides: Arc<Mutex<Vec<Result<LoginResponse, ApiError>>>>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[derive(Clone)]
pub(crate) struct MockResponse {
    status: StatusCode,
    body: serde_json::Value,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl MockResponse {
    pub(crate) fn json(status: u16, body: serde_json::Value) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
            body,
        }
    }

    fn into_response(self) -> reqwest::Response {
        let body = serde_json::to_vec(&self.body).unwrap_or_default();
        let response = http::Response::builder()
            .status(self.status)
            .header("content-type", "application/json")
            .body(reqwest::Body::from(body))
            .unwrap();
        response.into()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) trait TestResponder: Send + Sync {
    fn respond(&self, request: &reqwest::Request) -> Result<MockResponse, ApiError>;
}

#[cfg(all(test, not(target_arch = "wasm32")))]
static MOCK_REGISTRY: OnceLock<Mutex<HashMap<String, Arc<dyn TestResponder>>>> = OnceLock::new();
thread_local! {
    static DEVICE_LABEL: RefCell<Option<String>> = const { RefCell::new(None) };
}

const PATH_SEGMENT_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

pub(super) fn encode_path_segment(value: &str) -> String {
    utf8_percent_encode(value, PATH_SEGMENT_ENCODE_SET).to_string()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn register_mock(base_url: String, responder: Arc<dyn TestResponder>) {
    let registry = MOCK_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = registry.lock() {
        guard.insert(base_url, responder);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn lookup_mock(base_url: &str) -> Option<Arc<dyn TestResponder>> {
    MOCK_REGISTRY
        .get()
        .and_then(|registry| registry.lock().ok())
        .and_then(|guard| guard.get(base_url).cloned())
}

impl ApiClient {
    const SESSION_EXPIRED_CODE: &'static str = "SESSION_EXPIRED";

    fn session_expired_error() -> String {
        rust_i18n::t!("api.errors.session_expired").into_owned()
    }

    fn generic_server_error() -> String {
        rust_i18n::t!("api.errors.generic_server").into_owned()
    }

    pub(super) fn parse_pii_masked_header(headers: &reqwest::header::HeaderMap) -> bool {
        headers
            .get("X-PII-Masked")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }

    pub(super) fn map_error_payload_parse_failure(error: reqwest::Error) -> ApiError {
        log::error!("Failed to parse error response payload: {}", error);
        ApiError::unknown(Self::generic_server_error())
    }

    pub fn new() -> Self {
        Self {
            client: Client::new(),
            base_url: None,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            responder: None,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            refresh_overrides: Arc::new(Mutex::new(Vec::new())),
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn new_with_base_url(base_url: &str) -> Self {
        Self {
            client: Client::new(),
            base_url: Some(base_url.to_string()),
            #[cfg(all(test, not(target_arch = "wasm32")))]
            responder: lookup_mock(base_url),
            #[cfg(all(test, not(target_arch = "wasm32")))]
            refresh_overrides: Arc::new(Mutex::new(Vec::new())),
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn queue_refresh_override(&self, result: Result<LoginResponse, ApiError>) {
        if let Ok(mut stack) = self.refresh_overrides.lock() {
            stack.push(result);
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn next_refresh_override(&self) -> Option<Result<LoginResponse, ApiError>> {
        self.refresh_overrides
            .lock()
            .ok()
            .and_then(|mut stack| stack.pop())
    }

    pub(super) async fn resolved_base_url(&self) -> String {
        if let Some(base) = &self.base_url {
            base.clone()
        } else {
            config::await_api_base_url().await
        }
    }

    pub(super) fn http_client(&self) -> &Client {
        &self.client
    }

    pub(super) async fn send_request(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ApiError> {
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(responder) = &self.responder {
            let request = builder
                .build()
                .map_err(|e| ApiError::unknown(format!("Failed to build request: {}", e)))?;
            let mock = responder.respond(&request)?;
            return Ok(mock.into_response());
        }

        builder
            .send()
            .await
            .map_err(|e| ApiError::request_failed(format!("Request failed: {}", e)))
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn with_credentials(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder.fetch_credentials_include()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_credentials(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder
    }

    pub(super) fn handle_unauthorized_status(status: StatusCode) {
        if status == StatusCode::UNAUTHORIZED {
            Self::redirect_to_login_if_needed();
        }
    }

    pub(super) async fn send_with_refresh<F>(
        &self,
        build_request: F,
    ) -> Result<reqwest::Response, ApiError>
    where
        F: Fn() -> Result<reqwest::RequestBuilder, ApiError>,
    {
        let response = self
            .send_request(Self::with_credentials(build_request()?))
            .await?;

        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }

        if self.refresh_token().await.is_ok() {
            let retry_response = self
                .send_request(Self::with_credentials(build_request()?))
                .await?;
            return Ok(retry_response);
        }

        Self::clear_auth_session();
        Self::handle_unauthorized_status(StatusCode::UNAUTHORIZED);
        Err(ApiError {
            error: Self::session_expired_error(),
            code: Self::SESSION_EXPIRED_CODE.to_string(),
            details: None,
        })
    }

    fn clear_auth_session() {
        DEVICE_LABEL.with(|cached| *cached.borrow_mut() = None);
        if let Ok(storage) = storage_utils::local_storage() {
            let _ = storage.remove_item("device_label");
        }
    }

    fn redirect_to_login_if_needed() {
        #[cfg(not(target_arch = "wasm32"))]
        {}

        #[cfg(target_arch = "wasm32")]
        if let Some(window) = web_sys::window() {
            let location = window.location();
            if let Ok(pathname) = location.pathname() {
                // Public paths where 401 is expected (not logged in) and should not trigger redirect
                let public_paths = ["/", "/login", "/forgot-password", "/reset-password"];
                if public_paths.contains(&pathname.as_str()) {
                    return;
                }
            }
            let _ = location.set_href("/login");
        }
    }

    pub async fn get_me(&self) -> Result<UserResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| Ok(self.client.get(format!("{}/auth/me", base_url))))
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn get_users(&self) -> Result<Vec<UserResponse>, ApiError> {
        self.get_users_with_policy()
            .await
            .map(|response| response.data)
    }

    pub async fn admin_attendance_report(
        &self,
        query: &timekeeper_contract::admin_attendance_report::AdminAttendanceReportQuery,
    ) -> Result<timekeeper_contract::admin_attendance_report::AdminAttendanceReportResponse, ApiError>
    {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/admin/attendance-report", base_url))
                    .query(query))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|error| ApiError::unknown(format!("Failed to parse response: {error}")))
        } else {
            let error = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn get_users_with_policy(
        &self,
    ) -> Result<PiiProtectedResponse<Vec<UserResponse>>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| Ok(self.client.get(format!("{}/admin/users", base_url))))
            .await?;

        let status = response.status();
        let pii_masked = Self::parse_pii_masked_header(response.headers());
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            let data = response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))?;
            Ok(PiiProtectedResponse { data, pii_masked })
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn create_user(&self, request: CreateUser) -> Result<UserResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/users", base_url))
                    .json(&request))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_reset_mfa(&self, user_id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_user_id = encode_path_segment(user_id);
        let resp = self
            .send_with_refresh(|| {
                Ok(self.client.post(format!(
                    "{}/admin/users/{}/reset-mfa",
                    base_url, encoded_user_id
                )))
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    /// Delete a user (soft delete by default, hard delete if `hard` is true).
    pub async fn admin_delete_user(&self, user_id: &str, hard: bool) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_user_id = encode_path_segment(user_id);
        let resp = self
            .send_with_refresh(|| {
                let mut request = self
                    .client
                    .delete(format!("{}/admin/users/{}", base_url, encoded_user_id));
                if hard {
                    request = request.query(&[("hard", "true")]);
                }
                Ok(request)
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_unlock_user(&self, user_id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_user_id = encode_path_segment(user_id);
        let resp = self
            .send_with_refresh(|| {
                Ok(self.client.post(format!(
                    "{}/admin/users/{}/unlock",
                    base_url, encoded_user_id
                )))
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    /// Get all archived users.
    pub async fn admin_get_archived_users(&self) -> Result<Vec<ArchivedUserResponse>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let resp = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/admin/archived-users", base_url)))
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            resp.json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    /// Restore an archived user.
    pub async fn admin_restore_archived_user(&self, user_id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_user_id = encode_path_segment(user_id);
        let resp = self
            .send_with_refresh(|| {
                Ok(self.client.post(format!(
                    "{}/admin/archived-users/{}/restore",
                    base_url, encoded_user_id
                )))
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    /// Permanently delete an archived user.
    pub async fn admin_delete_archived_user(&self, user_id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_user_id = encode_path_segment(user_id);
        let resp = self
            .send_with_refresh(|| {
                Ok(self.client.delete(format!(
                    "{}/admin/archived-users/{}",
                    base_url, encoded_user_id
                )))
            })
            .await?;
        let status = resp.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = resp
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_list_holidays(
        &self,
        page: i64,
        per_page: i64,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Result<AdminHolidayListResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let mut params = vec![
            ("type".to_string(), "public".to_string()),
            ("page".to_string(), page.to_string()),
            ("per_page".to_string(), per_page.to_string()),
        ];
        if let Some(from) = from {
            params.push(("from".into(), from.format("%Y-%m-%d").to_string()));
        }
        if let Some(to) = to {
            params.push(("to".into(), to.format("%Y-%m-%d").to_string()));
        }
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/admin/holidays", base_url))
                    .query(&params))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_create_holiday(
        &self,
        payload: &CreateHolidayRequest,
    ) -> Result<HolidayResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/holidays", base_url))
                    .json(payload))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_delete_holiday(&self, id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_id = encode_path_segment(id);
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .delete(format!("{}/admin/holidays/{}", base_url, encoded_id)))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn check_holiday(
        &self,
        date: chrono::NaiveDate,
    ) -> Result<HolidayCheckResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/holidays/check", base_url))
                    .query(&[("date", date.format("%Y-%m-%d").to_string())]))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn get_monthly_holidays(
        &self,
        year: i32,
        month: u32,
    ) -> Result<Vec<HolidayCalendarEntry>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/holidays/month", base_url))
                    .query(&[("year", year.to_string()), ("month", month.to_string())]))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_list_weekly_holidays(&self) -> Result<Vec<WeeklyHolidayResponse>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .get(format!("{}/admin/holidays/weekly", base_url)))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_create_weekly_holiday(
        &self,
        payload: &CreateWeeklyHolidayRequest,
    ) -> Result<WeeklyHolidayResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/holidays/weekly", base_url))
                    .json(payload))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_delete_weekly_holiday(&self, id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_id = encode_path_segment(id);
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .delete(format!("{}/admin/holidays/weekly/{}", base_url, encoded_id)))
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_fetch_google_holidays(
        &self,
        year: Option<i32>,
    ) -> Result<Vec<CreateHolidayRequest>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                let mut request = self
                    .client
                    .get(format!("{}/admin/holidays/google", base_url));
                if let Some(year) = year {
                    let params = [("year", year.to_string())];
                    request = request.query(&params);
                }
                Ok(request)
            })
            .await?;

        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn export_data_filtered_with_policy(
        &self,
        username: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<PiiProtectedResponse<serde_json::Value>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(u) = username {
            if !u.is_empty() {
                params.push(("username", u.to_string()));
            }
        }
        if let Some(f) = from {
            if !f.is_empty() {
                params.push(("from", f.to_string()));
            }
        }
        if let Some(t) = to {
            if !t.is_empty() {
                params.push(("to", t.to_string()));
            }
        }

        let response = self
            .send_with_refresh(|| {
                let mut request = self.client.get(format!("{}/admin/export", base_url));
                if !params.is_empty() {
                    request = request.query(&params);
                }
                Ok(request)
            })
            .await?;

        let status = response.status();
        let pii_masked = Self::parse_pii_masked_header(response.headers());
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            let data = response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))?;
            Ok(PiiProtectedResponse { data, pii_masked })
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn request_password_reset(&self, email: String) -> Result<MessageResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let request = RequestPasswordResetRequest { email };
        let response = self
            .send_request(
                self.client
                    .post(format!("{}/auth/request-password-reset", base_url))
                    .json(&request),
            )
            .await?;

        let status = response.status();
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    // ─── Department API ───────────────────────────────────────────────────────

    pub async fn admin_list_departments(&self) -> Result<Vec<DepartmentResponse>, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| Ok(self.client.get(format!("{}/admin/departments", base_url))))
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_create_department(
        &self,
        payload: &CreateDepartmentRequest,
    ) -> Result<DepartmentResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/departments", base_url))
                    .json(payload))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    #[allow(dead_code)]
    pub async fn admin_update_department(
        &self,
        id: &str,
        payload: &UpdateDepartmentRequest,
    ) -> Result<DepartmentResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_id = encode_path_segment(id);
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .put(format!("{}/admin/departments/{}", base_url, encoded_id))
                    .json(payload))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_delete_department(&self, id: &str) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_id = encode_path_segment(id);
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .delete(format!("{}/admin/departments/{}", base_url, encoded_id)))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    #[allow(dead_code)]
    pub async fn admin_assign_manager(
        &self,
        department_id: &str,
        user_id: &str,
    ) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_dept = encode_path_segment(department_id);
        let payload = AssignManagerRequest {
            user_id: user_id.to_string(),
        };
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!(
                        "{}/admin/departments/{}/managers",
                        base_url, encoded_dept
                    ))
                    .json(&payload))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    #[allow(dead_code)]
    pub async fn admin_remove_manager(
        &self,
        department_id: &str,
        user_id: &str,
    ) -> Result<(), ApiError> {
        let base_url = self.resolved_base_url().await;
        let encoded_dept = encode_path_segment(department_id);
        let encoded_user = encode_path_segment(user_id);
        let response = self
            .send_with_refresh(|| {
                Ok(self.client.delete(format!(
                    "{}/admin/departments/{}/managers/{}",
                    base_url, encoded_dept, encoded_user
                )))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            Ok(())
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    // ─── Bulk Import API ──────────────────────────────────────────────────────

    pub async fn admin_bulk_import_departments(
        &self,
        csv_data: String,
    ) -> Result<BulkImportResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let payload = BulkImportRequest { csv_data };
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/bulk-import/departments", base_url))
                    .json(&payload))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn admin_bulk_import_users(
        &self,
        csv_data: String,
    ) -> Result<BulkImportResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let payload = BulkImportRequest { csv_data };
        let response = self
            .send_with_refresh(|| {
                Ok(self
                    .client
                    .post(format!("{}/admin/bulk-import/users", base_url))
                    .json(&payload))
            })
            .await?;
        let status = response.status();
        Self::handle_unauthorized_status(status);
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }

    pub async fn reset_password(
        &self,
        token: String,
        new_password: String,
    ) -> Result<MessageResponse, ApiError> {
        let base_url = self.resolved_base_url().await;
        let request = ResetPasswordRequest {
            token,
            new_password,
        };
        let response = self
            .send_request(
                self.client
                    .post(format!("{}/auth/reset-password", base_url))
                    .json(&request),
            )
            .await?;

        let status = response.status();
        if status.is_success() {
            response
                .json()
                .await
                .map_err(|e| ApiError::unknown(format!("Failed to parse response: {}", e)))
        } else {
            let error: ApiError = response
                .json()
                .await
                .map_err(ApiClient::map_error_payload_parse_failure)?;
            Err(error)
        }
    }
}

pub(super) fn ensure_device_label() -> Result<String, ApiError> {
    let label = DEVICE_LABEL.with(|cached| {
        if let Some(existing) = cached.borrow().clone() {
            return existing;
        }

        let generated = format!("device-{}", Uuid::new_v4());
        *cached.borrow_mut() = Some(generated.clone());
        generated
    });

    Ok(label)
}

#[cfg(test)]
pub(crate) fn reset_device_label_for_test() {
    DEVICE_LABEL.with(|cached| *cached.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::helpers::set_test_locale;
    use wasm_bindgen_test::*;

    wasm_bindgen_test_configure!(run_in_browser);

    fn cleanup(keys: &[&str]) {
        reset_device_label_for_test();
        let store = storage_utils::local_storage().expect("local_storage available");
        for key in keys {
            let _ = store.remove_item(key);
        }
    }

    #[test]
    fn ensure_device_label_reuses_in_memory_value() {
        let first = ensure_device_label().expect("label generated");
        assert!(first.starts_with("device-"));
        let second = ensure_device_label().expect("label reused");
        assert_eq!(first, second);
    }

    #[test]
    fn internal_api_errors_resolve_from_the_active_locale() {
        let _locale = set_test_locale("en");

        assert_eq!(
            ApiClient::session_expired_error(),
            rust_i18n::t!("api.errors.session_expired")
        );
        assert_eq!(
            ApiClient::generic_server_error(),
            rust_i18n::t!("api.errors.generic_server")
        );
    }

    #[wasm_bindgen_test]
    fn ensure_device_label_uses_in_memory_cache() {
        cleanup(&["device_label"]);
        let store = storage_utils::local_storage().expect("local_storage available");
        let first = ensure_device_label().expect("label generated");
        assert!(first.starts_with("device-"));
        assert_eq!(store.get_item("device_label").unwrap(), None);
        let second = ensure_device_label().expect("label reused");
        assert_eq!(first, second);
        cleanup(&["device_label"]);
    }
}
