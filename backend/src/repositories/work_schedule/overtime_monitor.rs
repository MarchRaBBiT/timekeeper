//! 36 協定の上限監視（労基法 36 条）。

use std::collections::HashMap;

use chrono::{Datelike, Duration, Months, NaiveDate};
use sqlx::PgPool;
use timekeeper_app::attendance_classification::{
    classify_resolved_days, ClassificationReadRepository, MonthlyClassificationError,
};
use timekeeper_contract::work_schedules::{
    OvertimeMonitorResponse, OvertimeMonitorStatus, OvertimeMonitorUserResponse,
};
use timekeeper_domain::{
    attendance_classification::DailyClassification,
    overtime_limits::{
        fiscal_year_start, highest_average, limit_status, LimitStatus, MonthMinutes,
        LONGEST_AVERAGE_MONTHS,
    },
};
use timekeeper_infra_postgres::attendance_classification::BatchClassificationSnapshot;

use super::{
    operations::{end_of_month, find_overtime_monitor_settings, OvertimeMonitorSettingsRow},
    RepositoryResult, WorkScheduleRepositoryError,
};

type MinutesByMonth = HashMap<NaiveDate, MonthMinutes>;

pub async fn list_overtime_monitor(
    pool: &PgPool,
    user_ids: &[String],
    year: i32,
    month: u32,
) -> RepositoryResult<OvertimeMonitorResponse> {
    let month_start = NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(|| {
        WorkScheduleRepositoryError::CorruptData("invalid overtime monitor month".into())
    })?;
    let month_end = end_of_month(month_start)?;
    let settings = find_overtime_monitor_settings(pool, month_end).await?;
    let fiscal_start = u32::try_from(settings.fiscal_year_start_month)
        .ok()
        .and_then(|fiscal_month| fiscal_year_start(month_start, fiscal_month))
        .ok_or_else(|| {
            WorkScheduleRepositoryError::CorruptData("invalid fiscal year start month".into())
        })?;
    let recent_months = recent_months(month_start)?;
    let first_month = recent_months
        .iter()
        .copied()
        .fold(fiscal_start, NaiveDate::min);

    // 週の法定労働時間は月初より前の日から通算し、月末の勤務は翌日の法定休日へ及びうる。
    let window_from = first_month - Duration::days(6);
    let window_to = month_end + Duration::days(1);
    let snapshot = BatchClassificationSnapshot::load(pool, user_ids, window_from, window_to)
        .await
        .map_err(classification_error)?;
    let rules = snapshot
        .list_work_rules_effective_until(window_to)
        .await
        .map_err(classification_error)?;

    let mut items = Vec::with_capacity(user_ids.len());
    for user_id in user_ids {
        let resolved = snapshot
            .list_resolved_in_range(user_id, window_from, window_to)
            .await
            .map_err(classification_error)?;
        let actuals = snapshot
            .list_day_actuals_in_range(user_id, window_from, window_to)
            .await
            .map_err(classification_error)?;
        let days = classify_resolved_days(&resolved, actuals, &rules).ok_or_else(|| {
            WorkScheduleRepositoryError::CorruptData(
                "work rule is not configured for overtime monitor period".into(),
            )
        })?;
        items.push(user_response(
            user_id,
            &minutes_by_month(&days),
            &recent_months,
            fiscal_start,
            &settings,
        ));
    }
    items.sort_by(|left, right| left.user_id.cmp(&right.user_id));
    Ok(OvertimeMonitorResponse {
        year,
        month,
        fiscal_year_start_month: fiscal_start.month(),
        items,
    })
}

fn user_response(
    user_id: &str,
    months: &MinutesByMonth,
    recent_months: &[NaiveDate; LONGEST_AVERAGE_MONTHS],
    fiscal_start: NaiveDate,
    settings: &OvertimeMonitorSettingsRow,
) -> OvertimeMonitorUserResponse {
    let recent = recent_months.map(|month| months.get(&month).copied().unwrap_or_default());
    let month_start = recent_months[0];
    let month_minutes = recent[0].statutory_excess;
    let fiscal_minutes = months
        .iter()
        .filter(|(month, _)| (fiscal_start..=month_start).contains(*month))
        .map(|(_, minutes)| minutes.statutory_excess)
        .sum();
    let highest_average = highest_average(&recent);
    let status = |value, limit| {
        contract_status(limit_status(
            value,
            i64::from(limit),
            i64::from(settings.warning_ratio_percent),
        ))
    };
    OvertimeMonitorUserResponse {
        user_id: user_id.to_string(),
        month_statutory_excess_minutes: month_minutes,
        fiscal_year_statutory_excess_minutes: fiscal_minutes,
        rolling_average_statutory_excess_minutes: highest_average,
        monthly_status: status(month_minutes, settings.monthly_limit_minutes),
        yearly_status: status(fiscal_minutes, settings.yearly_limit_minutes),
        rolling_average_status: status(highest_average, settings.rolling_average_limit_minutes),
    }
}

fn minutes_by_month(days: &[DailyClassification]) -> MinutesByMonth {
    days.iter().fold(HashMap::new(), |mut months, day| {
        if let Some(month) = day.work_date.with_day(1) {
            let minutes: &mut MonthMinutes = months.entry(month).or_default();
            minutes.statutory_excess += day.statutory_excess_minutes;
            minutes.legal_holiday += day.legal_holiday_minutes;
        }
        months
    })
}

fn contract_status(status: LimitStatus) -> OvertimeMonitorStatus {
    match status {
        LimitStatus::Ok => OvertimeMonitorStatus::Ok,
        LimitStatus::Warning => OvertimeMonitorStatus::Warning,
        LimitStatus::Exceeded => OvertimeMonitorStatus::Exceeded,
    }
}

/// 当月から過去へさかのぼる各月の初日。
fn recent_months(month_start: NaiveDate) -> RepositoryResult<[NaiveDate; LONGEST_AVERAGE_MONTHS]> {
    let mut months = [month_start; LONGEST_AVERAGE_MONTHS];
    for index in 1..LONGEST_AVERAGE_MONTHS {
        months[index] = months[index - 1]
            .checked_sub_months(Months::new(1))
            .ok_or_else(|| {
                WorkScheduleRepositoryError::CorruptData("invalid rolling window".into())
            })?;
    }
    Ok(months)
}

fn classification_error(error: MonthlyClassificationError) -> WorkScheduleRepositoryError {
    WorkScheduleRepositoryError::CorruptData(error.to_string())
}
