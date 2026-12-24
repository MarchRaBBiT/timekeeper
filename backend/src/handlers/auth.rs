use axum::{
    extract::{Extension, State},
    http::{header, header::USER_AGENT, HeaderMap, HeaderValue},
    Json,
};
use bb8_redis::redis;
use chrono::{DateTime, Utc};
use rand::Rng;
use serde_json::{json, Value};
use std::future::Future;
use std::net::IpAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use crate::{
    config::Config,
    error::AppError,
    middleware::request_id::RequestId,
    models::{
        active_session::ActiveSession,
        password_reset::{MessageResponse, RequestPasswordResetPayload, ResetPasswordPayload},
        user::{
            ChangePasswordRequest, LoginRequest, LoginResponse, MfaCodeRequest, MfaSetupResponse,
            MfaStatusResponse, UpdateProfile, User, UserResponse,
        },
    },
    repositories::{
        active_session,
        auth::{self as auth_repo, ActiveAccessToken, LockoutPolicy},
        password_reset as password_reset_repo, user as user_repo,
    },
    services::token_cache::TokenCacheServiceTrait,
    services::{
        audit_log::{AuditLogEntry, AuditLogServiceTrait},
        lockout_notification_queue::{enqueue_lockout_notification_job, LockoutNotificationJob},
    },
    state::AppState,
    types::UserId,
    utils::{
        cookies::{
            build_auth_cookie, build_clear_cookie, extract_cookie_value, CookieOptions,
            ACCESS_COOKIE_NAME, ACCESS_COOKIE_PATH, REFRESH_COOKIE_NAME, REFRESH_COOKIE_PATH,
        },
        email::EmailService,
        encryption::{decrypt_pii, encrypt_pii, hash_email},
        jwt::{
            create_access_token, create_refresh_token, decode_refresh_token, hash_refresh_token,
            verify_access_token, verify_refresh_token, Claims, RefreshToken,
        },
        mfa::{
            generate_otpauth_uri, generate_totp_secret, protect_totp_secret, recover_totp_secret,
            verify_totp_code,
        },
        password::{
            hash_password, password_matches_any, validate_password_complexity, verify_password,
        },
        security::generate_token,
    },
    validation::Validate,
};

pub type HandlerResult<T> = Result<T, AppError>;

const DUMMY_LOGIN_PASSWORD_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$SHjkBewYpN0AqfNJtz4BCQ$Q6EKet0GGAKSbQ5hQFsXf+6WG+AX8Z91wi5hlimtYew";
const LOGIN_FAILURE_JITTER_MIN_MS: u64 = 15;
const LOGIN_FAILURE_JITTER_MAX_MS: u64 = 35;
const LOGIN_FAILURE_REDIS_KEY_PREFIX: &str = "auth:login-failures:";
const PASSWORD_EXPIRY_WARNING_WINDOW_DAYS: i64 = 7;
const PASSWORD_CHANGE_CURRENT_PASSWORD_INCORRECT_CODE: &str =
    "PASSWORD_CHANGE_CURRENT_PASSWORD_INCORRECT";
const PASSWORD_CHANGE_MIN_LENGTH_CODE: &str = "PASSWORD_CHANGE_MIN_LENGTH";
const PASSWORD_CHANGE_UPPERCASE_CODE: &str = "PASSWORD_CHANGE_UPPERCASE";
const PASSWORD_CHANGE_LOWERCASE_CODE: &str = "PASSWORD_CHANGE_LOWERCASE";
const PASSWORD_CHANGE_NUMBER_CODE: &str = "PASSWORD_CHANGE_NUMBER";
const PASSWORD_CHANGE_SYMBOL_CODE: &str = "PASSWORD_CHANGE_SYMBOL";
const PASSWORD_CHANGE_TOO_COMMON_CODE: &str = "PASSWORD_CHANGE_TOO_COMMON";
const PASSWORD_CHANGE_MUST_DIFFER_CODE: &str = "PASSWORD_CHANGE_MUST_DIFFER";
const LOGIN_FAILURE_REDIS_SCRIPT: &str = r#"
local key = KEYS[1]
local threshold = tonumber(ARGV[1])
local ttl_ms = tonumber(ARGV[2])
local count = redis.call('INCR', key)
-- TTL is set only on the first failure, so the pre-threshold window is fixed.
if count == 1 then
  redis.call('PEXPIRE', key, ttl_ms)
end
if count >= threshold then
  redis.call('DEL', key)
  return {1, count}
end
return {0, count}
"#;

#[derive(Debug)]
pub struct AuthSession {
    pub access_token: String,
    pub refresh_token: String,
    pub user: UserResponse,
}

