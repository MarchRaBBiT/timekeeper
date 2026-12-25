use super::{
    repository::AdminUsersRepository,
    utils::{InviteFormState, MessageState},
};
use crate::api::{
    AdminSessionResponse, ApiClient, ApiError, ArchivedUserResponse, BulkImportResponse,
    CreateUser, DepartmentResponse, PiiProtectedResponse, UserResponse,
};
use crate::state::auth::use_auth;
use leptos::*;
use std::rc::Rc;

type UsersResource =
    Resource<(bool, u32), Result<PiiProtectedResponse<Vec<UserResponse>>, ApiError>>;

/// Tab selection for user management page
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum UserTab {
    #[default]
    Active,
    Archived,
}

#[derive(Clone, Copy)]
pub struct AdminUsersViewModel {
    pub invite_form: InviteFormState,
    pub invite_messages: MessageState,
    pub drawer_messages: MessageState,
    pub selected_user: RwSignal<Option<UserResponse>>,
    pub selected_archived_user: RwSignal<Option<ArchivedUserResponse>>,
    pub user_sessions_resource:
        Resource<(bool, Option<String>), Result<Vec<AdminSessionResponse>, ApiError>>,
    pub pii_masked: RwSignal<bool>,
    pub active_tab: RwSignal<UserTab>,
    pub users_resource: UsersResource,
    pub archived_users_resource: Resource<(bool, u32), Result<Vec<ArchivedUserResponse>, ApiError>>,
    pub invite_action: Action<CreateUser, Result<UserResponse, ApiError>>,
    pub reset_mfa_action: Action<String, Result<(), ApiError>>,
    pub unlock_user_action: Action<String, Result<(), ApiError>>,
    pub revoke_user_session_action: Action<String, Result<(), ApiError>>,
    /// Delete a user: (user_id, hard_delete)
    pub delete_user_action: Action<(String, bool), Result<(), ApiError>>,
    /// Restore an archived user
    pub restore_archived_action: Action<String, Result<(), ApiError>>,
    /// Delete an archived user permanently
    pub delete_archived_action: Action<String, Result<(), ApiError>>,
    pub is_system_admin: Memo<bool>,
    pub departments_resource: Resource<bool, Result<Vec<DepartmentResponse>, ApiError>>,
    pub import_action: Action<String, Result<BulkImportResponse, ApiError>>,
    pub import_messages: MessageState,
}

