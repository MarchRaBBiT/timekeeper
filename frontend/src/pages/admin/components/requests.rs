use crate::{
    api::{ApiError, UserResponse},
    components::{empty_state::EmptyState, error::InlineErrorMessage, layout::LoadingSpinner},
    pages::admin::{
        components::user_select::{AdminUserSelect, UsersResource},
        utils::RequestFilterState,
        view_model::RequestActionPayload,
    },
    utils::time::format_in_app_tz,
};
use leptos::*;
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
struct AdminRequestRow {
    kind: String,
    kind_label: String,
    target: String,
    user_id: String,
    status: String,
    data: Value,
}

fn request_kind_label(kind: &str) -> String {
    if kind == "leave" {
        rust_i18n::t!("admin_components.requests.types.leave").into_owned()
    } else {
        rust_i18n::t!("admin_components.requests.types.overtime").into_owned()
    }
}

fn request_status_label(status: &str) -> String {
    let key = match status {
        "pending" => "pages.requests.status.pending",
        "approved" => "pages.requests.status.approved",
        "rejected" => "pages.requests.status.rejected",
        "cancelled" => "pages.requests.status.cancelled",
        _ => return status.to_string(),
    };
    rust_i18n::t!(key).into_owned()
}

fn request_target(kind: &str, data: &Value) -> String {
    if kind == "leave" {
        format!(
            "{} - {}",
            data.get("start_date")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            data.get("end_date").and_then(|v| v.as_str()).unwrap_or("")
        )
    } else {
        data.get("date")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    }
}

fn flatten_request_rows(data: &Value) -> Vec<AdminRequestRow> {
    let leaves = data.get("leave_requests").cloned().unwrap_or(json!([]));
    let ots = data.get("overtime_requests").cloned().unwrap_or(json!([]));
    let mut rows: Vec<AdminRequestRow> = vec![];
    if let Some(arr) = leaves.as_array() {
        for item in arr {
            let data = item.clone();
            rows.push(AdminRequestRow {
                kind: "leave".into(),
                kind_label: request_kind_label("leave"),
                target: request_target("leave", &data),
                user_id: data
                    .get("user_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                status: data
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                data,
            });
        }
    }
    if let Some(arr) = ots.as_array() {
        for item in arr {
            let data = item.clone();
            rows.push(AdminRequestRow {
                kind: "overtime".into(),
                kind_label: request_kind_label("overtime"),
                target: request_target("overtime", &data),
                user_id: data
                    .get("user_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                status: data
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                data,
            });
        }
    }
    rows
}

fn field_label(key: &str) -> &str {
    match key {
        "user_id" => "ユーザー名",
        "leave_type" => "休暇種別",
        "start_date" => "開始日",
        "end_date" => "終了日",
        "date" => "対象日",
        "planned_hours" => "予定時間",
        "reason" => "理由",
        "status" => "ステータス",
        "approved_by" => "承認者",
        "approved_at" => "承認日時",
        "rejected_by" => "却下者",
        "rejected_at" => "却下日時",
        "cancelled_at" => "取消日時",
        "decision_comment" => "決定コメント",
        "created_at" => "申請日時",
        other => other,
    }
}

fn status_display(status: &str) -> String {
    match status {
        "pending" => "承認待ち".to_string(),
        "approved" => "承認済み".to_string(),
        "rejected" => "却下".to_string(),
        "cancelled" => "取消".to_string(),
        other => other.to_string(),
    }
}

fn is_datetime_str_field(key: &str) -> bool {
    matches!(
        key,
        "approved_at" | "rejected_at" | "cancelled_at" | "created_at"
    )
}

fn is_date_str_field(key: &str) -> bool {
    matches!(key, "start_date" | "end_date" | "date")
}

fn format_iso_datetime(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| format_in_app_tz(dt.with_timezone(&chrono::Utc)))
        .unwrap_or_else(|| s.to_string())
}

fn lookup_username(users: &[UserResponse], user_id: &str) -> String {
    users
        .iter()
        .find(|u| u.id == user_id)
        .map(|u| u.username.clone())
        .unwrap_or_else(|| user_id.to_string())
}

fn format_user_field_value(users: &[UserResponse], value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|user_id| lookup_username(users, user_id))
}