pub async fn login(
    State(state): State<AppState>,
    Extension(request_id): Extension<RequestId>,
    Extension(audit_log_service): Extension<Arc<dyn AuditLogServiceTrait>>,
    headers: HeaderMap,
    Json(payload): Json<LoginRequest>,
) -> HandlerResult<impl axum::response::IntoResponse> {
    payload.validate()?;

    let Some(mut user) = auth_repo::find_user_by_username(&state.write_pool, &payload.username)
        .await
        .map_err(|_| internal_error("Database error"))?
    else {
        verify_missing_user_login(&payload.password).await?;
        apply_login_failure_jitter().await;
        return Err(unauthorized("Invalid username or password"));
    };
    user.full_name = decrypt_pii(&user.full_name, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    user.email = decrypt_pii(&user.email, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    if let Some(secret) = user.mfa_secret.clone() {
        user.mfa_secret = Some(
            decrypt_pii(&secret, &state.config)
                .map_err(|_| internal_error("Failed to decrypt MFA secret"))?,
        );
    }

    let audit_context = AuditContext::new(Some(user.id), "user", &headers, Some(&request_id));
    let audit_actor_id = audit_context
        .actor_id
        .ok_or_else(|| internal_error("Missing audit actor ID"))?;
    let now = Utc::now();
    if user.locked_until.map(|until| until > now).unwrap_or(false) {
        record_login_audit_event(
            Some(audit_log_service.clone()),
            audit_context.clone(),
            "account_lockout",
            user.id,
            Some(json!({ "reason": "account_locked" })),
        );
        return Err(unauthorized("Invalid username or password"));
    }

    let login_result = process_login_for_user(
        user,
        payload,
        &state.config,
        {
            let pool = state.write_pool.clone();
            move |token| async move {
                persist_refresh_token(&pool, &token, "Failed to store refresh token").await
            }
        },
        {
            let pool = state.write_pool.clone();
            let cache = state.token_cache.clone();
            move |claims, context| async move {
                persist_active_access_token(&pool, &claims, context.clone()).await?;
                if let Some(cache) = cache {
                    let user_id = UserId::from_str(&claims.sub)
                        .map_err(|_| internal_error("Invalid user ID"))?;
                    let ttl = (claims.exp - Utc::now().timestamp()).max(0) as u64;
                    let _ = cache.cache_token(&claims.jti, user_id, ttl).await;
                }
                Ok(())
            }
        },
        {
            let pool = state.write_pool.clone();
            let cache = state.token_cache.clone();
            let config = state.config.clone();
            let audit_log_service = audit_log_service.clone();
            let audit_context = audit_context.clone();
            move |user_id, refresh_token, claims, device_label| async move {
                register_active_session(
                    &pool,
                    RegisterSessionParams {
                        token_cache: cache.as_ref(),
                        audit_log_service: Some(audit_log_service.clone()),
                        audit_context: audit_context.clone(),
                        config: &config,
                        user_id,
                        refresh_token,
                        claims,
                        device_label,
                        source: "login",
                    },
                )
                .await
            }
        },
    )
    .await;

    let session = match login_result {
        Ok(session) => {
            auth_repo::clear_login_failures(&state.write_pool, session.user.id)
                .await
                .map_err(|_| internal_error("Failed to clear login failure count"))?;
            clear_login_failure_cache(&state, session.user.id).await;
            session
        }
        Err(err) => {
            if should_track_login_failure(&err) {
                let failure_state = record_login_failure_state(&state, audit_actor_id, now)
                    .await
                    .map_err(|_| internal_error("Failed to update login failure state"))?;

                record_login_audit_event(
                    Some(audit_log_service.clone()),
                    audit_context.clone(),
                    "login_failure",
                    audit_actor_id,
                    Some(login_failure_audit_metadata(&failure_state)),
                );

                if failure_state.became_locked {
                    record_login_audit_event(
                        Some(audit_log_service.clone()),
                        audit_context.clone(),
                        "account_lockout",
                        audit_actor_id,
                        Some(json!({
                            "locked_until": failure_state.locked_until,
                        })),
                    );
                    if let Some(locked_until) = failure_state.locked_until {
                        enqueue_lockout_notification(
                            &state,
                            Some(audit_log_service.clone()),
                            audit_context.clone(),
                            audit_actor_id,
                            locked_until,
                        )
                        .await;
                    }
                }
            }
            return Err(genericize_login_error(err));
        }
    };

    let mut headers = HeaderMap::new();
    set_auth_cookies(&mut headers, &session, &state.config)?;
    Ok((headers, Json(LoginResponse { user: session.user })))
}

pub async fn refresh(
    State(state): State<AppState>,
    Extension(request_id): Extension<RequestId>,
    Extension(audit_log_service): Extension<Arc<dyn AuditLogServiceTrait>>,
    headers: HeaderMap,
    Json(payload): Json<serde_json::Value>,
) -> HandlerResult<impl axum::response::IntoResponse> {
    // CSRF: only required when the refresh token arrives via cookie (browser flow).
    // Programmatic clients that supply refresh_token in the JSON body are not
    // susceptible to cookie-based CSRF; the browser cannot inject a body payload.
    let cookie_header = cookie_header_value(&headers);
    let cookie_refresh = cookie_header.and_then(|v| extract_cookie_value(v, REFRESH_COOKIE_NAME));
    if cookie_refresh.is_some() {
        crate::utils::security::verify_request_origin(&headers, &state.config)?;
    }
    let refresh_token_str = cookie_refresh
        .or_else(|| {
            payload
                .get("refresh_token")
                .and_then(|v| v.as_str())
                .map(|v| v.to_string())
        })
        .ok_or_else(|| bad_request("Refresh token is required"))?;

    let (token_id, secret) = decode_refresh_token(&refresh_token_str)
        .map_err(|_| unauthorized("Invalid refresh token format"))?;

    let stored = auth_repo::fetch_valid_refresh_token(&state.write_pool, &token_id, Utc::now())
        .await
        .map_err(|_| internal_error("Database error"))?
        .ok_or_else(|| unauthorized("Invalid or expired refresh token"))?;

    if !verify_refresh_token(&secret, &stored.token_hash)
        .map_err(|_| internal_error("Verification error"))?
    {
        return Err(unauthorized("Invalid refresh token secret"));
    }

    let mut user = auth_repo::find_user_by_id(&state.write_pool, stored.user_id)
        .await
        .map_err(|_| internal_error("Database error"))?
        .ok_or_else(|| unauthorized("User not found"))?;
    user.full_name = decrypt_pii(&user.full_name, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    user.email = decrypt_pii(&user.email, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    if let Some(secret) = user.mfa_secret.clone() {
        user.mfa_secret = Some(
            decrypt_pii(&secret, &state.config)
                .map_err(|_| internal_error("Failed to decrypt MFA secret"))?,
        );
    }

    enforce_password_expiration(&user, &state.config)?;

    let session = create_auth_session(&user, &state.config).await?;

    let rt_data = session.refresh_token_data(state.config.refresh_token_expiration_days)?;
    let claims = session.access_claims(&state.config.jwt_secret)?;
    let access_expires_at = DateTime::<Utc>::from_timestamp(claims.exp, 0)
        .ok_or_else(|| internal_error("Token expiration overflow"))?;
    let previous_session =
        active_session::find_active_session_by_refresh_token_id(&state.write_pool, &stored.id)
            .await
            .map_err(|_| internal_error("Failed to fetch active session"))?;
    let previous_device_label = sanitize_device_label(
        previous_session
            .as_ref()
            .and_then(|session| session.device_label.clone()),
    );
    let previous_access_jti = previous_session
        .as_ref()
        .and_then(|session| session.access_jti.clone());
    let audit_context = AuditContext::new(Some(user.id), "user", &headers, Some(&request_id));
    let now = Utc::now();
    let refresh_access_context = format!("refresh_{}", stored.id);
    let access_token = ActiveAccessToken {
        jti: &claims.jti,
        user_id: user.id,
        expires_at: access_expires_at,
        context: Some(refresh_access_context.as_str()),
    };

    let refreshed_session_id = auth_repo::rotate_refresh_token(
        &state.write_pool,
        auth_repo::RefreshRotationParams {
            stored_refresh_token_id: &stored.id,
            stored_refresh_token_hash: &stored.token_hash,
            new_refresh_token: &rt_data,
            new_access_token: &access_token,
            previous_device_label: previous_device_label.as_deref(),
            refreshed_at: now,
        },
    )
    .await?;

    let Some(refreshed_session) = refreshed_session_id else {
        return Err(unauthorized("Invalid or already-rotated refresh token"));
    };

    record_session_audit_event(
        Some(audit_log_service.clone()),
        audit_context.clone(),
        "session_create",
        Some(refreshed_session.active_session_id),
        Some(json!({
            "source": "refresh",
            "device_label": previous_device_label
        })),
    );

    enforce_session_limit(
        &state.write_pool,
        state.token_cache.as_ref(),
        Some(audit_log_service.clone()),
        audit_context,
        &state.config,
        user.id,
    )
    .await?;

    if let Some(access_jti) = previous_access_jti.as_deref() {
        if let Err(err) =
            auth_repo::delete_active_access_token_by_jti(&state.write_pool, access_jti).await
        {
            tracing::warn!(
                error = %err,
                access_jti = %access_jti,
                "Failed to revoke previous access token after successful refresh rotation"
            );
        }
        if let Some(cache) = &state.token_cache {
            let _ = cache.invalidate_token(access_jti).await;
        }
    }

    if let Some(cache) = &state.token_cache {
        let user_id =
            UserId::from_str(&claims.sub).map_err(|_| internal_error("Invalid user ID"))?;
        let ttl = (claims.exp - Utc::now().timestamp()).max(0) as u64;
        let _ = cache.cache_token(&claims.jti, user_id, ttl).await;
    }

    let mut headers = HeaderMap::new();
    set_auth_cookies(&mut headers, &session, &state.config)?;
    Ok((headers, Json(LoginResponse { user: session.user })))
}

pub async fn logout(
    State(state): State<AppState>,
    Extension(user): Extension<User>,
    Extension(claims): Extension<Claims>,
    Extension(request_id): Extension<RequestId>,
    Extension(audit_log_service): Extension<Arc<dyn AuditLogServiceTrait>>,
    headers: HeaderMap,
    Json(payload): Json<serde_json::Value>,
) -> HandlerResult<impl axum::response::IntoResponse> {
    let all = payload
        .get("all")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if all {
        let sessions = active_session::list_active_sessions_for_user(&state.write_pool, user.id)
            .await
            .map_err(|_| internal_error("Failed to list active sessions"))?;
        auth_repo::delete_refresh_tokens_for_user(&state.write_pool, user.id)
            .await
            .map_err(|_| internal_error("Failed to revoke tokens"))?;
        auth_repo::delete_active_access_tokens_for_user(&state.write_pool, user.id)
            .await
            .map_err(|_| internal_error("Failed to revoke access tokens"))?;
        active_session::delete_active_sessions_for_user(&state.write_pool, user.id)
            .await
            .map_err(|_| internal_error("Failed to revoke active sessions"))?;

        if let Some(cache) = &state.token_cache {
            let _ = cache.invalidate_user_tokens(user.id).await;
        }
        let audit_context = AuditContext::new(Some(user.id), "user", &headers, Some(&request_id));
        for session in sessions {
            record_session_audit_event(
                Some(audit_log_service.clone()),
                audit_context.clone(),
                "session_destroy",
                Some(session.id),
                Some(json!({ "reason": "logout_all" })),
            );
        }
        let mut response_headers = HeaderMap::new();
        clear_auth_cookies(&mut response_headers, &state.config)?;
        return Ok((
            response_headers,
            Json(json!({"message":"Logged out from all devices"})),
        ));
    }

    if let Some(rt_str) = payload
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
        .or_else(|| {
            cookie_header_value(&headers)
                .and_then(|value| extract_cookie_value(value, REFRESH_COOKIE_NAME))
        })
    {
        if let Ok((token_id, _)) = decode_refresh_token(&rt_str) {
            auth_repo::delete_refresh_token_by_id(&state.write_pool, &token_id)
                .await
                .map_err(|_| internal_error("Failed to revoke token"))?;
        }
    }

    let session = active_session::find_active_session_by_access_jti(&state.write_pool, &claims.jti)
        .await
        .map_err(|_| internal_error("Failed to fetch active session"))?;

    auth_repo::delete_active_access_token_by_jti(&state.write_pool, &claims.jti)
        .await
        .map_err(|_| internal_error("Failed to revoke access token"))?;

    active_session::delete_active_session_by_access_jti(&state.write_pool, &claims.jti)
        .await
        .map_err(|_| internal_error("Failed to revoke active session"))?;

    if let Some(cache) = &state.token_cache {
        let _ = cache.invalidate_token(&claims.jti).await;
    }
    if let Some(session) = session {
        let audit_context = AuditContext::new(Some(user.id), "user", &headers, Some(&request_id));
        record_session_audit_event(
            Some(audit_log_service.clone()),
            audit_context,
            "session_destroy",
            Some(session.id),
            Some(json!({ "reason": "logout" })),
        );
    }
    let mut response_headers = HeaderMap::new();
    clear_auth_cookies(&mut response_headers, &state.config)?;
    Ok((response_headers, Json(json!({"message":"Logged out"}))))
}

pub async fn me(
    State(state): State<AppState>,
    Extension(user): Extension<User>,
) -> HandlerResult<Json<UserResponse>> {
    Ok(Json(build_user_response(user, &state.config)?))
}

pub async fn mfa_status(
    Extension(user): Extension<User>,
) -> HandlerResult<Json<MfaStatusResponse>> {
    Ok(Json(MfaStatusResponse {
        enabled: user.is_mfa_enabled(),
        pending: user.has_pending_mfa(),
    }))
}

pub async fn update_profile(
    State(state): State<AppState>,
    Extension(user): Extension<User>,
    Json(payload): Json<UpdateProfile>,
) -> HandlerResult<Json<UserResponse>> {
    payload.validate()?;

    let email_change_requested = payload
        .email
        .as_ref()
        .map(|email| email != &user.email)
        .unwrap_or(false);

    if email_change_requested {
        let current_password = payload
            .current_password
            .as_deref()
            .ok_or_else(|| bad_request("Current password is required to change email"))?;
        ensure_password_matches(
            current_password,
            &user.password_hash,
            "Current password is incorrect",
            None,
        )
        .await?;
    }

    if let Some(ref email) = payload.email {
        let email_hash = hash_email(email, &state.config);
        let email_exists = user_repo::email_exists_for_other_user(
            &state.write_pool,
            &email_hash,
            &user.id.to_string(),
        )
        .await
        .map_err(|_| internal_error("Database error"))?;

        if email_exists {
            return Err(bad_request("Email already in use"));
        }
    }

    let full_name = payload.full_name.unwrap_or(user.full_name);
    let email = payload.email.unwrap_or(user.email);
    let encrypted_full_name = encrypt_pii(&full_name, &state.config)
        .map_err(|_| internal_error("Failed to encrypt full_name"))?;
    let encrypted_email = encrypt_pii(&email, &state.config)
        .map_err(|_| internal_error("Failed to encrypt email"))?;
    let email_hash = hash_email(&email, &state.config);

    let updated_user = user_repo::update_profile(
        &state.write_pool,
        &user.id.to_string(),
        &encrypted_full_name,
        &encrypted_email,
        &email_hash,
    )
    .await
    .map_err(|_| internal_error("Failed to update profile"))?;
    let mut updated_user = updated_user;
    updated_user.full_name = decrypt_pii(&updated_user.full_name, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    updated_user.email = decrypt_pii(&updated_user.email, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    Ok(Json(build_user_response(updated_user, &state.config)?))
}

async fn begin_mfa_setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<User>,
) -> HandlerResult<Json<MfaSetupResponse>> {
    crate::utils::security::verify_request_origin(&headers, &state.config)?;
    let response = begin_mfa_enrollment(&state.write_pool, &state.config, &user).await?;
    Ok(Json(response))
}

pub async fn mfa_register(
    state: State<AppState>,
    headers: HeaderMap,
    user: Extension<User>,
) -> HandlerResult<Json<MfaSetupResponse>> {
    begin_mfa_setup(state, headers, user).await
}

pub async fn mfa_setup(
    state: State<AppState>,
    headers: HeaderMap,
    user: Extension<User>,
) -> HandlerResult<Json<MfaSetupResponse>> {
    begin_mfa_setup(state, headers, user).await
}

pub async fn mfa_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<User>,
    Json(payload): Json<MfaCodeRequest>,
) -> HandlerResult<Json<Value>> {
    crate::utils::security::verify_request_origin(&headers, &state.config)?;
    let secret = user
        .mfa_secret
        .as_ref()
        .ok_or_else(|| bad_request("MFA setup not initiated"))
        .and_then(|stored| {
            recover_totp_secret(stored, &state.config)
                .map_err(|_| internal_error("Failed to decrypt MFA secret"))
        })?;

    let code = payload.code.trim().to_string();
    if !verify_totp_code(&secret, &code).map_err(|_| internal_error("MFA verification error"))? {
        return Err(unauthorized("Invalid MFA code"));
    }

    let now = Utc::now();
    if !user_repo::enable_mfa(&state.write_pool, &user.id.to_string(), now)
        .await
        .map_err(|_| internal_error("Failed to enable MFA"))?
    {
        return Err(internal_error("Failed to enable MFA"));
    }

    auth_repo::delete_refresh_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke refresh tokens"))?;
    auth_repo::delete_active_access_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke access tokens"))?;

    if let Some(cache) = &state.token_cache {
        let _ = cache.invalidate_user_tokens(user.id).await;
    }

    Ok(Json(json!({"message": "MFA enabled"})))
}

pub async fn mfa_disable(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<User>,
    Json(payload): Json<MfaCodeRequest>,
) -> HandlerResult<Json<Value>> {
    crate::utils::security::verify_request_origin(&headers, &state.config)?;
    if !user.is_mfa_enabled() {
        return Err(bad_request("MFA is not enabled"));
    }

    let secret = user
        .mfa_secret
        .as_ref()
        .ok_or_else(|| internal_error("MFA secret missing"))
        .and_then(|stored| {
            recover_totp_secret(stored, &state.config)
                .map_err(|_| internal_error("Failed to decrypt MFA secret"))
        })?;

    let code = payload.code.trim().to_string();
    if !verify_totp_code(&secret, &code).map_err(|_| internal_error("MFA verification error"))? {
        return Err(unauthorized("Invalid MFA code"));
    }

    if !user_repo::disable_mfa(&state.write_pool, &user.id.to_string())
        .await
        .map_err(|_| internal_error("Failed to disable MFA"))?
    {
        return Err(internal_error("Failed to disable MFA"));
    }

    auth_repo::delete_refresh_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke refresh tokens"))?;
    auth_repo::delete_active_access_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke access tokens"))?;

    if let Some(cache) = &state.token_cache {
        let _ = cache.invalidate_user_tokens(user.id).await;
    }

    Ok(Json(json!({"message": "MFA disabled"})))
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<User>,
    Json(payload): Json<ChangePasswordRequest>,
) -> HandlerResult<Json<Value>> {
    crate::utils::security::verify_request_origin(&headers, &state.config)?;
    payload.validate()?;
    validate_password_complexity(&payload.new_password, &state.config)
        .map_err(map_change_password_policy_error)?;
    if payload.new_password == payload.current_password {
        return Err(bad_request_with_code(
            "New password must differ from current password",
            PASSWORD_CHANGE_MUST_DIFFER_CODE,
        ));
    }

    ensure_password_matches(
        &payload.current_password,
        &user.password_hash,
        "Current password is incorrect",
        Some(PASSWORD_CHANGE_CURRENT_PASSWORD_INCORRECT_CODE),
    )
    .await?;

    ensure_password_not_reused(
        &state.write_pool,
        user.id,
        &payload.new_password,
        &user.password_hash,
        state.config.password_history_count,
    )
    .await?;

    let new_hash = tokio::task::spawn_blocking({
        let password = payload.new_password.clone();
        move || hash_password(&password)
    })
    .await
    .map_err(|_| internal_error("Hashing task failed"))?
    .map_err(|_| internal_error("Failed to hash password"))?;

    auth_repo::update_user_password(
        &state.write_pool,
        user.id,
        &new_hash,
        &user.password_hash,
        state.config.password_history_count,
    )
    .await
    .map_err(|_| internal_error("Failed to update password"))?;

    auth_repo::delete_refresh_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke sessions after password change"))?;
    auth_repo::delete_active_access_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke access tokens"))?;

    if let Some(cache) = &state.token_cache {
        let _ = cache.invalidate_user_tokens(user.id).await;
    }

    Ok(Json(json!({"message": "Password changed successfully"})))
}

pub async fn request_password_reset(
    State(state): State<AppState>,
    Json(payload): Json<RequestPasswordResetPayload>,
) -> HandlerResult<impl axum::response::IntoResponse> {
    payload.validate()?;

    let email_hash = hash_email(&payload.email, &state.config);
    let user_opt = auth_repo::find_user_by_email_hash(&state.write_pool, &email_hash)
        .await
        .map_err(|_| internal_error("Database error"))?;

    if let Some(user) = user_opt {
        let resolved_email =
            decrypt_pii(&user.email, &state.config).unwrap_or_else(|_| payload.email.clone());
        let token = generate_token(32);
        password_reset_repo::create_password_reset(&state.write_pool, user.id, &token)
            .await
            .map_err(|_| internal_error("Failed to create password reset"))?;

        let email_service =
            EmailService::new().map_err(|_| internal_error("Email service error"))?;
        if let Err(e) = email_service.send_password_reset_email(&resolved_email, &token) {
            tracing::error!("Failed to send password reset email: {:?}", e);
        }
    }

    Ok(Json(MessageResponse {
        message: "If the email exists, a password reset link has been sent".to_string(),
    }))
}

pub async fn reset_password(
    State(state): State<AppState>,
    Json(payload): Json<ResetPasswordPayload>,
) -> HandlerResult<impl axum::response::IntoResponse> {
    payload.validate()?;
    validate_password_complexity(&payload.new_password, &state.config)
        .map_err(|e| bad_request(e.to_string()))?;

    let reset_record =
        password_reset_repo::find_valid_reset_by_token(&state.write_pool, &payload.token)
            .await
            .map_err(|_| internal_error("Database error"))?
            .ok_or_else(|| bad_request("Invalid or expired reset token"))?;

    let mut user = auth_repo::find_user_by_id(&state.write_pool, reset_record.user_id)
        .await
        .map_err(|_| internal_error("Database error"))?
        .ok_or_else(|| bad_request("User not found"))?;
    user.full_name = decrypt_pii(&user.full_name, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;
    user.email = decrypt_pii(&user.email, &state.config)
        .map_err(|_| internal_error("Failed to decrypt user profile"))?;

    ensure_password_not_reused(
        &state.write_pool,
        user.id,
        &payload.new_password,
        &user.password_hash,
        state.config.password_history_count,
    )
    .await?;

    let new_password_hash = tokio::task::spawn_blocking({
        let password = payload.new_password.clone();
        move || hash_password(&password)
    })
    .await
    .map_err(|_| internal_error("Task join error"))?
    .map_err(|_| internal_error("Failed to hash password"))?;

    let consumed_reset =
        password_reset_repo::consume_valid_reset_by_token(&state.write_pool, &payload.token)
            .await
            .map_err(|_| internal_error("Database error"))?
            .ok_or_else(|| bad_request("Invalid or already-used reset token"))?;

    if consumed_reset.user_id != user.id {
        return Err(internal_error("Password reset token user mismatch"));
    }

    let user = auth_repo::update_user_password(
        &state.write_pool,
        user.id,
        &new_password_hash,
        &user.password_hash,
        state.config.password_history_count,
    )
    .await
    .map_err(|_| internal_error("Failed to update password"))?;

    password_reset_repo::invalidate_unused_tokens_for_user(
        &state.write_pool,
        user.id,
        Some(&consumed_reset.id),
    )
    .await
    .map_err(|_| internal_error("Failed to invalidate other reset tokens"))?;

    auth_repo::delete_refresh_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke refresh tokens"))?;

    auth_repo::delete_active_access_tokens_for_user(&state.write_pool, user.id)
        .await
        .map_err(|_| internal_error("Failed to revoke access tokens"))?;

    if let Some(cache) = &state.token_cache {
        let _ = cache.invalidate_user_tokens(user.id).await;
    }

    let email_service = EmailService::new().map_err(|_| internal_error("Email service error"))?;
    if let Err(e) = email_service.send_password_changed_notification(&user.email, &user.username) {
        tracing::error!("Failed to send password changed notification: {:?}", e);
    }

    Ok(Json(MessageResponse {
        message: "Password has been reset successfully".to_string(),
    }))
}

// Helper methods

async fn create_auth_session(user: &User, config: &Config) -> HandlerResult<AuthSession> {
    let (access_token, _) = create_access_token(
        user.id.to_string(),
        user.username.clone(),
        user.role.as_str().to_string(),
        &config.jwt_secret,
        config.jwt_expiration_hours,
    )
    .map_err(|_| internal_error("Failed to create access token"))?;

    let refresh_token =
        create_refresh_token(user.id.to_string(), config.refresh_token_expiration_days)
            .map_err(|_| internal_error("Failed to create refresh token"))?
            .encoded();

    Ok(AuthSession {
        access_token,
        refresh_token,
        user: build_user_response(user.clone(), config)?,
    })
}

async fn begin_mfa_enrollment(
    pool: &sqlx::PgPool,
    config: &Config,
    user: &User,
) -> HandlerResult<MfaSetupResponse> {
    if user.is_mfa_enabled() {
        return Err(bad_request("MFA already enabled"));
    }

    let secret = generate_totp_secret();
    let otpauth_url = generate_otpauth_uri(&config.mfa_issuer, &user.username, &secret)
        .map_err(|_| internal_error("Failed to issue MFA secret"))?;

    let protected_secret = protect_totp_secret(&secret, config)
        .map_err(|_| internal_error("Failed to encrypt MFA secret"))?;

    if !user_repo::set_mfa_secret(pool, &user.id.to_string(), &protected_secret, Utc::now())
        .await
        .map_err(|_| internal_error("Failed to persist MFA secret"))?
    {
        return Err(internal_error("Failed to persist MFA secret"));
    }

    Ok(MfaSetupResponse {
        secret,
        otpauth_url,
    })
}

pub async fn process_login_for_user<PF, AF, SF, PFut, AFut, SFut>(
    user: User,
    payload: LoginRequest,
    config: &Config,
    persist_refresh_token: PF,
    persist_active_access_token: AF,
    persist_active_session: SF,
) -> HandlerResult<AuthSession>
where
    PF: FnOnce(RefreshToken) -> PFut,
    PFut: Future<Output = HandlerResult<()>>,
    AF: FnOnce(Claims, Option<String>) -> AFut,
    AFut: Future<Output = HandlerResult<()>>,
    SF: FnOnce(UserId, RefreshToken, Claims, Option<String>) -> SFut,
    SFut: Future<Output = HandlerResult<()>>,
{
    ensure_password_matches(
        &payload.password,
        &user.password_hash,
        "Invalid username or password",
        None,
    )
    .await?;
    enforce_mfa(&user, payload.totp_code.as_deref(), config)?;
    enforce_password_expiration(&user, config)?;

    let (access_token, claims) = create_access_token(
        user.id.to_string(),
        user.username.clone(),
        user.role.as_str().to_string(),
        &config.jwt_secret,
        config.jwt_expiration_hours,
    )
    .map_err(|_| internal_error("Token creation error"))?;

    let refresh_token_data =
        create_refresh_token(user.id.to_string(), config.refresh_token_expiration_days)
            .map_err(|_| internal_error("Refresh token creation error"))?;
    let refresh_token = refresh_token_data.encoded();

    persist_refresh_token(refresh_token_data.clone()).await?;
    let context = payload
        .device_label
        .clone()
        .map(|label| label.trim().to_string());
    persist_active_access_token(claims.clone(), context.clone()).await?;
    persist_active_session(user.id, refresh_token_data, claims, context).await?;

    let response = AuthSession {
        access_token,
        refresh_token,
        user: build_user_response(user, config)?,
    };

    Ok(response)
}

async fn persist_refresh_token(
    pool: &sqlx::PgPool,
    token: &RefreshToken,
    error_message: &'static str,
) -> HandlerResult<()> {
    auth_repo::insert_refresh_token(pool, token)
        .await
        .map_err(|_| internal_error(error_message))
}

fn sanitize_device_label(label: Option<String>) -> Option<String> {
    label.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(128).collect::<String>())
        }
    })
}

async fn persist_active_access_token(
    pool: &sqlx::PgPool,
    claims: &Claims,
    context: Option<String>,
) -> HandlerResult<()> {
    let expires_at = DateTime::<Utc>::from_timestamp(claims.exp, 0)
        .ok_or_else(|| internal_error("Token expiration overflow"))?;

    auth_repo::cleanup_expired_access_tokens(pool)
        .await
        .map_err(|_| internal_error("Failed to cleanup expired tokens"))?;

    let sanitized_context = sanitize_device_label(context);
    let user_id =
        UserId::from_str(&claims.sub).map_err(|_| internal_error("Invalid user ID in claims"))?;
    let token = ActiveAccessToken {
        jti: &claims.jti,
        user_id,
        expires_at,
        context: sanitized_context.as_deref(),
    };
    auth_repo::insert_active_access_token(pool, &token)
        .await
        .map_err(|_| internal_error("Failed to register access token"))
}

struct RegisterSessionParams<'a> {
    token_cache: Option<&'a Arc<dyn TokenCacheServiceTrait>>,
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    audit_context: AuditContext,
    config: &'a Config,
    user_id: UserId,
    refresh_token: RefreshToken,
    claims: Claims,
    device_label: Option<String>,
    source: &'static str,
}