pub fn use_admin_users_view_model() -> AdminUsersViewModel {
    let (auth, _) = use_auth();
    let api = use_context::<ApiClient>().unwrap_or_else(ApiClient::new);
    let repo = AdminUsersRepository::new_with_client(Rc::new(api));

    let is_system_admin = create_memo(move |_| {
        auth.get()
            .user
            .as_ref()
            .map(|user| user.is_system_admin)
            .unwrap_or(false)
    });

    let invite_form = InviteFormState::default();
    let invite_messages = MessageState::default();
    let drawer_messages = MessageState::default();
    let selected_user = create_rw_signal(None::<UserResponse>);
    let selected_archived_user = create_rw_signal(None::<ArchivedUserResponse>);
    let pii_masked = create_rw_signal(false);
    let active_tab = create_rw_signal(UserTab::Active);

    let repo_sessions = repo.clone();
    let user_sessions_resource = create_resource(
        move || {
            (
                is_system_admin.get(),
                selected_user.get().map(|user| user.id.clone()),
            )
        },
        move |(allowed, maybe_user_id)| {
            let repo = repo_sessions.clone();
            async move {
                if !allowed {
                    Err(ApiError::validation(
                        rust_i18n::t!("pages.admin_users.errors.system_admin_only").to_string(),
                    ))
                } else if let Some(user_id) = maybe_user_id {
                    repo.fetch_user_sessions(user_id).await
                } else {
                    Ok(Vec::new())
                }
            }
        },
    );

    // Active users resource
    let repo_resource = repo.clone();
    let users_resource = create_resource(
        move || (is_system_admin.get(), 0u32),
        move |(allowed, _reload)| {
            let repo = repo_resource.clone();
            let pii_masked = pii_masked;
            async move {
                if !allowed {
                    Err(ApiError::validation(
                        rust_i18n::t!("pages.admin_users.errors.system_admin_only").to_string(),
                    ))
                } else {
                    let response = repo.fetch_users().await?;
                    pii_masked.set(response.pii_masked);
                    Ok(response)
                }
            }
        },
    );

    // Archived users resource
    let repo_archived = repo.clone();
    let archived_users_resource = create_resource(
        move || (is_system_admin.get(), 0u32),
        move |(allowed, _reload)| {
            let repo = repo_archived.clone();
            async move {
                if !allowed {
                    Err(ApiError::validation(
                        rust_i18n::t!("pages.admin_users.errors.system_admin_only").to_string(),
                    ))
                } else {
                    repo.fetch_archived_users().await
                }
            }
        },
    );

    let repo_invite = repo.clone();
    let invite_action = create_action(move |payload: &CreateUser| {
        let repo = repo_invite.clone();
        let payload = payload.clone();
        async move { repo.invite_user(payload).await }
    });

    let repo_reset = repo.clone();
    let reset_mfa_action = create_action(move |user_id: &String| {
        let repo = repo_reset.clone();
        let user_id = user_id.clone();
        async move { repo.reset_user_mfa(user_id).await }
    });

    let repo_delete = repo.clone();
    let delete_user_action = create_action(move |args: &(String, bool)| {
        let repo = repo_delete.clone();
        let (user_id, hard) = args.clone();
        async move { repo.delete_user(user_id, hard).await }
    });

    let repo_unlock = repo.clone();
    let unlock_user_action = create_action(move |user_id: &String| {
        let repo = repo_unlock.clone();
        let user_id = user_id.clone();
        async move { repo.unlock_user(user_id).await }
    });

    let repo_revoke_session = repo.clone();
    let revoke_user_session_action = create_action(move |session_id: &String| {
        let repo = repo_revoke_session.clone();
        let session_id = session_id.clone();
        async move { repo.revoke_user_session(session_id).await }
    });

    let repo_restore = repo.clone();
    let restore_archived_action = create_action(move |user_id: &String| {
        let repo = repo_restore.clone();
        let user_id = user_id.clone();
        async move { repo.restore_archived_user(user_id).await }
    });

    let repo_depts = repo.clone();
    let departments_resource = create_resource(
        move || is_system_admin.get(),
        move |allowed| {
            let repo = repo_depts.clone();
            async move {
                if !allowed {
                    Err(ApiError::validation(
                        rust_i18n::t!("pages.admin_users.errors.system_admin_only").to_string(),
                    ))
                } else {
                    repo.fetch_departments().await
                }
            }
        },
    );

    let repo_delete_archived = repo.clone();
    let delete_archived_action = create_action(move |user_id: &String| {
        let repo = repo_delete_archived.clone();
        let user_id = user_id.clone();
        async move { repo.delete_archived_user(user_id).await }
    });

    let import_messages = MessageState::default();
    let repo_import = repo.clone();
    let import_action = create_action(move |csv: &String| {
        let repo = repo_import.clone();
        let csv = csv.clone();
        async move { repo.bulk_import_users(csv).await }
    });

    // Effects for action success
    create_effect(move |_| {
        if let Some(result) = invite_action.value().get() {
            match result {
                Ok(user) => {
                    invite_messages.set_success(
                        rust_i18n::t!(
                            "pages.admin_users.messages.invite_success",
                            username = user.username.as_str()
                        )
                        .to_string(),
                    );
                    invite_form.reset();
                    users_resource.refetch();
                }
                Err(err) => {
                    invite_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = reset_mfa_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.reset_mfa_success").to_string(),
                    );
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = delete_user_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.delete_user_success").to_string(),
                    );
                    selected_user.set(None);
                    users_resource.refetch();
                    archived_users_resource.refetch();
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = unlock_user_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.unlock_user_success").to_string(),
                    );
                    users_resource.refetch();
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = revoke_user_session_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.revoke_session_success")
                            .to_string(),
                    );
                    user_sessions_resource.refetch();
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = restore_archived_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.restore_archived_user_success")
                            .to_string(),
                    );
                    selected_archived_user.set(None);
                    users_resource.refetch();
                    archived_users_resource.refetch();
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = delete_archived_action.value().get() {
            match result {
                Ok(_) => {
                    drawer_messages.set_success(
                        rust_i18n::t!("pages.admin_users.messages.delete_archived_user_success")
                            .to_string(),
                    );
                    selected_archived_user.set(None);
                    archived_users_resource.refetch();
                }
                Err(err) => {
                    drawer_messages.set_error(err);
                }
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = import_action.value().get() {
            match result {
                Ok(resp) => {
                    if resp.imported > 0 {
                        users_resource.refetch();
                        import_messages
                            .set_success(format!("{} 件インポートしました。", resp.imported));
                    } else {
                        // Validation errors — the BulkImportResponse is passed through to the UI
                        // via import_action.value(), so no additional message is needed here.
                    }
                }
                Err(err) => {
                    import_messages.set_error(err);
                }
            }
        }
    });

    AdminUsersViewModel {
        invite_form,
        invite_messages,
        drawer_messages,
        selected_user,
        selected_archived_user,
        user_sessions_resource,
        pii_masked,
        active_tab,
        users_resource,
        archived_users_resource,
        invite_action,
        reset_mfa_action,
        unlock_user_action,
        revoke_user_session_action,
        delete_user_action,
        restore_archived_action,
        delete_archived_action,
        is_system_admin,
        departments_resource,
        import_action,
        import_messages,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod host_tests {
    use super::*;
    use crate::api::test_support::mock::*;
    use crate::test_support::helpers::{admin_user, provide_auth};
    use crate::test_support::ssr::{render_to_string, with_local_runtime_async};

    #[test]
    fn admin_users_view_model_initializes() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/users");
            then.status(200).json_body(serde_json::json!([{
                "id": "u1",
                "username": "alice",
                "full_name": "Alice Example",
                "role": "admin",
                "is_system_admin": true,
                "mfa_enabled": false
            }]));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/archived-users");
            then.status(200).json_body(serde_json::json!([]));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/departments");
            then.status(200).json_body(serde_json::json!([]));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/users/u1/sessions");
            then.status(200).json_body(serde_json::json!([{
                "id": "session-1",
                "user_id": "u1",
                "device_label": "Chrome on macOS",
                "created_at": "2026-03-10T10:00:00Z",
                "last_seen_at": "2026-03-10T10:30:00Z",
                "expires_at": "2026-03-17T10:00:00Z",
                "is_current": false
            }]));
        });

        let server = server.clone();
        let html = render_to_string(move || {
            provide_auth(Some(admin_user(true)));
            provide_context(ApiClient::new_with_base_url(&server.url("/api")));
            let vm = use_admin_users_view_model();
            assert!(matches!(vm.active_tab.get_untracked(), UserTab::Active));
            view! { <div>{vm.invite_form.role.get()}</div> }
        });
        assert!(html.contains("employee"));
    }

    fn mock_server_for_actions() -> MockServer {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/users");
            then.status(200).json_body(serde_json::json!([{
                "id": "u1",
                "username": "alice",
                "full_name": "Alice Example",
                "role": "member",
                "is_system_admin": false,
                "mfa_enabled": false
            }]));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/departments");
            then.status(200).json_body(serde_json::json!([]));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/archived-users");
            then.status(200).json_body(serde_json::json!([{
                "id": "a1",
                "username": "retired",
                "full_name": "Retired User",
                "role": "member",
                "is_system_admin": false,
                "archived_at": "2026-01-01T00:00:00Z",
                "archived_by": "u-admin"
            }]));
        });
        server.mock(|when, then| {
            when.method(POST).path("/api/admin/users");
            then.status(200).json_body(serde_json::json!({
                "id": "u2",
                "username": "new-user",
                "full_name": "New User",
                "role": "member",
                "is_system_admin": false,
                "mfa_enabled": false
            }));
        });
        server.mock(|when, then| {
            when.method(POST).path("/api/admin/users/u1/reset-mfa");
            then.status(200).json_body(serde_json::json!({}));
        });
        server.mock(|when, then| {
            when.method(DELETE).path("/api/admin/users/u1");
            then.status(200).json_body(serde_json::json!({}));
        });
        server.mock(|when, then| {
            when.method(GET).path("/api/admin/users/u1/sessions");
            then.status(200).json_body(serde_json::json!([{
                "id": "session-1",
                "user_id": "u1",
                "device_label": "Chrome on macOS",
                "created_at": "2026-03-10T10:00:00Z",
                "last_seen_at": "2026-03-10T10:30:00Z",
                "expires_at": "2026-03-17T10:00:00Z",
                "is_current": false
            }]));
        });
        server.mock(|when, then| {
            when.method(DELETE).path("/api/admin/sessions/session-1");
            then.status(200).json_body(serde_json::json!({}));
        });
        server.mock(|when, then| {
            when.method(POST)
                .path("/api/admin/archived-users/a1/restore");
            then.status(200).json_body(serde_json::json!({}));
        });
        server.mock(|when, then| {
            when.method(DELETE).path("/api/admin/archived-users/a1");
            then.status(200).json_body(serde_json::json!({}));
        });
        server
    }

    #[test]
    fn admin_users_actions_update_messages() {
        with_local_runtime_async(|| async {
            let runtime = leptos::create_runtime();
            let server = mock_server_for_actions();
            provide_auth(Some(admin_user(true)));
            provide_context(ApiClient::new_with_base_url(&server.url("/api")));
            let vm = use_admin_users_view_model();

            vm.invite_action.dispatch(CreateUser {
                username: "new-user".into(),
                password: "password".into(),
                full_name: "New User".into(),
                email: "new@example.com".into(),
                role: "member".into(),
                is_system_admin: false,
                department_id: None,
            });
            for _ in 0..10 {
                if vm.invite_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let invite_result = vm.invite_action.value().get();
            match invite_result {
                Some(Ok(user)) => assert_eq!(user.username, "new-user"),
                other => panic!("invite action did not succeed: {:?}", other),
            }

            vm.reset_mfa_action.dispatch("u1".into());
            for _ in 0..10 {
                if vm.reset_mfa_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let reset_result = vm.reset_mfa_action.value().get();
            assert!(matches!(reset_result, Some(Ok(()))));

            vm.selected_user.set(Some(UserResponse {
                id: "u1".into(),
                username: "alice".into(),
                full_name: "Alice Example".into(),
                role: "member".into(),
                is_system_admin: false,
                mfa_enabled: false,
                is_locked: false,
                locked_until: None,
                failed_login_attempts: 0,
                password_expiry_warning_days: None,
                department_id: None,
            }));
            vm.user_sessions_resource.refetch();
            for _ in 0..10 {
                if matches!(vm.user_sessions_resource.get(), Some(Ok(ref list)) if list.len() == 1)
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let sessions = vm.user_sessions_resource.get();
            assert!(matches!(sessions, Some(Ok(list)) if list.len() == 1));

            vm.revoke_user_session_action.dispatch("session-1".into());
            for _ in 0..10 {
                if vm.revoke_user_session_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let revoke_session_result = vm.revoke_user_session_action.value().get();
            assert!(matches!(revoke_session_result, Some(Ok(()))));

            vm.delete_user_action.dispatch(("u1".into(), false));
            for _ in 0..10 {
                if vm.delete_user_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let delete_result = vm.delete_user_action.value().get();
            assert!(matches!(delete_result, Some(Ok(()))));

            vm.restore_archived_action.dispatch("a1".into());
            for _ in 0..10 {
                if vm.restore_archived_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let restore_result = vm.restore_archived_action.value().get();
            assert!(matches!(restore_result, Some(Ok(()))));

            vm.delete_archived_action.dispatch("a1".into());
            for _ in 0..10 {
                if vm.delete_archived_action.value().get().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let delete_archived_result = vm.delete_archived_action.value().get();
            assert!(matches!(delete_archived_result, Some(Ok(()))));

            runtime.dispose();
        });
    }
}
