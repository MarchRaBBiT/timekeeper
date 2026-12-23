use leptos::*;
use leptos_router::*;

use crate::{
    components::guard::{RequireAdmin, RequireAuth},
    pages::{
        admin::AdminPage, admin_audit_logs::AdminAuditLogsPage,
        admin_departments::AdminDepartmentsPage, admin_export::AdminExportPage,
        admin_settings::AdminSettingsPage, admin_users::AdminUsersPage, attendance::AttendancePage,
        dashboard::DashboardPage, forgot_password::ForgotPasswordPage, home::HomePage,
        login::LoginPage, mfa::MfaRegisterPage, requests::RequestsPage,
        reset_password::ResetPasswordPage, settings::SettingsPage,
    },
    state::{auth::AuthProvider, locale::LocaleProvider},
};

pub const ROUTE_PATHS: &[&str] = &[
    "/",
    "/login",
    "/forgot-password",
    "/reset-password",
    "/dashboard",
    "/attendance",
    "/requests",
    "/mfa/register",
    "/settings",
    "/admin",
    "/admin/settings",
    "/admin/users",
    "/admin/export",
    "/admin/audit-logs",
    "/admin/departments",
];

pub const PROTECTED_ROUTE_PATHS: &[&str] = &[
    "/dashboard",
    "/attendance",
    "/requests",
    "/mfa/register",
    "/settings",
    "/admin",
    "/admin/settings",
    "/admin/users",
    "/admin/export",
    "/admin/audit-logs",
    "/admin/departments",
];

pub const PUBLIC_ROUTE_PATHS: &[&str] = &["/", "/login", "/forgot-password", "/reset-password"];

pub fn mount_app() {
    mount_to_body(app_root);
}

pub fn app_root() -> impl IntoView {
    provide_context(crate::api::ApiClient::new());
    view! {
        <LocaleProvider>
            <AuthProvider>
                <Router>
                    <Routes>
                        <Route path="/" view=HomePage/>
                        <Route path="/login" view=LoginPage/>
                        <Route path="/forgot-password" view=ForgotPasswordPage/>
                        <Route path="/reset-password" view=ResetPasswordPage/>
                        <Route path="/dashboard" view=ProtectedDashboard/>
                        <Route path="/attendance" view=ProtectedAttendance/>
                        <Route path="/requests" view=ProtectedRequests/>
                        <Route path="/mfa/register" view=ProtectedMfaRegister/>
                        <Route path="/settings" view=ProtectedSettings/>
                        <Route path="/admin" view=ProtectedAdmin/>
                        <Route path="/admin/settings" view=ProtectedAdminSettings/>
                        <Route path="/admin/users" view=ProtectedAdminUsers/>
                        <Route path="/admin/export" view=ProtectedAdminExport/>
                        <Route path="/admin/audit-logs" view=ProtectedAdminAuditLogs/>
                        <Route path="/admin/departments" view=ProtectedAdminDepartments/>
                    </Routes>
                </Router>
            </AuthProvider>
        </LocaleProvider>
    }
}

#[component]
fn ProtectedDashboard() -> impl IntoView {
    view! { <RequireAuth><DashboardPage/></RequireAuth> }
}

#[component]
fn ProtectedAttendance() -> impl IntoView {
    view! { <RequireAuth><AttendancePage/></RequireAuth> }
}

#[component]
fn ProtectedRequests() -> impl IntoView {
    view! { <RequireAuth><RequestsPage/></RequireAuth> }
}

#[component]
fn ProtectedMfaRegister() -> impl IntoView {
    view! { <RequireAuth><MfaRegisterPage/></RequireAuth> }
}

#[component]
fn ProtectedSettings() -> impl IntoView {
    view! { <RequireAuth><SettingsPage/></RequireAuth> }
}

#[component]
fn ProtectedAdmin() -> impl IntoView {
    view! { <RequireAdmin><AdminPage/></RequireAdmin> }
}

#[component]
fn ProtectedAdminSettings() -> impl IntoView {
    view! { <RequireAdmin><AdminSettingsPage/></RequireAdmin> }
}