async fn register_active_session(
    pool: &sqlx::PgPool,
    params: RegisterSessionParams<'_>,
) -> HandlerResult<()> {
    let RegisterSessionParams {
        token_cache,
        audit_log_service,
        audit_context,
        config,
        user_id,
        refresh_token,
        claims,
        device_label,
        source,
    } = params;
    let device_label = sanitize_device_label(device_label);
    let session = active_session::create_active_session(
        pool,
        user_id,
        &refresh_token.id,
        &claims.jti,
        device_label.as_deref(),
        refresh_token.expires_at,
    )
    .await
    .map_err(|_| internal_error("Failed to create active session"))?;

    record_session_audit_event(
        audit_log_service.clone(),
        audit_context.clone(),
        "session_create",
        Some(session.id),
        Some(json!({
            "source": source,
            "device_label": device_label
        })),
    );

    enforce_session_limit(
        pool,
        token_cache,
        audit_log_service,
        audit_context,
        config,
        user_id,
    )
    .await?;
    Ok(())
}

async fn enforce_session_limit(
    pool: &sqlx::PgPool,
    token_cache: Option<&Arc<dyn TokenCacheServiceTrait>>,
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    audit_context: AuditContext,
    config: &Config,
    user_id: UserId,
) -> HandlerResult<()> {
    let limit = config.max_concurrent_sessions as usize;
    if limit == 0 {
        return Ok(());
    }

    let sessions = active_session::list_active_sessions_for_user(pool, user_id)
        .await
        .map_err(|_| internal_error("Failed to list active sessions"))?;

    if sessions.len() <= limit {
        return Ok(());
    }

    for session in sessions.iter().skip(limit) {
        revoke_active_session(pool, token_cache, session).await?;
        record_session_audit_event(
            audit_log_service.clone(),
            audit_context.clone(),
            "session_destroy",
            Some(session.id.clone()),
            Some(json!({
                "reason": "max_concurrent_sessions",
                "limit": config.max_concurrent_sessions
            })),
        );
    }

    Ok(())
}

