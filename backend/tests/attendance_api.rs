use axum::{
    body::Body,
    http::{Request, StatusCode},
    Extension, Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use timekeeper_backend::{
    handlers::attendance,
    models::{
        attendance::{ClockInRequest, ClockOutRequest},
        leave_request::LeaveType,
        user::{User, UserRole},
    },
    state::AppState,
    types::AttendanceId,
};
use tower::ServiceExt;
use uuid::Uuid;

mod support;
use support::integration_guard;

use support::{
    create_test_token, seed_attendance, seed_break_record, seed_leave_request, seed_public_holiday,
    seed_user, seed_work_schedule_for_user, test_config, test_pool,
};

fn test_router_with_state(pool: PgPool, user: User) -> Router {
    let state = AppState::new(pool, None, None, None, test_config());

    Router::new()
        .route(
            "/api/attendance/clock-in",
            axum::routing::post(attendance::clock_in),
        )
        .route(
            "/api/attendance/clock-out",
            axum::routing::post(attendance::clock_out),
        )
        .route(
            "/api/attendance/break-start",
            axum::routing::post(attendance::break_start),
        )
        .route(
            "/api/attendance/break-end",
            axum::routing::post(attendance::break_end),
        )
        .route(
            "/api/attendance/status",
            axum::routing::get(attendance::get_attendance_status),
        )
        .route(
            "/api/attendance/me",
            axum::routing::get(attendance::get_my_attendance),
        )
        .route(
            "/api/attendance/me/summary",
            axum::routing::get(attendance::get_my_summary),
        )
        .route(
            "/api/attendance/{id}/breaks",
            axum::routing::get(attendance::get_breaks_by_attendance),
        )
        .route(
            "/api/attendance/export",
            axum::routing::get(attendance::export_my_attendance),
        )
        .layer(Extension(user))
        .with_state(state)
}

async fn seed_scheduled_employee(pool: &PgPool) -> User {
    let employee = seed_user(pool, UserRole::Employee, false).await;
    seed_work_schedule_for_user(pool, employee.id, "non_working").await;
    employee
}

async fn approve_leave_request(
    pool: &PgPool,
    request_id: impl ToString,
    approver_id: impl ToString,
) {
    sqlx::query(
        "UPDATE leave_requests
         SET status = 'approved', approved_by = $1, approved_at = NOW(), updated_at = NOW()
         WHERE id = $2",
    )
    .bind(approver_id.to_string())
    .bind(request_id.to_string())
    .execute(pool)
    .await
    .expect("approve leave request");
}

#[tokio::test]
async fn test_clock_in_creates_attendance_record() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload = ClockInRequest { date: None };
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload).to_string()))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_clock_in_with_specific_date() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload = json!({
        "date": "2024-07-15"
    });
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_clock_in_twice_returns_error() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload = ClockInRequest { date: None };
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload).to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let request2 = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload).to_string()))
        .unwrap();
    let response2 = app.oneshot(request2).await.unwrap();
    assert_eq!(response2.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_clock_out_without_clock_in_returns_error() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload = ClockOutRequest { date: None };
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-out")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload).to_string()))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_clock_out_after_clock_in_succeeds() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload_in = ClockInRequest { date: None };
    let request_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_in).to_string()))
        .unwrap();
    let response_in = app.clone().oneshot(request_in).await.unwrap();
    assert_eq!(response_in.status(), StatusCode::OK);

    let payload_out = ClockOutRequest { date: None };
    let request_out = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-out")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_out).to_string()))
        .unwrap();
    let response_out = app.oneshot(request_out).await.unwrap();
    assert_eq!(response_out.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_start_break_without_clock_in_returns_error() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload = json!({
        "attendance_id": AttendanceId::new().to_string()
    });
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-start")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_break_flow_works_correctly() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload_in = ClockInRequest { date: None };
    let request_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_in).to_string()))
        .unwrap();
    let response_in = app.clone().oneshot(request_in).await.unwrap();
    assert_eq!(response_in.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response_in.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let attendance_id = json["id"].as_str().unwrap();

    let payload_start = json!({
        "attendance_id": attendance_id
    });
    let request_start = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-start")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(payload_start.to_string()))
        .unwrap();
    let response_start = app.clone().oneshot(request_start).await.unwrap();
    assert_eq!(response_start.status(), StatusCode::OK);

    let body_start = axum::body::to_bytes(response_start.into_body(), usize::MAX)
        .await
        .unwrap();
    let json_start: serde_json::Value = serde_json::from_slice(&body_start).unwrap();
    let break_id = json_start["id"].as_str().unwrap();

    let payload_end = json!({
        "break_record_id": break_id
    });
    let request_end = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-end")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(payload_end.to_string()))
        .unwrap();
    let response_end = app.oneshot(request_end).await.unwrap();
    assert_eq!(response_end.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_get_attendance_status_returns_correct_status() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let request = Request::builder()
        .uri("/api/attendance/status")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "not_started");

    let payload_in = ClockInRequest { date: None };
    let request_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_in).to_string()))
        .unwrap();
    app.clone().oneshot(request_in).await.unwrap();

    let request2 = Request::builder()
        .uri("/api/attendance/status")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response2 = app.oneshot(request2).await.unwrap();
    assert_eq!(response2.status(), StatusCode::OK);

    let body2 = axum::body::to_bytes(response2.into_body(), usize::MAX)
        .await
        .unwrap();
    let json2: serde_json::Value = serde_json::from_slice(&body2).unwrap();
    assert_eq!(json2["status"], "clocked_in");
}