#[component]
fn ProtectedAdminUsers() -> impl IntoView {
    view! { <RequireAdmin><AdminUsersPage/></RequireAdmin> }
}

#[component]
fn ProtectedAdminExport() -> impl IntoView {
    view! { <RequireAdmin><AdminExportPage/></RequireAdmin> }
}

#[component]
fn ProtectedAdminAuditLogs() -> impl IntoView {
    view! { <RequireAdmin><AdminAuditLogsPage/></RequireAdmin> }
}

#[component]
fn ProtectedAdminDepartments() -> impl IntoView {
    view! { <RequireAdmin><AdminDepartmentsPage/></RequireAdmin> }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn route_paths_include_admin_routes() {
        assert!(ROUTE_PATHS.contains(&"/admin/users"));
        assert!(ROUTE_PATHS.contains(&"/admin/export"));
        assert!(ROUTE_PATHS.contains(&"/admin/settings"));
    }

    #[test]
    fn protected_routes_are_subset_of_all() {
        let all: HashSet<&str> = ROUTE_PATHS.iter().copied().collect();
        for path in PROTECTED_ROUTE_PATHS {
            assert!(
                all.contains(path),
                "protected path missing from ROUTE_PATHS: {}",
                path
            );
        }
    }

    #[test]
    fn no_duplicate_routes() {
        let unique: HashSet<&str> = ROUTE_PATHS.iter().copied().collect();
        assert_eq!(unique.len(), ROUTE_PATHS.len());
    }

    #[test]
    fn public_and_protected_routes_are_disjoint() {
        let protected: HashSet<&str> = PROTECTED_ROUTE_PATHS.iter().copied().collect();
        let public: HashSet<&str> = PUBLIC_ROUTE_PATHS.iter().copied().collect();
        assert!(protected.is_disjoint(&public));
    }

    #[test]
    fn mfa_register_route_is_protected() {
        assert!(PROTECTED_ROUTE_PATHS.contains(&"/mfa/register"));
        assert!(!PUBLIC_ROUTE_PATHS.contains(&"/mfa/register"));
    }

    #[test]
    fn public_routes_are_subset_of_all() {
        let all: HashSet<&str> = ROUTE_PATHS.iter().copied().collect();
        for path in PUBLIC_ROUTE_PATHS {
            assert!(
                all.contains(path),
                "public path missing from ROUTE_PATHS: {}",
                path
            );
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod host_tests {
    use super::*;
    use crate::test_support::helpers::{admin_user, provide_auth};
    use crate::test_support::ssr::{render_to_string, with_local_runtime_async};
    use leptos_router::{RouterIntegrationContext, ServerIntegration};

    #[test]
    fn app_root_renders_route_shell() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        with_local_runtime_async(|| async {
            let runtime = leptos::create_runtime();
            provide_context(RouterIntegrationContext::new(ServerIntegration {
                path: "http://localhost/".to_string(),
            }));
            leptos_reactive::suppress_resource_load(true);
            let html = app_root().into_view().render_to_string().to_string();
            leptos_reactive::suppress_resource_load(false);
            assert!(!html.is_empty());
            runtime.dispose();
        });
    }

    #[test]
    fn protected_views_render_with_auth_context() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        let html = render_to_string(move || {
            provide_context(RouterIntegrationContext::new(ServerIntegration {
                path: "http://localhost/dashboard".to_string(),
            }));
            provide_auth(Some(admin_user(true)));
            view! {
                <Router>
                    <div>
                        <ProtectedDashboard />
                        <ProtectedAttendance />
                        <ProtectedRequests />
                        <ProtectedMfaRegister />
                        <ProtectedSettings />
                        <ProtectedAdmin />
                        <ProtectedAdminSettings />
                        <ProtectedAdminUsers />
                        <ProtectedAdminExport />
                        <ProtectedAdminAuditLogs />
                        <ProtectedAdminDepartments />
                    </div>
                </Router>
            }
        });
        assert!(!html.is_empty());
    }
}