async fn revoke_active_session(
    pool: &sqlx::PgPool,
    token_cache: Option<&Arc<dyn TokenCacheServiceTrait>>,
    session: &ActiveSession,
) -> HandlerResult<()> {
    if let Some(access_jti) = session.access_jti.as_deref() {
        auth_repo::delete_active_access_token_by_jti(pool, access_jti)
            .await
            .map_err(|_| internal_error("Failed to revoke access token"))?;
        if let Some(cache) = token_cache {
            let _ = cache.invalidate_token(access_jti).await;
        }
    }

    auth_repo::delete_refresh_token_by_id(pool, &session.refresh_token_id)
        .await
        .map_err(|_| internal_error("Failed to revoke refresh token"))?;

    Ok(())
}

#[derive(Clone)]
struct AuditContext {
    actor_id: Option<UserId>,
    actor_type: String,
    ip: Option<String>,
    user_agent: Option<String>,
    request_id: Option<String>,
}

impl AuditContext {
    fn new(
        actor_id: Option<UserId>,
        actor_type: &str,
        headers: &HeaderMap,
        request_id: Option<&RequestId>,
    ) -> Self {
        Self {
            actor_id,
            actor_type: actor_type.to_string(),
            ip: extract_ip(headers),
            user_agent: extract_user_agent(headers),
            request_id: request_id.map(|id| id.0.clone()),
        }
    }
}

