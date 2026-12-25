//! 36 協定の上限判定（労基法 36 条）。
//!
//! 上限値はここに持たず、呼び出し側が設定マスタから渡す（共通作業規約 8）。

use chrono::{Datelike, NaiveDate};

#[cfg(kani)]
mod proofs;

/// 平均を判定する最長の月数（労基法 36 条 6 項 3 号）。
pub const LONGEST_AVERAGE_MONTHS: usize = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MonthMinutes {
    pub statutory_excess: i64,
    pub legal_holiday: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitStatus {
    Ok,
    Warning,
    Exceeded,
}

/// 直近 2〜6 か月の各平均のうち最大の値。`recent` は当月を先頭に新しい順で渡す。
///
/// 端数を切り捨てない。上限をわずかに超えた平均が、上限ちょうどに見えてしまうため。
pub fn highest_average(recent: &[MonthMinutes; LONGEST_AVERAGE_MONTHS]) -> i64 {
    let mut total = 0;
    let mut highest = 0;
    for (month_count, month) in (1..).zip(recent) {
        total += month.statutory_excess + month.legal_holiday;
        if month_count > 1 {
            highest = highest.max((total + month_count - 1) / month_count);
        }
    }
    highest
}

pub fn limit_status(value: i64, limit: i64, warning_ratio_percent: i64) -> LimitStatus {
    let warning_at = limit.saturating_mul(warning_ratio_percent) / 100;
    if value > limit {
        LimitStatus::Exceeded
    } else if value >= warning_at {
        LimitStatus::Warning
    } else {
        LimitStatus::Ok
    }
}

/// `month_start` の月を含む年度の初日。
pub fn fiscal_year_start(month_start: NaiveDate, fiscal_start_month: u32) -> Option<NaiveDate> {
    let fiscal_year = if month_start.month() < fiscal_start_month {
        month_start.year() - 1
    } else {
        month_start.year()
    };
    NaiveDate::from_ymd_opt(fiscal_year, fiscal_start_month, 1)
}