fn format_field_value(key: &str, value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => {
            if key == "status" {
                Some(status_display(s))
            } else if is_datetime_str_field(key) {
                Some(format_iso_datetime(s))
            } else if is_date_str_field(key) {
                Some(s.replace('-', "/"))
            } else if key == "planned_hours" {
                Some(format!("{} 時間", s))
            } else {
                Some(s.clone())
            }
        }
        Value::Number(n) => {
            if key == "planned_hours" {
                Some(format!("{} 時間", n))
            } else {
                Some(n.to_string())
            }
        }
        Value::Bool(b) => Some(if *b { "はい" } else { "いいえ" }.to_string()),
        _ => None,
    }
}

const FIELD_ORDER: &[&str] = &[
    "user_id",
    "leave_type",
    "start_date",
    "end_date",
    "date",
    "planned_hours",
    "reason",
    "status",
    "approved_by",
    "approved_at",
    "rejected_by",
    "rejected_at",
    "cancelled_at",
    "decision_comment",
    "created_at",
];

fn request_detail_rows(data: &Value, users: &[UserResponse]) -> Vec<(String, String)> {
    let Some(obj) = data.as_object() else {
        return vec![];
    };
    FIELD_ORDER
        .iter()
        .filter_map(|&key| {
            let value = obj.get(key)?;
            let formatted = if matches!(key, "user_id" | "approved_by" | "rejected_by") {
                format_user_field_value(users, value)?
            } else {
                format_field_value(key, value)?
            };
            Some((field_label(key).to_string(), formatted))
        })
        .collect()
}

fn build_request_action_payload(
    modal_data: &Value,
    comment: String,
    approve: bool,
) -> RequestActionPayload {
    let id = modal_data
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    RequestActionPayload {
        id,
        comment,
        approve,
    }
}