fn record_session_audit_event(
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    context: AuditContext,
    event_type: &'static str,
    session_id: Option<String>,
    metadata: Option<Value>,
) {
    let Some(audit_log_service) = audit_log_service else {
        return;
    };
    let entry = AuditLogEntry {
        occurred_at: Utc::now(),
        actor_id: context.actor_id,
        actor_type: context.actor_type,
        event_type: event_type.to_string(),
        target_type: Some("session".to_string()),
        target_id: session_id,
        result: "success".to_string(),
        error_code: None,
        metadata,
        ip: context.ip,
        user_agent: context.user_agent,
        request_id: context.request_id,
    };

    tokio::spawn(async move {
        if let Err(err) = audit_log_service.record_event(entry).await {
            tracing::warn!(
                error = ?err,
                event_type = %event_type,
                "Failed to record session audit log"
            );
        }
    });
}

fn extract_ip(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_ip_from_header_value)
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .and_then(parse_ip_from_header_value)
        })
}

fn parse_ip_from_header_value(value: &str) -> Option<String> {
    value
        .split(',')
        .next()
        .map(str::trim)
        .filter(|ip| !ip.is_empty())
        .and_then(|ip| ip.parse::<IpAddr>().ok())
        .map(|ip| ip.to_string())
}

fn extract_user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|agent| agent.trim().to_string())
        .filter(|agent| !agent.is_empty())
}

impl AuthSession {
    pub fn access_claims(&self, secret: &str) -> HandlerResult<Claims> {
        verify_access_token(&self.access_token, secret)
            .map_err(|_| internal_error("Failed to decode access token"))
    }

    pub fn refresh_token_data(&self, expiration_days: u64) -> HandlerResult<RefreshToken> {
        let (token_id, secret) = decode_refresh_token(&self.refresh_token)
            .map_err(|_| internal_error("Invalid refresh token format"))?;
        let token_hash = hash_refresh_token(&secret)
            .map_err(|_| internal_error("Failed to hash refresh token"))?;
        let expires_at = Utc::now()
            .checked_add_signed(chrono::Duration::days(expiration_days as i64))
            .ok_or_else(|| internal_error("Refresh token expiration overflow"))?;
        Ok(RefreshToken {
            id: token_id,
            user_id: self.user.id.to_string(),
            secret,
            token_hash,
            expires_at,
        })
    }
}

fn set_auth_cookies(
    headers: &mut HeaderMap,
    session: &AuthSession,
    config: &Config,
) -> HandlerResult<()> {
    let options = CookieOptions {
        secure: config.cookie_secure,
        same_site: config.cookie_same_site,
    };
    let access_max_age = std::time::Duration::from_secs(config.jwt_expiration_hours * 3600);
    let refresh_max_age =
        std::time::Duration::from_secs(config.refresh_token_expiration_days * 24 * 60 * 60);
    let access_cookie = build_auth_cookie(
        ACCESS_COOKIE_NAME,
        &session.access_token,
        access_max_age,
        ACCESS_COOKIE_PATH,
        options,
    );
    let refresh_cookie = build_auth_cookie(
        REFRESH_COOKIE_NAME,
        &session.refresh_token,
        refresh_max_age,
        REFRESH_COOKIE_PATH,
        options,
    );
    append_cookies(headers, &access_cookie, &refresh_cookie)
}

