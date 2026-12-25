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
use timekeeper_domain::attendance_classification::DailyClassification;
use timekeeper_infra_postgres::attendance_classification::BatchClassificationSnapshot;

use super::{
    operations::{end_of_month, find_overtime_monitor_settings, OvertimeMonitorSettingsRow},
    RepositoryResult, WorkScheduleRepositoryError,
};

/// 平均を判定する最長の月数（労基法 36 条 6 項 3 号）。
const LONGEST_AVERAGE_MONTHS: u32 = 6;

#[derive(Debug, Clone, Copy, Default)]
struct MonthMinutes {
    statutory_excess: i64,
    legal_holiday: i64,
}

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
    let fiscal_start = fiscal_year_start(month_start, settings.fiscal_year_start_month)?;
    let first_month = fiscal_start.min(months_before(month_start, LONGEST_AVERAGE_MONTHS - 1)?);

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
            month_start,
            fiscal_start,
            &settings,
        )?);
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
    month_start: NaiveDate,
    fiscal_start: NaiveDate,
    settings: &OvertimeMonitorSettingsRow,
) -> RepositoryResult<OvertimeMonitorUserResponse> {
    let month_minutes = months
        .get(&month_start)
        .map_or(0, |minutes| minutes.statutory_excess);
    let fiscal_minutes = months
        .iter()
        .filter(|(month, _)| (fiscal_start..=month_start).contains(*month))
        .map(|(_, minutes)| minutes.statutory_excess)
        .sum();
    let highest_average = highest_average(months, month_start)?;
    let status =
        |value, limit| threshold_status(value, i64::from(limit), settings.warning_ratio_percent);
    Ok(OvertimeMonitorUserResponse {
        user_id: user_id.to_string(),
        month_statutory_excess_minutes: month_minutes,
        fiscal_year_statutory_excess_minutes: fiscal_minutes,
        rolling_average_statutory_excess_minutes: highest_average,
        monthly_status: status(month_minutes, settings.monthly_limit_minutes),
        yearly_status: status(fiscal_minutes, settings.yearly_limit_minutes),
        rolling_average_status: status(highest_average, settings.rolling_average_limit_minutes),
    })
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

/// 当月までの直近 2〜6 か月の各平均のうち最大の値。
///
/// 端数を切り捨てない。上限をわずかに超えた平均が、上限ちょうどに見えてしまうため。
fn highest_average(months: &MinutesByMonth, month_start: NaiveDate) -> RepositoryResult<i64> {
    let mut total = 0;
    let mut highest = 0;
    for months_back in 0..LONGEST_AVERAGE_MONTHS {
        let month = months_before(month_start, months_back)?;
        total += months.get(&month).map_or(0, |minutes| {
            minutes.statutory_excess + minutes.legal_holiday
        });
        if months_back > 0 {
            let month_count = i64::from(months_back) + 1;
            highest = highest.max((total + month_count - 1) / month_count);
        }
    }
    Ok(highest)
}

fn threshold_status(value: i64, limit: i64, warning_ratio_percent: i16) -> OvertimeMonitorStatus {
    let warning_at = limit.saturating_mul(i64::from(warning_ratio_percent)) / 100;
    if value > limit {
        OvertimeMonitorStatus::Exceeded
    } else if value >= warning_at {
        OvertimeMonitorStatus::Warning
    } else {
        OvertimeMonitorStatus::Ok
    }
}

fn fiscal_year_start(
    month_start: NaiveDate,
    fiscal_start_month: i16,
) -> RepositoryResult<NaiveDate> {
    let invalid =
        || WorkScheduleRepositoryError::CorruptData("invalid fiscal year start month".into());
    let fiscal_month = u32::try_from(fiscal_start_month).map_err(|_| invalid())?;
    let fiscal_year = if month_start.month() < fiscal_month {
        month_start.year() - 1
    } else {
        month_start.year()
    };
    NaiveDate::from_ymd_opt(fiscal_year, fiscal_month, 1).ok_or_else(invalid)
}

fn months_before(month_start: NaiveDate, months: u32) -> RepositoryResult<NaiveDate> {
    month_start
        .checked_sub_months(Months::new(months))
        .ok_or_else(|| WorkScheduleRepositoryError::CorruptData("invalid rolling window".into()))
}

fn classification_error(error: MonthlyClassificationError) -> WorkScheduleRepositoryError {
    WorkScheduleRepositoryError::CorruptData(error.to_string())
}