#[component]
pub fn AdminRequestsSection(
    users: UsersResource,
    filter: RequestFilterState,
    resource: Resource<
        (bool, crate::pages::admin::utils::RequestFilterSnapshot, u32),
        Result<serde_json::Value, ApiError>,
    >,
    action: Action<RequestActionPayload, Result<(), ApiError>>,
    action_error: RwSignal<Option<ApiError>>,
    reload: RwSignal<u32>,
) -> impl IntoView {
    let modal_open = create_rw_signal(false);
    let modal_data = create_rw_signal(Value::Null);
    let modal_comment = create_rw_signal(String::new());

    let requests_loading = resource.loading();
    let requests_data = Signal::derive(move || {
        resource
            .get()
            .and_then(|result| result.ok())
            .unwrap_or(Value::Null)
    });
    let requests_error = Signal::derive(move || resource.get().and_then(|result| result.err()));

    let action_pending = action.pending();

    // Effects
    create_effect(move |_| {
        if let Some(result) = action.value().get() {
            match result {
                Ok(_) => {
                    modal_open.set(false);
                    action_error.set(None);
                    reload.update(|value| *value = value.wrapping_add(1));
                }
                Err(err) => action_error.set(Some(err)),
            }
        }
    });

    let trigger_reload = move || reload.update(|value| *value = value.wrapping_add(1));

    let on_status_change = move |value: String| {
        filter.status_signal().set(value);
        filter.reset_page();
        trigger_reload();
    };

    let on_search = move |_| {
        filter.reset_page();
        trigger_reload();
    };

    let open_modal = move |data: Value| {
        modal_data.set(data);
        modal_comment.set(String::new());
        modal_open.set(true);
    };

    let on_action = move |approve: bool| {
        let payload = build_request_action_payload(&modal_data.get(), modal_comment.get(), approve);
        action.dispatch(payload);
    };

    view! {
        <div class="bg-surface-elevated shadow rounded-lg p-6 space-y-4">
            <h3 class="text-lg font-medium text-fg">{rust_i18n::t!("admin_components.requests.title")}</h3>
            <div class="flex flex-col gap-3 lg:flex-row lg:flex-wrap lg:items-end">
                <select
                    class="w-full lg:w-auto border border-form-control-border bg-form-control-bg text-form-control-text rounded-md px-2 py-1"
                    on:change=move |ev| on_status_change(event_target_value(&ev))
                >
                    <option value="">{rust_i18n::t!("admin_components.requests.filters.all")}</option>
                    <option value="pending">{rust_i18n::t!("pages.requests.status.pending")}</option>
                    <option value="approved">{rust_i18n::t!("pages.requests.status.approved")}</option>
                    <option value="rejected">{rust_i18n::t!("pages.requests.status.rejected")}</option>
                    <option value="cancelled">{rust_i18n::t!("pages.requests.status.cancelled")}</option>
                </select>
                <div class="w-full lg:min-w-[220px] lg:flex-1">
                    <AdminUserSelect
                        users=users
                        selected=filter.user_id_signal()
                        label=Some(rust_i18n::t!("admin_components.requests.filters.user").into_owned())
                        placeholder=rust_i18n::t!("admin_components.requests.filters.all_users").into_owned()
                    />
                </div>
                <button
                    class="w-full lg:w-auto px-3 py-1 bg-action-primary-bg text-action-primary-text rounded"
                    disabled={move || requests_loading.get()}
                    on:click=on_search
                >
                    <span class="inline-flex items-center gap-2">
                        <Show when=move || requests_loading.get()>
                            <span class="h-4 w-4 animate-spin rounded-full border-2 border-action-primary-text/70 border-t-transparent"></span>
                        </Show>
                        {move || if requests_loading.get() {
                            rust_i18n::t!("admin_components.requests.filters.searching")
                        } else {
                            rust_i18n::t!("admin_components.requests.filters.search")
                        }}
                    </span>
                </button>
            </div>
            <Show when=move || requests_error.get().is_some()>
                <InlineErrorMessage error={requests_error} />
            </Show>
            <Show when=move || requests_loading.get()>
                <div class="flex items-center gap-2 text-sm text-fg-muted">
                    <LoadingSpinner />
                    <span>{rust_i18n::t!("admin_components.requests.loading")}</span>
                </div>
            </Show>
            <div class="overflow-x-auto">
                <table class="min-w-full divide-y divide-border">
                    <thead class="bg-surface-muted">
                        <tr>
                            <th class="px-6 py-3 text-left text-xs font-medium text-fg-muted uppercase tracking-wider">{rust_i18n::t!("admin_components.requests.columns.type")}</th>
                            <th class="px-6 py-3 text-left text-xs font-medium text-fg-muted uppercase tracking-wider">{rust_i18n::t!("admin_components.requests.columns.target")}</th>
                            <th class="px-6 py-3 text-left text-xs font-medium text-fg-muted uppercase tracking-wider">{rust_i18n::t!("admin_components.requests.columns.user")}</th>
                            <th class="px-6 py-3 text-left text-xs font-medium text-fg-muted uppercase tracking-wider">{rust_i18n::t!("admin_components.requests.columns.status")}</th>
                            <th class="px-6 py-3 text-left text-xs font-medium text-fg-muted uppercase tracking-wider">{rust_i18n::t!("admin_components.requests.columns.actions")}</th>
                        </tr>
                    </thead>
                    <tbody class="bg-surface-elevated divide-y divide-border">
                        <Show when=move || requests_data.get().is_object()>
                            {let data = requests_data.get();
                                let rows = flatten_request_rows(&data);
                                if rows.is_empty() {
                                    view! {
                                        <tr>
                                            <td colspan="5" class="p-4 bg-surface-muted">
                                                <EmptyState
                                                    title=rust_i18n::t!("admin_components.requests.empty.title").into_owned()
                                                    description=rust_i18n::t!("admin_components.requests.empty.description").into_owned()
                                                />
                                            </td>
                                        </tr>
                                    }.into_view()
                                } else {
                                    view! { <>
                                        {rows.into_iter().map(|row| {
                                        let data = row.data.clone();
                                        let statusv = request_status_label(&row.status);
                                        let user = row.user_id.clone();
                                        let target = row.target.clone();
                                        let open = {
                                            let data = data.clone();
                                            move |_| open_modal(data.clone())
                                        };
                                        let kind_label = row.kind_label;
                                        view! {
                                            <tr>
                                                <td class="px-6 py-4 whitespace-nowrap text-sm text-fg">{kind_label}</td>
                                                <td class="px-6 py-4 whitespace-nowrap text-sm text-fg">{target.clone()}</td>
                                                <td class="px-6 py-4 whitespace-nowrap text-sm text-fg">{user.clone()}</td>
                                                <td class="px-6 py-4 whitespace-nowrap">
                                                    <span class="inline-flex items-center px-2.5 py-0.5 rounded-full text-xs font-medium bg-status-neutral-bg text-status-neutral-text">
                                                        {statusv.clone()}
                                                    </span>
                                                </td>
                                                <td class="px-6 py-4 whitespace-nowrap text-right text-sm">
                                                    <button class="text-link hover:text-link-hover" on:click=open>{rust_i18n::t!("admin_components.requests.actions.details")}</button>
                                                </td>
                                            </tr>
                                        }
                                        }).collect::<Vec<_>>()}
                                    </> }.into_view()
                                }
                            }
                        </Show>
                    </tbody>
                </table>
            </div>
            <Show when=move || modal_open.get()>
                <div class="fixed inset-0 bg-overlay-backdrop flex items-center justify-center z-50">
                    <div class="bg-surface-elevated rounded-lg shadow-lg w-full max-w-lg p-6">
                        <h3 class="text-lg font-medium text-fg mb-2">{rust_i18n::t!("admin_components.requests.detail.title")}</h3>
                        <div class="overflow-y-auto max-h-64 divide-y divide-border-subtle">
                            {move || {
                                let user_list =
                                    users.get().and_then(|r| r.ok()).unwrap_or_default();
                                request_detail_rows(&modal_data.get(), &user_list)
                                    .into_iter()
                                    .map(|(label, value)| {
                                        view! {
                                            <div class="flex gap-3 py-1.5 text-sm">
                                                <span class="text-fg-muted font-medium w-28 shrink-0">
                                                    {label}
                                                </span>
                                                <span class="text-fg break-words min-w-0">{value}</span>
                                            </div>
                                        }
                                    })
                                    .collect::<Vec<_>>()
                            }}
                        </div>
                        <div class="mt-3">
                            <label class="block text-sm font-medium text-fg-muted">{rust_i18n::t!("admin_components.requests.detail.comment_optional")}</label>
                            <textarea
                                class="w-full border border-form-control-border bg-form-control-bg text-form-control-text rounded px-2 py-1"
                                on:input=move |ev| modal_comment.set(event_target_value(&ev))
                            ></textarea>
                        </div>
                        <Show when=move || action_error.get().is_some()>
                            <InlineErrorMessage error={action_error.into()} />
                        </Show>
                        <div class="mt-4 flex justify-end space-x-2">
                            <button class="px-3 py-1 rounded border border-border text-fg hover:bg-action-ghost-bg-hover" on:click=move |_| modal_open.set(false)>{rust_i18n::t!("admin_components.requests.actions.close")}</button>
                            <button
                                class="px-3 py-1 rounded bg-action-danger-bg text-action-danger-text disabled:opacity-50"
                                disabled={move || action_pending.get()}
                                on:click=move |_| on_action(false)
                            >
                                {rust_i18n::t!("admin_components.requests.actions.reject")}
                            </button>
                            <button
                                class="px-3 py-1 rounded bg-action-primary-bg text-action-primary-text disabled:opacity-50"
                                disabled={move || action_pending.get()}
                                on:click=move |_| on_action(true)
                            >
                                {rust_i18n::t!("admin_components.requests.actions.approve")}
                            </button>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod host_tests {
    use super::*;
    use crate::test_support::ssr::render_to_string;

    fn render_with_data(data: Value) -> String {
        render_to_string(move || {
            let users = Resource::new(|| true, |_| async move { Ok(Vec::new()) });
            let filter = RequestFilterState::new();
            let resource = Resource::new(
                move || (true, filter.snapshot(), 0u32),
                |_| async move { Ok(Value::Null) },
            );
            resource.set(Ok(data.clone()));
            let action = create_action(|_: &RequestActionPayload| async move { Ok(()) });
            let action_error = create_rw_signal(None::<ApiError>);
            let reload = create_rw_signal(0u32);
            view! {
                <AdminRequestsSection
                    users=users
                    filter=filter
                    resource=resource
                    action=action
                    action_error=action_error
                    reload=reload
                />
            }
        })
    }

    #[test]
    fn admin_requests_section_renders_empty_state() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        let html = render_with_data(json!({
            "leave_requests": [],
            "overtime_requests": []
        }));
        assert!(html.contains(rust_i18n::t!("admin_components.requests.empty.title").as_ref()));
    }

    #[test]
    fn admin_requests_section_renders_rows() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        let html = render_with_data(json!({
            "leave_requests": [{
                "id": "req-1",
                "user_id": "u1",
                "status": "pending",
                "start_date": "2025-01-01",
                "end_date": "2025-01-02"
            }],
            "overtime_requests": []
        }));
        assert!(html.contains(rust_i18n::t!("admin_components.requests.types.leave").as_ref()));
        assert!(html.contains("pending"));
    }

    #[test]
    fn helper_flatten_rows_combines_leave_and_overtime() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        let rows = flatten_request_rows(&json!({
            "leave_requests": [{
                "id": "leave-1",
                "user_id": "u1",
                "status": "pending",
                "start_date": "2025-01-01",
                "end_date": "2025-01-02"
            }],
            "overtime_requests": [{
                "id": "ot-1",
                "user_id": "u2",
                "status": "approved",
                "date": "2025-01-03"
            }]
        }));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].kind_label,
            rust_i18n::t!("admin_components.requests.types.leave")
        );
        assert_eq!(rows[0].target, "2025-01-01 - 2025-01-02");
        assert_eq!(
            rows[1].kind_label,
            rust_i18n::t!("admin_components.requests.types.overtime")
        );
        assert_eq!(rows[1].target, "2025-01-03");
    }

    #[test]
    fn helper_field_label_maps_known_and_unknown_keys() {
        assert_eq!(field_label("user_id"), "ユーザー名");
        assert_eq!(field_label("start_date"), "開始日");
        assert_eq!(field_label("planned_hours"), "予定時間");
        assert_eq!(field_label("status"), "ステータス");
        assert_eq!(field_label("decision_comment"), "決定コメント");
        assert_eq!(field_label("unknown_key"), "unknown_key");
    }

    #[test]
    fn helper_status_display_translates_known_values() {
        assert_eq!(status_display("pending"), "承認待ち".to_string());
        assert_eq!(status_display("approved"), "承認済み".to_string());
        assert_eq!(status_display("rejected"), "却下".to_string());
        assert_eq!(status_display("cancelled"), "取消".to_string());
        assert_eq!(status_display("other"), "other".to_string());
    }

    #[test]
    fn helper_format_field_value_handles_types() {
        assert_eq!(
            format_field_value("status", &json!("pending")),
            Some("承認待ち".to_string())
        );
        assert_eq!(
            format_field_value("reason", &json!("体調不良")),
            Some("体調不良".to_string())
        );
        assert_eq!(
            format_field_value("planned_hours", &json!(2.5)),
            Some("2.5 時間".to_string())
        );
        assert_eq!(
            format_field_value("flag", &json!(true)),
            Some("はい".to_string())
        );
        assert_eq!(format_field_value("reason", &json!(null)), None);
        assert_eq!(format_field_value("reason", &json!("")), None);
        // date fields use slash separator
        assert_eq!(
            format_field_value("start_date", &json!("2025-04-01")),
            Some("2025/04/01".to_string())
        );
        // datetime fields are reformatted (check format, not exact local time)
        let dt_result = format_field_value("created_at", &json!("2025-04-01T12:30:00Z"));
        assert!(dt_result.is_some());
        let dt_str = dt_result.unwrap();
        assert_eq!(dt_str.len(), 19, "YYYY/MM/DD HH:MM:SS = 19 chars");
        assert_eq!(&dt_str[4..5], "/");
        assert_eq!(&dt_str[7..8], "/");
        assert_eq!(&dt_str[10..11], " ");
        assert_eq!(&dt_str[13..14], ":");
        assert_eq!(&dt_str[16..17], ":");
    }

    #[test]
    fn helper_lookup_username_resolves_or_falls_back() {
        let users = vec![crate::api::UserResponse {
            id: "u1".into(),
            username: "alice".into(),
            full_name: "Alice".into(),
            role: "employee".into(),
            is_system_admin: false,
            mfa_enabled: false,
            is_locked: false,
            locked_until: None,
            failed_login_attempts: 0,
            password_expiry_warning_days: None,
            department_id: None,
        }];
        assert_eq!(lookup_username(&users, "u1"), "alice");
        assert_eq!(lookup_username(&users, "unknown"), "unknown");
        assert_eq!(lookup_username(&[], "u1"), "u1");
    }

    #[test]
    fn helper_request_detail_rows_resolves_user_fields() {
        let users = vec![
            crate::api::UserResponse {
                id: "u1".into(),
                username: "alice".into(),
                full_name: "Alice".into(),
                role: "employee".into(),
                is_system_admin: false,
                mfa_enabled: false,
                is_locked: false,
                locked_until: None,
                failed_login_attempts: 0,
                password_expiry_warning_days: None,
                department_id: None,
            },
            crate::api::UserResponse {
                id: "u2".into(),
                username: "bob".into(),
                full_name: "Bob".into(),
                role: "manager".into(),
                is_system_admin: false,
                mfa_enabled: false,
                is_locked: false,
                locked_until: None,
                failed_login_attempts: 0,
                password_expiry_warning_days: None,
                department_id: None,
            },
        ];
        let rows = request_detail_rows(
            &json!({
                "id": "req-1",
                "user_id": "u1",
                "leave_type": "annual",
                "start_date": "2025-04-01",
                "end_date": "2025-04-02",
                "approved_by": "u2",
                "rejected_by": "u1",
                "status": "pending",
                "created_at": "2025-03-01T10:00:00Z"
            }),
            &users,
        );
        let approved_by = rows.iter().find(|(l, _)| l == "承認者").unwrap();
        let rejected_by = rows.iter().find(|(l, _)| l == "却下者").unwrap();
        assert_eq!(approved_by.1, "bob");
        assert_eq!(rejected_by.1, "alice");
    }

    #[test]
    fn helper_request_detail_rows_leave() {
        let rows = request_detail_rows(
            &json!({
                "id": "req-1",
                "user_id": "u1",
                "leave_type": "annual",
                "start_date": "2025-04-01",
                "end_date": "2025-04-02",
                "reason": null,
                "status": "pending",
                "created_at": "2025-03-01T10:00:00Z"
            }),
            &[],
        );
        let labels: Vec<&str> = rows.iter().map(|(l, _)| l.as_str()).collect();
        assert!(!labels.contains(&"ID"), "ID は非表示");
        assert!(labels.contains(&"ユーザー名"));
        assert!(labels.contains(&"開始日"));
        assert!(labels.contains(&"ステータス"));
        assert!(!labels.contains(&"理由"), "null フィールドは除外");
        let status_row = rows.iter().find(|(l, _)| l == "ステータス").unwrap();
        assert_eq!(status_row.1, "承認待ち");
        // 日付はスラッシュ形式
        let start_row = rows.iter().find(|(l, _)| l == "開始日").unwrap();
        assert_eq!(start_row.1, "2025/04/01");
        // datetime は UTC で YYYY/MM/DD HH:MM:SS
        let created_row = rows.iter().find(|(l, _)| l == "申請日時").unwrap();
        assert_eq!(created_row.1.len(), 19);
        assert_eq!(&created_row.1[4..5], "/");
    }

    #[test]
    fn helper_request_detail_rows_overtime() {
        let rows = request_detail_rows(
            &json!({
                "id": "ot-1",
                "user_id": "u2",
                "date": "2025-04-01",
                "planned_hours": 3.0,
                "status": "approved"
            }),
            &[],
        );
        let planned = rows.iter().find(|(l, _)| l == "予定時間").unwrap();
        assert!(
            planned.1.ends_with(" 時間"),
            "予定時間は '時間' で終わること"
        );
        // 対象日もスラッシュ形式
        let date_row = rows.iter().find(|(l, _)| l == "対象日").unwrap();
        assert_eq!(date_row.1, "2025/04/01");
    }

    #[test]
    fn helper_build_action_payload_extracts_id_and_comment() {
        let payload =
            build_request_action_payload(&json!({ "id": "req-1" }), "ok".to_string(), true);
        assert_eq!(payload.id, "req-1");
        assert_eq!(payload.comment, "ok");
        assert!(payload.approve);
    }
}
