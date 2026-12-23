use crate::{
    api::{ApiError, CreateWeeklyHolidayRequest, WeeklyHolidayResponse},
    components::{
        error::InlineErrorMessage,
        forms::DatePicker,
        layout::{LoadingSpinner, SuccessMessage},
    },
    pages::admin::utils::WeeklyHolidayFormState,
    utils::time::today_in_app_tz,
};
use leptos::{ev, *};

fn weekly_create_feedback(
    result: Result<WeeklyHolidayResponse, ApiError>,
) -> (Option<String>, Option<ApiError>, Option<chrono::NaiveDate>) {
    match result {
        Ok(created) => (
            Some(
                rust_i18n::t!(
                    "admin_components.weekly_holidays.feedback.created",
                    weekday = crate::pages::admin::utils::weekday_label(created.weekday),
                    date = created.starts_on.format("%Y-%m-%d")
                )
                .into_owned(),
            ),
            None,
            Some(created.starts_on),
        ),
        Err(err) => (None, Some(err), None),
    }
}

fn weekly_delete_feedback(result: Result<(), ApiError>) -> (Option<String>, Option<ApiError>) {
    match result {
        Ok(_) => (
            Some(rust_i18n::t!("admin_components.weekly_holidays.feedback.deleted").into_owned()),
            None,
        ),
        Err(err) => (None, Some(err)),
    }
}

fn weekly_start_hint(system_admin_allowed: bool) -> String {
    if system_admin_allowed {
        rust_i18n::t!("admin_components.weekly_holidays.hints.system_admin").into_owned()
    } else {
        rust_i18n::t!("admin_components.weekly_holidays.hints.admin").into_owned()
    }
}