#[tokio::test]
async fn test_get_my_summary_rejects_invalid_month() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let request = Request::builder()
        .uri("/api/attendance/me/summary?year=2026&month=13")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_get_breaks_by_attendance_requires_ownership() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let owner = seed_user(&pool, UserRole::Employee, false).await;
    let other = seed_user(&pool, UserRole::Employee, false).await;

    let date = chrono::NaiveDate::from_ymd_opt(2026, 2, 4).expect("date");
    let clock_in =
        chrono::NaiveDateTime::parse_from_str("2026-02-04T09:00:00", "%Y-%m-%dT%H:%M:%S")
            .expect("clock in");
    let attendance = seed_attendance(&pool, owner.id, date, Some(clock_in), None).await;
    let break_start =
        chrono::NaiveDateTime::parse_from_str("2026-02-04T10:00:00", "%Y-%m-%dT%H:%M:%S")
            .expect("break start");
    seed_break_record(&pool, attendance.id, break_start, None).await;

    let owner_token = create_test_token(owner.id, owner.role.clone());
    let owner_app = test_router_with_state(pool.clone(), owner.clone());
    let owner_request = Request::builder()
        .uri(format!("/api/attendance/{}/breaks", attendance.id))
        .header("Authorization", format!("Bearer {}", owner_token))
        .body(Body::empty())
        .unwrap();
    let owner_response = owner_app.oneshot(owner_request).await.unwrap();
    assert_eq!(owner_response.status(), StatusCode::OK);

    let other_token = create_test_token(other.id, other.role.clone());
    let other_app = test_router_with_state(pool.clone(), other.clone());
    let other_request = Request::builder()
        .uri(format!("/api/attendance/{}/breaks", attendance.id))
        .header("Authorization", format!("Bearer {}", other_token))
        .body(Body::empty())
        .unwrap();
    let other_response = other_app.oneshot(other_request).await.unwrap();
    assert_eq!(other_response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_export_my_attendance_rejects_invalid_range() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let request = Request::builder()
        .uri("/api/attendance/export?from=2026-02-10&to=2026-02-01")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_export_my_attendance_returns_csv_payload() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let date = chrono::NaiveDate::from_ymd_opt(2026, 2, 4).expect("date");
    let clock_in =
        chrono::NaiveDateTime::parse_from_str("2026-02-04T09:00:00", "%Y-%m-%dT%H:%M:%S")
            .expect("clock in");
    let clock_out =
        chrono::NaiveDateTime::parse_from_str("2026-02-04T18:00:00", "%Y-%m-%dT%H:%M:%S")
            .expect("clock out");
    seed_attendance(&pool, employee.id, date, Some(clock_in), Some(clock_out)).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let request = Request::builder()
        .uri("/api/attendance/export?from=2026-02-01&to=2026-02-28")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let csv_data = json["csv_data"].as_str().unwrap_or_default();
    assert!(csv_data.contains("Username"));
    assert!(csv_data.contains("2026-02-04"));
    assert!(json["filename"]
        .as_str()
        .unwrap_or_default()
        .starts_with("my_attendance_export_"));
}