fn clear_auth_cookies(headers: &mut HeaderMap, config: &Config) -> HandlerResult<()> {
    let options = CookieOptions {
        secure: config.cookie_secure,
        same_site: config.cookie_same_site,
    };
    let access_cookie = build_clear_cookie(ACCESS_COOKIE_NAME, ACCESS_COOKIE_PATH, options);
    let refresh_cookie = build_clear_cookie(REFRESH_COOKIE_NAME, REFRESH_COOKIE_PATH, options);
    append_cookies(headers, &access_cookie, &refresh_cookie)
}

fn append_cookies(headers: &mut HeaderMap, access: &str, refresh: &str) -> HandlerResult<()> {
    let parse = |cookie: &str| {
        HeaderValue::from_str(cookie).map_err(|_| internal_error("Failed to build auth cookie"))
    };
    let (access, refresh) = (parse(access)?, parse(refresh)?);
    headers.append(header::SET_COOKIE, access);
    headers.append(header::SET_COOKIE, refresh);
    Ok(())
}

fn cookie_header_value(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok())
}

async fn verify_missing_user_login(candidate: &str) -> HandlerResult<()> {
    ensure_password_matches(
        candidate,
        DUMMY_LOGIN_PASSWORD_HASH,
        "Invalid username or password",
        None,
    )
    .await
}

async fn apply_login_failure_jitter() {
    tokio::time::sleep(StdDuration::from_millis(login_failure_jitter_millis())).await;
}

fn login_failure_jitter_millis() -> u64 {
    rand::thread_rng().gen_range(LOGIN_FAILURE_JITTER_MIN_MS..=LOGIN_FAILURE_JITTER_MAX_MS)
}

fn bad_request(message: impl Into<String>) -> AppError {
    AppError::BadRequest(message.into())
}

fn bad_request_with_code(message: impl Into<String>, code: impl Into<String>) -> AppError {
    AppError::BadRequestWithCode {
        message: message.into(),
        code: code.into(),
    }
}

fn unauthorized(message: impl Into<String>) -> AppError {
    AppError::Unauthorized(message.into())
}

fn unauthorized_with_code(message: impl Into<String>, code: impl Into<String>) -> AppError {
    AppError::UnauthorizedWithCode {
        message: message.into(),
        code: code.into(),
    }
}

fn internal_error(message: impl Into<String>) -> AppError {
    AppError::InternalServerError(anyhow::anyhow!(message.into()))
}

fn map_change_password_policy_error(error: anyhow::Error) -> AppError {
    let message = error.to_string();
    let code = if message.contains("at least") && message.contains("characters") {
        Some(PASSWORD_CHANGE_MIN_LENGTH_CODE)
    } else if message.contains("uppercase") {
        Some(PASSWORD_CHANGE_UPPERCASE_CODE)
    } else if message.contains("lowercase") {
        Some(PASSWORD_CHANGE_LOWERCASE_CODE)
    } else if message.contains("number") {
        Some(PASSWORD_CHANGE_NUMBER_CODE)
    } else if message.contains("symbol") {
        Some(PASSWORD_CHANGE_SYMBOL_CODE)
    } else if message.contains("too common") {
        Some(PASSWORD_CHANGE_TOO_COMMON_CODE)
    } else {
        None
    };

    match code {
        Some(code) => bad_request_with_code(message, code),
        None => bad_request(message),
    }
}

pub async fn ensure_password_matches(
    candidate: &str,
    expected_hash: &str,
    unauthorized_message: &'static str,
    unauthorized_code: Option<&'static str>,
) -> HandlerResult<()> {
    let candidate = candidate.to_owned();
    let expected_hash = expected_hash.to_owned();
    let matches = tokio::task::spawn_blocking(move || verify_password(&candidate, &expected_hash))
        .await
        .map_err(|_| internal_error("Password verification task failed"))?
        .map_err(|_| internal_error("Password verification error"))?;
    if matches {
        Ok(())
    } else {
        Err(unauthorized_code.map_or_else(
            || unauthorized(unauthorized_message),
            |code| unauthorized_with_code(unauthorized_message, code),
        ))
    }
}

pub fn enforce_mfa(user: &User, code: Option<&str>, config: &Config) -> HandlerResult<()> {
    if !user.is_mfa_enabled() {
        return Ok(());
    }
    let totp_code = code
        .map(|raw| {
            raw.chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
        })
        .filter(|code| !code.is_empty())
        .ok_or_else(|| unauthorized("MFA code required"))?;
    let secret = user
        .mfa_secret
        .as_ref()
        .ok_or_else(|| internal_error("MFA secret missing"))
        .and_then(|stored| {
            recover_totp_secret(stored, config)
                .map_err(|_| internal_error("Failed to decrypt MFA secret"))
        })?;
    if verify_totp_code(&secret, &totp_code)
        .map_err(|_| internal_error("MFA verification error"))?
    {
        Ok(())
    } else {
        Err(unauthorized("Invalid MFA code"))
    }
}

fn enforce_password_expiration(user: &User, config: &Config) -> HandlerResult<()> {
    if config.password_expiration_days == 0 {
        return Ok(());
    }
    let expiry = user
        .password_changed_at
        .checked_add_signed(chrono::Duration::days(
            config.password_expiration_days as i64,
        ))
        .ok_or_else(|| internal_error("Password expiration overflow"))?;
    if Utc::now() > expiry {
        Err(unauthorized("Password expired"))
    } else {
        Ok(())
    }
}

fn password_expiry_warning_days(user: &User, config: &Config) -> HandlerResult<Option<i64>> {
    if config.password_expiration_days == 0 {
        return Ok(None);
    }

    let expiry = user
        .password_changed_at
        .checked_add_signed(chrono::Duration::days(
            config.password_expiration_days as i64,
        ))
        .ok_or_else(|| internal_error("Password expiration overflow"))?;
    let remaining_days = expiry.signed_duration_since(Utc::now()).num_days();

    if (0..=PASSWORD_EXPIRY_WARNING_WINDOW_DAYS).contains(&remaining_days) {
        Ok(Some(remaining_days))
    } else {
        Ok(None)
    }
}

fn build_user_response(user: User, config: &Config) -> HandlerResult<UserResponse> {
    let warning_days = password_expiry_warning_days(&user, config)?;
    let mut response = UserResponse::from(user);
    response.password_expiry_warning_days = warning_days;
    Ok(response)
}

fn lockout_policy(config: &Config) -> LockoutPolicy {
    LockoutPolicy {
        threshold: config.account_lockout_threshold as i32,
        duration_minutes: config.account_lockout_duration_minutes as i64,
        backoff_enabled: config.account_lockout_backoff_enabled,
        max_duration_hours: config.account_lockout_max_duration_hours as i64,
    }
}

fn should_track_login_failure(err: &AppError) -> bool {
    match err {
        AppError::Unauthorized(message) | AppError::UnauthorizedWithCode { message, .. } => {
            message != "Password expired"
        }
        _ => false,
    }
}

fn genericize_login_error(err: AppError) -> AppError {
    match err {
        AppError::Unauthorized(_) | AppError::UnauthorizedWithCode { .. } => {
            unauthorized("Invalid username or password")
        }
        other => other,
    }
}

fn record_login_audit_event(
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    context: AuditContext,
    event_type: &'static str,
    user_id: UserId,
    metadata: Option<Value>,
) {
    record_login_audit_event_with_result(
        audit_log_service,
        context,
        event_type,
        user_id,
        login_audit_result(event_type),
        None,
        metadata,
    );
}

fn record_login_audit_event_with_result(
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    context: AuditContext,
    event_type: &'static str,
    user_id: UserId,
    result: &'static str,
    error_code: Option<&'static str>,
    metadata: Option<Value>,
) {
    let Some(audit_log_service) = audit_log_service else {
        return;
    };
    let entry = AuditLogEntry {
        occurred_at: Utc::now(),
        actor_id: context.actor_id,
        actor_type: context.actor_type,
        event_type: event_type.to_string(),
        target_type: Some("user".to_string()),
        target_id: Some(user_id.to_string()),
        result: result.to_string(),
        error_code: error_code.map(str::to_string),
        metadata,
        ip: context.ip,
        user_agent: context.user_agent,
        request_id: context.request_id,
    };
    tokio::spawn(async move {
        if let Err(err) = audit_log_service.record_event(entry).await {
            tracing::warn!(
                error = ?err,
                event_type = %event_type,
                "Failed to record login audit log"
            );
        }
    });
}