#[component]
pub fn WeeklyHolidaySection(
    state: WeeklyHolidayFormState,
    resource: Resource<(bool, u32), Result<Vec<WeeklyHolidayResponse>, ApiError>>,
    action: Action<CreateWeeklyHolidayRequest, Result<WeeklyHolidayResponse, ApiError>>,
    delete_action: Action<String, Result<(), ApiError>>,
    reload: RwSignal<u32>,
    message: RwSignal<Option<String>>,
    error: RwSignal<Option<ApiError>>,
    admin_allowed: Memo<bool>,
    system_admin_allowed: Memo<bool>,
) -> impl IntoView {
    let weekday_signal = state.weekday_signal();
    let starts_on_signal = state.starts_on_signal();
    let ends_on_signal = state.ends_on_signal();

    let holidays_loading = resource.loading();
    let holidays_data = Signal::derive(move || {
        resource
            .get()
            .and_then(|result| result.ok())
            .unwrap_or_default()
    });
    let holidays_error = Signal::derive(move || resource.get().and_then(|result| result.err()));

    let create_pending = action.pending();

    // Effects and submission logic
    create_effect(move |_| {
        if let Some(result) = action.value().get() {
            let (next_message, next_error, reset_start) = weekly_create_feedback(result);
            message.set(next_message);
            error.set(next_error);
            if let Some(starts_on) = reset_start {
                state.reset_starts_on(starts_on);
                state.reset_ends_on();
                reload.update(|value| *value = value.wrapping_add(1));
            }
        }
    });

    create_effect(move |_| {
        if let Some(result) = delete_action.value().get() {
            let (next_message, next_error) = weekly_delete_feedback(result);
            let should_reload = next_error.is_none();
            message.set(next_message);
            error.set(next_error);
            if should_reload {
                reload.update(|value| *value = value.wrapping_add(1));
            }
        }
    });

    let on_submit = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        if !admin_allowed.get_untracked() {
            return;
        }
        let min_start = crate::pages::admin::utils::next_allowed_weekly_start(
            today_in_app_tz(),
            system_admin_allowed.get_untracked(),
        );
        message.set(None);
        match state.to_payload(min_start) {
            Ok(payload) => {
                error.set(None);
                action.dispatch(payload);
            }
            Err(err) => error.set(Some(err)),
        }
    };

    let on_refresh = move |_| reload.update(|value| *value = value.wrapping_add(1));

    view! {
        <div class="bg-surface-elevated shadow rounded-lg p-6 space-y-4">
            <div class="flex flex-col gap-1 lg:flex-row lg:items-center lg:justify-between">
                <div>
                    <h2 class="text-lg font-semibold text-fg">
                        {rust_i18n::t!("admin_components.weekly_holidays.title")}
                    </h2>
                    <p class="text-sm text-fg-muted">
                        {rust_i18n::t!("admin_components.weekly_holidays.description")}
                    </p>
                </div>
                <button
                    class="px-3 py-1 rounded border border-border text-sm text-fg hover:bg-action-ghost-bg-hover disabled:opacity-50"
                    disabled={move || holidays_loading.get()}
                    on:click=on_refresh
                >
                    {rust_i18n::t!("admin_components.weekly_holidays.actions.reload")}
                </button>
            </div>
            <form class="grid gap-3 lg:grid-cols-3" on:submit=on_submit>
                <div class="lg:col-span-1">
                    <label class="block text-sm font-bold text-fg-muted ml-1 mb-1.5">{rust_i18n::t!("admin_components.weekly_holidays.fields.weekday")}</label>
                    <div class="relative">
                        <select
                            class="appearance-none w-full rounded-xl border-2 border-form-control-border bg-form-control-bg text-fg py-2.5 px-4 shadow-sm focus:outline-none focus:border-action-primary-border-hover focus:ring-4 focus:ring-action-primary-focus transition-all duration-200"
                            prop:value={move || weekday_signal.get()}
                            on:change=move |ev| weekday_signal.set(event_target_value(&ev))
                        >
                            <option value="0">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.sun")}</option>
                            <option value="1">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.mon")}</option>
                            <option value="2">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.tue")}</option>
                            <option value="3">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.wed")}</option>
                            <option value="4">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.thu")}</option>
                            <option value="5">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.fri")}</option>
                            <option value="6">{rust_i18n::t!("admin_components.weekly_holidays.weekdays.sat")}</option>
                        </select>
                        <div class="pointer-events-none absolute inset-y-0 right-0 flex items-center px-4 text-fg-muted">
                            <i class="fas fa-chevron-down text-xs"></i>
                        </div>
                    </div>
                </div>
                <div class="lg:col-span-1">
                    <DatePicker
                        label=Some("admin_components.weekly_holidays.fields.starts_on")
                        value=starts_on_signal
                    />
                    <p class="text-xs text-fg-muted mt-1">
                        {move || weekly_start_hint(system_admin_allowed.get())}
                    </p>
                </div>
                <div class="lg:col-span-1">
                    <DatePicker
                        label=Some("admin_components.weekly_holidays.fields.ends_on")
                        value=ends_on_signal
                    />
                </div>
                <div class="lg:col-span-3">
                    <button
                        type="submit"
                        class="w-full lg:w-auto px-4 py-2 rounded bg-action-primary-bg text-action-primary-text hover:bg-action-primary-bg-hover disabled:opacity-50"
                        disabled={move || create_pending.get()}
                    >
                        {move || if create_pending.get() {
                            rust_i18n::t!("admin_components.weekly_holidays.actions.creating")
                        } else {
                            rust_i18n::t!("admin_components.weekly_holidays.actions.create")
                        }}
                    </button>
                </div>
            </form>
            <Show when=move || error.get().is_some()>
                <InlineErrorMessage error={error.into()} />
            </Show>
            <Show when=move || message.get().is_some()>
                <SuccessMessage message={message.get().unwrap_or_default()} />
            </Show>
            <Show when=move || holidays_error.get().is_some()>
                <InlineErrorMessage error={holidays_error} />
            </Show>
            <Show when=move || holidays_loading.get()>
                <div class="flex items-center gap-2 text-sm text-fg-muted">
                    <LoadingSpinner />
                    <span>{rust_i18n::t!("admin_components.weekly_holidays.loading")}</span>
                </div>
            </Show>
            <Show when=move || !holidays_loading.get() && holidays_data.get().is_empty()>
                <p class="text-sm text-fg-muted">{rust_i18n::t!("admin_components.weekly_holidays.empty")} </p>
            </Show>
            <Show when=move || !holidays_loading.get() && !holidays_data.get().is_empty()>
                <div class="overflow-x-auto">
                    <table class="min-w-full divide-y divide-border text-sm">
                        <thead class="bg-surface-muted">
                            <tr>
                                <th class="px-4 py-2 text-left text-fg-muted">{rust_i18n::t!("admin_components.weekly_holidays.table.weekday")}</th>
                                <th class="px-4 py-2 text-left text-fg-muted">{rust_i18n::t!("admin_components.weekly_holidays.table.configured_period")}</th>
                                <th class="px-4 py-2 text-left text-fg-muted">{rust_i18n::t!("admin_components.weekly_holidays.table.effective_period")}</th>
                                <th class="px-4 py-2 text-right text-fg-muted">{rust_i18n::t!("admin_components.weekly_holidays.table.actions")}</th>
                            </tr>
                        </thead>
                        <tbody class="divide-y divide-border">
                            <For
                                each=move || holidays_data.get()
                                key=|item| item.id.clone()
                                children=move |item| {
                                    view! {
                                        <tr>
                                            <td class="px-4 py-2 text-fg">{crate::pages::admin::utils::weekday_label(item.weekday)}</td>
                                            <td class="px-4 py-2 text-fg-muted">
                                                {format!(
                                                    "{} - {}",
                                                    item.starts_on.format("%Y-%m-%d"),
                                                    item
                                                        .ends_on
                                                        .map(|d| d.format("%Y-%m-%d").to_string())
                                                        .unwrap_or_else(|| rust_i18n::t!("admin_components.weekly_holidays.table.unset").into_owned())
                                                )}
                                            </td>
                                            <td class="px-4 py-2 text-fg-muted">
                                                {format!(
                                                    "{} - {}",
                                                    item.enforced_from.format("%Y-%m-%d"),
                                                    item
                                                        .enforced_to
                                                        .map(|d| d.format("%Y-%m-%d").to_string())
                                                        .unwrap_or_else(|| rust_i18n::t!("admin_components.weekly_holidays.table.active").into_owned())
                                                )}
                                            </td>
                                            <td class="px-4 py-2 text-right">
                                                <button
                                                    class="text-action-danger-bg hover:text-action-danger-bg-hover disabled:opacity-50"
                                                    disabled={move || delete_action.pending().get()}
                                                    on:click={
                                                        let id = item.id.clone();
                                                        move |_| {
                                                            if let Some(window) = web_sys::window() {
                                                                if let Ok(true) = window.confirm_with_message(
                                                                    rust_i18n::t!("admin_components.weekly_holidays.confirm_delete").as_ref()
                                                                ) {
                                                                    delete_action.dispatch(id.clone());
                                                                }
                                                            }
                                                        }
                                                    }
                                                >
                                                    {rust_i18n::t!("admin_components.weekly_holidays.actions.delete")}
                                                </button>
                                            </td>
                                        </tr>
                                    }
                                }
                            />
                        </tbody>
                    </table>
                </div>
            </Show>
        </div>
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod host_tests {
    use super::*;
    use crate::test_support::helpers::set_test_locale;
    use crate::test_support::ssr::render_to_string;

    fn sample_item() -> WeeklyHolidayResponse {
        WeeklyHolidayResponse {
            id: "wh1".into(),
            weekday: 1,
            starts_on: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            ends_on: None,
            enforced_from: chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            enforced_to: None,
        }
    }

    fn render_with_resource(
        items: Vec<WeeklyHolidayResponse>,
        admin_allowed: bool,
        system_admin_allowed: bool,
    ) -> String {
        render_to_string(move || {
            let state = WeeklyHolidayFormState::new("1", "2025-01-02".into());
            let resource = Resource::new(|| (true, 0u32), |_| async move { Ok(Vec::new()) });
            resource.set(Ok(items.clone()));
            let action =
                create_action(|_: &CreateWeeklyHolidayRequest| async move { Ok(sample_item()) });
            let delete_action = create_action(|_: &String| async move { Ok(()) });
            let reload = create_rw_signal(0u32);
            let message = create_rw_signal(None::<String>);
            let error = create_rw_signal(None::<ApiError>);
            let admin_allowed = create_memo(move |_| admin_allowed);
            let system_admin_allowed = create_memo(move |_| system_admin_allowed);
            view! {
                <WeeklyHolidaySection
                    state=state
                    resource=resource
                    action=action
                    delete_action=delete_action
                    reload=reload
                    message=message
                    error=error
                    admin_allowed=admin_allowed
                    system_admin_allowed=system_admin_allowed
                />
            }
        })
    }

    #[test]
    fn weekly_holiday_section_renders_empty_state() {
        let _locale = set_test_locale("ja");
        let html = render_with_resource(Vec::new(), true, false);
        assert!(html.contains(rust_i18n::t!("admin_components.weekly_holidays.title").as_ref()));
        assert!(html.contains(rust_i18n::t!("admin_components.weekly_holidays.empty").as_ref()));
    }

    #[test]
    fn weekly_holiday_section_renders_table() {
        let _locale = set_test_locale("ja");
        let html = render_with_resource(vec![sample_item()], true, true);
        assert!(html.contains(rust_i18n::t!("admin_components.weekly_holidays.title").as_ref()));
        assert!(html.contains(rust_i18n::t!("common.time.weekdays.mon").as_ref()));
    }

    #[test]
    fn helper_feedback_and_hint_cover_success_and_error_paths() {
        let _locale = crate::test_support::helpers::set_test_locale("en");
        let created = sample_item();
        let (create_msg, create_err, reset_start) = weekly_create_feedback(Ok(created));
        assert_eq!(
            create_msg.as_deref(),
            Some(
                rust_i18n::t!(
                    "admin_components.weekly_holidays.feedback.created",
                    weekday = crate::pages::admin::utils::weekday_label(1),
                    date = "2025-01-01"
                )
                .as_ref()
            )
        );
        assert!(create_err.is_none());
        assert_eq!(
            reset_start.map(|d| d.to_string()).as_deref(),
            Some("2025-01-01")
        );

        let (create_fail_msg, create_fail_err, create_fail_start) =
            weekly_create_feedback(Err(ApiError::unknown("create failed")));
        assert!(create_fail_msg.is_none());
        assert_eq!(create_fail_err.expect("error").error, "create failed");
        assert!(create_fail_start.is_none());

        let (delete_ok_msg, delete_ok_err) = weekly_delete_feedback(Ok(()));
        assert_eq!(
            delete_ok_msg.as_deref(),
            Some(rust_i18n::t!("admin_components.weekly_holidays.feedback.deleted").as_ref())
        );
        assert!(delete_ok_err.is_none());

        let (delete_err_msg, delete_err) =
            weekly_delete_feedback(Err(ApiError::unknown("delete failed")));
        assert!(delete_err_msg.is_none());
        assert_eq!(delete_err.expect("error").error, "delete failed");

        assert_eq!(
            weekly_start_hint(true),
            rust_i18n::t!("admin_components.weekly_holidays.hints.system_admin")
        );
        assert_eq!(
            weekly_start_hint(false),
            rust_i18n::t!("admin_components.weekly_holidays.hints.admin")
        );
    }
}