#[tokio::test]
async fn attendance_reads_fail_when_corrected_breaks_are_unreadable() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let date = chrono::NaiveDate::from_ymd_opt(2026, 2, 4).expect("date");
    let clock_in = date.and_hms_opt(9, 0, 0).expect("clock in");
    let clock_out = date.and_hms_opt(18, 0, 0).expect("clock out");
    let attendance =
        seed_attendance(&pool, employee.id, date, Some(clock_in), Some(clock_out)).await;
    let request_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO attendance_correction_requests
         (id, user_id, attendance_id, date, status, reason, original_snapshot_json,
          proposed_values_json, approved_by, approved_at, created_at, updated_at)
         VALUES ($1, $2, $3, $4, 'approved', 'broken correction', '{}'::jsonb, '{}'::jsonb,
          $2, NOW(), NOW(), NOW())",
    )
    .bind(&request_id)
    .bind(employee.id.to_string())
    .bind(attendance.id.to_string())
    .bind(date)
    .execute(&pool)
    .await
    .expect("insert correction request");
    sqlx::query(
        "INSERT INTO attendance_correction_effective_values
         (attendance_id, source_request_id, clock_in_time_corrected, clock_out_time_corrected,
          break_records_corrected_json, applied_by, applied_at, updated_at)
         VALUES ($1, $2, $3, $4, '{\"unexpected\":\"shape\"}'::jsonb, $5, NOW(), NOW())",
    )
    .bind(attendance.id.to_string())
    .bind(&request_id)
    .bind(clock_in)
    .bind(clock_out)
    .bind(employee.id.to_string())
    .execute(&pool)
    .await
    .expect("insert effective correction");

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool, employee);
    for uri in [
        "/api/attendance/me?from=2026-02-01&to=2026-02-28",
        "/api/attendance/me/summary?year=2026&month=2",
        "/api/attendance/export?from=2026-02-01&to=2026-02-28",
    ] {
        let request = Request::builder()
            .uri(uri)
            .header("Authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn approved_leave_surfaces_in_attendance_reads_and_cancel_reverts() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let admin = seed_user(&pool, UserRole::Manager, true).await;
    let leave_date = chrono::NaiveDate::from_ymd_opt(2026, 2, 4).expect("date");
    let leave = seed_leave_request(
        &pool,
        employee.id,
        LeaveType::Annual,
        leave_date,
        leave_date,
    )
    .await;
    approve_leave_request(&pool, leave.id, admin.id).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let list_request = Request::builder()
        .uri("/api/attendance/me?from=2026-02-04&to=2026-02-04")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build list request");
    let list_response = app
        .clone()
        .oneshot(list_request)
        .await
        .expect("list attendance");
    assert_eq!(list_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(list_response.into_body(), usize::MAX)
        .await
        .expect("read list body");
    let list_body: Value = serde_json::from_slice(&body).expect("list json");
    assert_eq!(list_body[0]["status"], "on_leave");
    assert_eq!(list_body[0]["leave"]["leave_type"], "annual");
    assert_eq!(list_body[0]["clock_in_time"], Value::Null);

    let summary_request = Request::builder()
        .uri("/api/attendance/me/summary?year=2026&month=2")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build summary request");
    let summary_response = app
        .clone()
        .oneshot(summary_request)
        .await
        .expect("summary attendance");
    assert_eq!(summary_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(summary_response.into_body(), usize::MAX)
        .await
        .expect("read summary body");
    let summary_body: Value = serde_json::from_slice(&body).expect("summary json");
    assert_eq!(summary_body["leave_days"], 1);
    assert_eq!(summary_body["total_work_days"], 0);

    let export_request = Request::builder()
        .uri("/api/attendance/export?from=2026-02-04&to=2026-02-04")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build export request");
    let export_response = app
        .clone()
        .oneshot(export_request)
        .await
        .expect("export attendance");
    assert_eq!(export_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(export_response.into_body(), usize::MAX)
        .await
        .expect("read export body");
    let export_body: Value = serde_json::from_slice(&body).expect("export json");
    let csv = export_body["csv_data"].as_str().expect("csv data");
    assert!(csv.contains("\"Leave Type\""));
    assert!(csv.contains("\"on_leave\",\"annual\""));

    sqlx::query(
        "UPDATE leave_requests
         SET status = 'cancelled', cancelled_at = NOW(), updated_at = NOW()
         WHERE id = $1",
    )
    .bind(leave.id.to_string())
    .execute(&pool)
    .await
    .expect("cancel leave");

    let list_after_cancel = Request::builder()
        .uri("/api/attendance/me?from=2026-02-04&to=2026-02-04")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build list after cancel");
    let list_after_cancel_response = app
        .clone()
        .oneshot(list_after_cancel)
        .await
        .expect("list after cancel");
    assert_eq!(list_after_cancel_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(list_after_cancel_response.into_body(), usize::MAX)
        .await
        .expect("read list after cancel body");
    let list_after_cancel_body: Value = serde_json::from_slice(&body).expect("list json");
    assert!(list_after_cancel_body
        .as_array()
        .expect("attendance array")
        .is_empty());
}

#[tokio::test]
async fn test_get_my_attendance_returns_list() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload_in = ClockInRequest { date: None };
    let request_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_in).to_string()))
        .unwrap();
    app.clone().oneshot(request_in).await.unwrap();

    let request = Request::builder()
        .uri("/api/attendance/me")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(!json.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn test_clock_out_during_break_returns_error() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let payload_in = ClockInRequest { date: None };
    let request_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_in).to_string()))
        .unwrap();
    let response_in = app.clone().oneshot(request_in).await.unwrap();
    assert_eq!(response_in.status(), StatusCode::OK);

    let body = axum::body::to_bytes(response_in.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let attendance_id = json["id"].as_str().unwrap();

    let payload_start = json!({
        "attendance_id": attendance_id
    });
    let request_start = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-start")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(payload_start.to_string()))
        .unwrap();
    app.clone().oneshot(request_start).await.unwrap();

    let payload_out = ClockOutRequest { date: None };
    let request_out = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-out")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!(payload_out).to_string()))
        .unwrap();
    let response_out = app.oneshot(request_out).await.unwrap();
    assert_eq!(response_out.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_get_my_attendance_rejects_invalid_ranges_and_month() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool, employee);

    let invalid_range = Request::builder()
        .uri("/api/attendance/me?from=2026-02-10&to=2026-02-01")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build invalid range request");
    let invalid_range_response = app
        .clone()
        .oneshot(invalid_range)
        .await
        .expect("call invalid range");
    assert_eq!(invalid_range_response.status(), StatusCode::BAD_REQUEST);

    let invalid_month = Request::builder()
        .uri("/api/attendance/me?year=2026&month=13")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .expect("build invalid month request");
    let invalid_month_response = app
        .oneshot(invalid_month)
        .await
        .expect("call invalid month");
    assert_eq!(invalid_month_response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_clock_in_without_work_schedule_returns_unprocessable_entity() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    let employee = seed_user(&pool, UserRole::Employee, false).await;
    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());
    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"date":"2026-02-11"}).to_string()))
        .expect("build clock-in request");

    let response = app.oneshot(request).await.expect("call clock-in");

    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("error json");
    assert_eq!(json["code"], "WORK_SCHEDULE_NOT_CONFIGURED");
    let attendance_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM attendance WHERE user_id = $1")
            .bind(employee.id.to_string())
            .fetch_one(&pool)
            .await
            .expect("attendance count");
    assert_eq!(attendance_count, 0);
}