fn login_audit_result(event_type: &str) -> &'static str {
    match event_type {
        "login_failure" => "denied",
        "account_lockout" => "blocked",
        _ => "success",
    }
}

async fn enqueue_lockout_notification(
    state: &AppState,
    audit_log_service: Option<Arc<dyn AuditLogServiceTrait>>,
    audit_context: AuditContext,
    user_id: UserId,
    locked_until: DateTime<Utc>,
) {
    let Some(redis_pool) = state.redis() else {
        record_login_audit_event_with_result(
            audit_log_service,
            audit_context,
            "lockout_notification_failed",
            user_id,
            "failed",
            Some("lockout_notification_queue_unavailable"),
            Some(json!({
                "locked_until": locked_until,
            })),
        );
        return;
    };

    match enqueue_lockout_notification_job(
        redis_pool,
        &LockoutNotificationJob::new(user_id, locked_until),
    )
    .await
    {
        Ok(()) => record_login_audit_event_with_result(
            audit_log_service,
            audit_context,
            "lockout_notification_queued",
            user_id,
            "queued",
            None,
            Some(json!({
                "locked_until": locked_until,
            })),
        ),
        Err(err) => {
            tracing::warn!(
                error = ?err,
                user_id = %user_id,
                "Failed to enqueue lockout notification job"
            );
            record_login_audit_event_with_result(
                audit_log_service,
                audit_context,
                "lockout_notification_failed",
                user_id,
                "failed",
                Some("lockout_notification_queue_failed"),
                Some(json!({
                    "locked_until": locked_until,
                })),
            );
        }
    }
}

async fn record_login_failure_state(
    state: &AppState,
    user_id: UserId,
    now: DateTime<Utc>,
) -> Result<auth_repo::LoginFailureState, anyhow::Error> {
    let policy = lockout_policy(&state.config);
    match try_record_login_failure_with_redis(state, user_id, now, policy).await {
        Ok(Some(failure_state)) => Ok(failure_state),
        Ok(None) => auth_repo::record_login_failure(&state.write_pool, user_id, now, policy)
            .await
            .map_err(Into::into),
        Err(err) => {
            tracing::warn!(
                error = ?err,
                user_id = %user_id,
                "Failed to record login failure in Redis, falling back to database"
            );
            auth_repo::record_login_failure(&state.write_pool, user_id, now, policy)
                .await
                .map_err(Into::into)
        }
    }
}

async fn try_record_login_failure_with_redis(
    state: &AppState,
    user_id: UserId,
    now: DateTime<Utc>,
    policy: LockoutPolicy,
) -> Result<Option<auth_repo::LoginFailureState>, anyhow::Error> {
    let Some(pool) = state.redis() else {
        return Ok(None);
    };

    let mut conn = pool
        .get()
        .await
        .map_err(|err| anyhow::anyhow!("acquire redis connection: {err}"))?;
    let key = login_failure_cache_key(user_id);
    let ttl_ms = login_failure_cache_ttl_millis(policy);
    let (threshold_reached, cached_count): (i32, i32) = redis::cmd("EVAL")
        .arg(LOGIN_FAILURE_REDIS_SCRIPT)
        .arg(1)
        .arg(&key)
        .arg(policy.threshold.max(1))
        .arg(ttl_ms)
        .query_async(&mut *conn)
        .await
        .map_err(|err| anyhow::anyhow!("increment login failure cache: {err}"))?;
    drop(conn);

    if threshold_reached != 0 {
        let failure_state =
            auth_repo::persist_lockout_state(&state.write_pool, user_id, now, policy).await?;
        Ok(Some(failure_state))
    } else {
        Ok(Some(auth_repo::LoginFailureState {
            failed_login_attempts: cached_count.max(0),
            locked_until: None,
            lockout_count: 0,
            became_locked: false,
        }))
    }
}

async fn clear_login_failure_cache(state: &AppState, user_id: UserId) {
    let Some(pool) = state.redis() else {
        return;
    };

    let mut conn = match pool.get().await {
        Ok(conn) => conn,
        Err(err) => {
            tracing::warn!(
                error = ?err,
                user_id = %user_id,
                "Failed to acquire Redis connection to clear login failure cache"
            );
            return;
        }
    };

    let delete_result: Result<i32, _> = redis::cmd("DEL")
        .arg(login_failure_cache_key(user_id))
        .query_async(&mut *conn)
        .await;
    if let Err(err) = delete_result {
        tracing::warn!(
            error = ?err,
            user_id = %user_id,
            "Failed to clear login failure cache from Redis"
        );
    }
}

fn login_failure_cache_key(user_id: UserId) -> String {
    format!("{LOGIN_FAILURE_REDIS_KEY_PREFIX}{user_id}")
}

fn login_failure_cache_ttl_millis(policy: LockoutPolicy) -> i64 {
    (policy.max_duration_hours.max(1) * 60 * 60 * 1000).max(60_000)
}

fn login_failure_audit_metadata(failure_state: &auth_repo::LoginFailureState) -> Value {
    let mut metadata = json!({
        "failed_login_attempts": failure_state.failed_login_attempts,
    });
    if failure_state.became_locked {
        metadata["lockout_count"] = json!(failure_state.lockout_count);
    }
    metadata
}
async fn ensure_password_not_reused(
    pool: &sqlx::PgPool,
    user_id: UserId,
    candidate: &str,
    current_hash: &str,
    history_limit: u32,
) -> HandlerResult<()> {
    if history_limit == 0 {
        return Ok(());
    }
    let history_hashes = auth_repo::fetch_recent_password_hashes(pool, user_id, history_limit)
        .await
        .map_err(|_| internal_error("Failed to load password history"))?;
    let candidate = candidate.to_owned();
    let current_hash = current_hash.to_owned();
    let reused = tokio::task::spawn_blocking(move || {
        let mut hashes = history_hashes;
        hashes.push(current_hash);
        password_matches_any(&candidate, &hashes)
    })
    .await
    .map_err(|_| internal_error("Password reuse check failed"))?
    .map_err(|_| internal_error("Password reuse check error"))?;

    if reused {
        Err(bad_request("Password was used recently"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, HeaderMap};
    use base32::Alphabet::RFC4648;
    use chrono::{Duration, Utc};
    use chrono_tz::UTC;
    use sqlx::postgres::PgPoolOptions;
    use std::time::{SystemTime, UNIX_EPOCH};
    use totp_rs::{Algorithm, TOTP};

    fn config_stub() -> Config {
        Config {
            database_url: "postgres://127.0.0.1/timekeeper_test".to_string(),
            read_database_url: None,
            jwt_secret: "0123456789abcdef0123456789abcdef".to_string(),
            jwt_expiration_hours: 1,
            refresh_token_expiration_days: 7,
            max_concurrent_sessions: 3,
            audit_log_retention_days: 1825,
            audit_log_retention_forever: false,
            consent_log_retention_days: 1825,
            consent_log_retention_forever: false,
            aws_region: "ap-northeast-1".into(),
            aws_kms_key_id: "alias/timekeeper-test".into(),
            aws_audit_log_bucket: "timekeeper-audit-logs".into(),
            aws_cloudtrail_enabled: true,
            cookie_secure: true,
            cookie_same_site: crate::utils::cookies::SameSite::Lax,
            cors_allow_origins: vec!["http://localhost:8000".into()],
            time_zone: UTC,
            mfa_issuer: "Timekeeper".into(),
            rate_limit_ip_max_requests: 15,
            rate_limit_ip_window_seconds: 900,
            rate_limit_user_max_requests: 20,
            rate_limit_user_window_seconds: 3600,
            redis_url: None,
            redis_pool_size: 5,
            redis_connect_timeout: 5,
            feature_redis_cache_enabled: true,
            feature_read_replica_enabled: true,
            password_min_length: 12,
            password_require_uppercase: true,
            password_require_lowercase: true,
            password_require_numbers: true,
            password_require_symbols: true,
            password_expiration_days: 30,
            password_history_count: 5,
            account_lockout_threshold: 5,
            account_lockout_duration_minutes: 15,
            account_lockout_backoff_enabled: true,
            account_lockout_max_duration_hours: 24,
            production_mode: false,
        }
    }

    fn build_user() -> User {
        let password_hash = hash_password("Secret123!").expect("hash password for tests");
        User::new(
            "tester".into(),
            password_hash,
            "Test User".into(),
            "test@example.com".into(),
            crate::models::user::UserRole::Employee,
            false,
        )
    }

    fn current_totp_code(secret: &str) -> String {
        let cleaned = secret.trim().replace(' ', "").to_uppercase();
        let secret_bytes =
            base32::decode(RFC4648 { padding: false }, cleaned.as_str()).expect("decode secret");
        let totp = TOTP::new(
            Algorithm::SHA1,
            6,
            1,
            30,
            secret_bytes,
            None,
            "".to_string(),
        )
        .expect("build totp");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_secs();
        totp.generate(now)
    }

    #[tokio::test]
    async fn ensure_password_matches_accepts_correct_password() {
        let user = build_user();
        ensure_password_matches("Secret123!", &user.password_hash, "invalid", None)
            .await
            .expect("password should match");
    }

    #[tokio::test]
    async fn ensure_password_matches_rejects_wrong_password() {
        let user = build_user();
        let err = ensure_password_matches("wrong", &user.password_hash, "invalid", None)
            .await
            .expect_err("should fail");
        assert!(matches!(err, AppError::Unauthorized(_)));
    }

    #[tokio::test]
    async fn verify_missing_user_login_returns_unauthorized() {
        let err = verify_missing_user_login("wrong-password")
            .await
            .expect_err("missing user verification should fail");
        assert!(
            matches!(err, AppError::Unauthorized(message) if message == "Invalid username or password")
        );
    }

    #[test]
    fn enforce_mfa_accepts_valid_code() {
        let mut user = build_user();
        let config = config_stub();
        let secret = generate_totp_secret();
        user.mfa_secret = Some(secret.clone());
        user.mfa_enabled_at = Some(Utc::now());
        let code = current_totp_code(&secret);
        enforce_mfa(&user, Some(&code), &config).expect("valid mfa code should pass");
    }

    #[test]
    fn enforce_mfa_rejects_missing_code() {
        let mut user = build_user();
        let config = config_stub();
        user.mfa_secret = Some(generate_totp_secret());
        user.mfa_enabled_at = Some(Utc::now());
        let err = enforce_mfa(&user, None, &config).expect_err("code required");
        assert!(matches!(err, AppError::Unauthorized(_)));
    }

    #[test]
    fn enforce_password_expiration_behaves_as_expected() {
        let mut user = build_user();
        let mut config = config_stub();
        config.password_expiration_days = 1;
        user.password_changed_at = Utc::now() - Duration::days(2);
        assert!(enforce_password_expiration(&user, &config).is_err());
        user.password_changed_at = Utc::now();
        assert!(enforce_password_expiration(&user, &config).is_ok());
        config.password_expiration_days = 0;
        assert!(enforce_password_expiration(&user, &config).is_ok());
    }

    #[test]
    fn password_expiry_warning_days_only_returns_warning_in_window() {
        let mut user = build_user();
        let mut config = config_stub();
        config.password_expiration_days = 90;

        user.password_changed_at = Utc::now() - Duration::days(81);
        assert_eq!(password_expiry_warning_days(&user, &config).unwrap(), None);

        user.password_changed_at = Utc::now() - Duration::days(84);
        let warning = password_expiry_warning_days(&user, &config)
            .unwrap()
            .expect("warning should exist");
        assert!((5..=7).contains(&warning));

        user.password_changed_at = Utc::now() - Duration::days(95);
        assert_eq!(password_expiry_warning_days(&user, &config).unwrap(), None);
    }

    #[test]
    fn login_failure_jitter_stays_in_configured_range() {
        for _ in 0..32 {
            let jitter = login_failure_jitter_millis();
            assert!((LOGIN_FAILURE_JITTER_MIN_MS..=LOGIN_FAILURE_JITTER_MAX_MS).contains(&jitter));
        }
    }

    #[test]
    fn login_audit_result_maps_denied_and_blocked_events() {
        assert_eq!(login_audit_result("login_failure"), "denied");
        assert_eq!(login_audit_result("account_lockout"), "blocked");
        assert_eq!(login_audit_result("login_success"), "success");
    }

    #[tokio::test]
    async fn ensure_password_not_reused_allows_history_zero() {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://127.0.0.1:1/timekeeper")
            .expect("create lazy pool");
        ensure_password_not_reused(&pool, UserId::new(), "candidate", "hash", 0)
            .await
            .expect("history limit zero should skip db");
    }

    #[tokio::test]
    async fn auth_session_exposes_claims_and_refresh_token_data() {
        let mut user = build_user();
        user.mfa_enabled_at = Some(Utc::now());
        user.mfa_secret = Some(generate_totp_secret());
        let config = config_stub();
        let session = create_auth_session(&user, &config)
            .await
            .expect("create session");
        let claims = session
            .access_claims(&config.jwt_secret)
            .expect("claims decode");
        assert_eq!(claims.sub, user.id.to_string());
        let refresh_data = session
            .refresh_token_data(config.refresh_token_expiration_days)
            .expect("refresh data");
        assert_eq!(refresh_data.user_id, user.id.to_string());
    }

    #[test]
    fn sanitize_device_label_trims_and_limits_length() {
        assert!(sanitize_device_label(Some("   ".into())).is_none());
        assert_eq!(
            sanitize_device_label(Some("foo".into())),
            Some("foo".to_string())
        );
        let long = "x".repeat(200);
        assert_eq!(
            sanitize_device_label(Some(long.clone())),
            Some(long.chars().take(128).collect())
        );
    }

    #[test]
    fn extract_ip_prefers_forwarded_for_and_falls_back_to_real_ip() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", " 1.2.3.4 , 5.6.7.8 ".parse().unwrap());
        headers.insert("x-real-ip", "9.9.9.9".parse().unwrap());
        assert_eq!(extract_ip(&headers), Some("1.2.3.4".to_string()));
        headers.remove("x-forwarded-for");
        assert_eq!(extract_ip(&headers), Some("9.9.9.9".to_string()));
    }

    #[test]
    fn extract_ip_ignores_invalid_forwarded_for_and_falls_back() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "invalid-ip-value".parse().unwrap());
        headers.insert("x-real-ip", "2001:db8::1".parse().unwrap());
        assert_eq!(extract_ip(&headers), Some("2001:db8::1".to_string()));
    }

    #[test]
    fn extract_ip_returns_none_when_headers_are_invalid() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "not-an-ip".parse().unwrap());
        headers.insert("x-real-ip", "also-invalid".parse().unwrap());
        assert_eq!(extract_ip(&headers), None);
    }

    #[test]
    fn extract_user_agent_trims_value() {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, "  TestAgent/1.0 ".parse().unwrap());
        assert_eq!(
            extract_user_agent(&headers),
            Some("TestAgent/1.0".to_string())
        );
    }

    #[test]
    fn cookie_header_value_reads_cookie_string() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, "foo=bar; baz=qux".parse().unwrap());
        assert_eq!(cookie_header_value(&headers), Some("foo=bar; baz=qux"));
    }

    #[test]
    fn login_audit_result_remains_success_for_non_failure_events() {
        assert_eq!(login_audit_result("login_success"), "success");
    }

    #[tokio::test]
    async fn set_and_clear_auth_cookies_append_expected_headers() {
        let mut headers = HeaderMap::new();
        let user = build_user();
        let config = config_stub();
        let session = create_auth_session(&user, &config)
            .await
            .expect("create session");
        set_auth_cookies(&mut headers, &session, &config).expect("set auth cookies");
        assert_eq!(headers.get_all(header::SET_COOKIE).iter().count(), 2);
        clear_auth_cookies(&mut headers, &config).expect("clear auth cookies");
        assert_eq!(headers.get_all(header::SET_COOKIE).iter().count(), 4);
    }

    #[test]
    fn unrepresentable_cookie_returns_error_without_partial_headers() {
        let mut headers = HeaderMap::new();
        let result = append_cookies(&mut headers, "access=ok", "refresh=bad\nvalue");
        assert!(matches!(result, Err(AppError::InternalServerError(_))));
        assert!(headers.is_empty());
    }
}