#[tokio::test]
async fn test_clock_in_allows_public_holiday_and_locks_unscheduled_workday() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    seed_public_holiday(
        &pool,
        chrono::NaiveDate::from_ymd_opt(2026, 2, 11).expect("valid date"),
        "National Foundation Day",
    )
    .await;

    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool.clone(), employee.clone());

    let request = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"date":"2026-02-11"}).to_string()))
        .expect("build holiday clock-in request");

    let response = app.oneshot(request).await.expect("call holiday clock-in");
    assert_eq!(response.status(), StatusCode::OK);
    let persisted: (Option<Uuid>, bool, Option<chrono::DateTime<chrono::Utc>>) = sqlx::query_as(
        "SELECT a.resolved_workday_id, a.is_unscheduled_work, r.locked_at \
         FROM attendance a LEFT JOIN resolved_workdays r ON r.id = a.resolved_workday_id \
         WHERE a.user_id = $1 AND a.date = $2",
    )
    .bind(employee.id.to_string())
    .bind(chrono::NaiveDate::from_ymd_opt(2026, 2, 11).expect("valid date"))
    .fetch_one(&pool)
    .await
    .expect("linked attendance");
    assert!(persisted.0.is_some());
    assert!(persisted.1);
    assert!(persisted.2.is_some());
}

#[tokio::test]
async fn test_break_start_twice_and_break_end_twice_return_bad_request() {
    let _guard = integration_guard().await;
    let pool = test_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");

    let employee = seed_scheduled_employee(&pool).await;
    let token = create_test_token(employee.id, employee.role.clone());
    let app = test_router_with_state(pool, employee);

    let clock_in = Request::builder()
        .method("POST")
        .uri("/api/attendance/clock-in")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"date":"2026-03-01"}).to_string()))
        .expect("build clock in");
    let clock_in_response = app.clone().oneshot(clock_in).await.expect("call clock in");
    assert_eq!(clock_in_response.status(), StatusCode::OK);
    let clock_in_body = axum::body::to_bytes(clock_in_response.into_body(), usize::MAX)
        .await
        .expect("read clock in body");
    let clock_in_json: serde_json::Value =
        serde_json::from_slice(&clock_in_body).expect("parse clock in json");
    let attendance_id = clock_in_json["id"].as_str().expect("attendance id");

    let break_start = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-start")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"attendance_id": attendance_id}).to_string(),
        ))
        .expect("build break start");
    let break_start_response = app
        .clone()
        .oneshot(break_start)
        .await
        .expect("call break start");
    assert_eq!(break_start_response.status(), StatusCode::OK);
    let break_body = axum::body::to_bytes(break_start_response.into_body(), usize::MAX)
        .await
        .expect("read break body");
    let break_json: serde_json::Value =
        serde_json::from_slice(&break_body).expect("parse break json");
    let break_id = break_json["id"].as_str().expect("break id");

    let duplicate_break_start = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-start")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"attendance_id": attendance_id}).to_string(),
        ))
        .expect("build duplicate break start");
    let duplicate_break_start_response = app
        .clone()
        .oneshot(duplicate_break_start)
        .await
        .expect("call duplicate break start");
    assert_eq!(
        duplicate_break_start_response.status(),
        StatusCode::BAD_REQUEST
    );

    let break_end = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-end")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"break_record_id": break_id}).to_string()))
        .expect("build break end");
    let break_end_response = app
        .clone()
        .oneshot(break_end)
        .await
        .expect("call break end");
    assert_eq!(break_end_response.status(), StatusCode::OK);

    let duplicate_break_end = Request::builder()
        .method("POST")
        .uri("/api/attendance/break-end")
        .header("Authorization", format!("Bearer {}", token))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"break_record_id": break_id}).to_string()))
        .expect("build duplicate break end");
    let duplicate_break_end_response = app
        .oneshot(duplicate_break_end)
        .await
        .expect("call duplicate break end");
    assert_eq!(
        duplicate_break_end_response.status(),
        StatusCode::BAD_REQUEST
    );
}
