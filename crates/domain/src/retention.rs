//! 保存期間の純ロジック。規則 `RET-*` は docs/design-docs/data-retention.md を正とする。
//!
//! 年数はここに持たず、呼び出し側が設定マスタから渡す（共通作業規約 8）。
//! 削除要求の承認は入力に含めない。承認によって法定保存が解除される経路を作らないため。

use chrono::{Datelike, NaiveDate};

#[cfg(kani)]
mod proofs;

/// 起算日を決める日付。`None` は未確定を表す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionBasis {
    /// 打刻・休憩・勤怠修正。
    Attendance {
        closed_on: Option<NaiveDate>,
        last_updated_on: NaiveDate,
        wage_due_on: Option<NaiveDate>,
    },
    /// 休暇・残業申請。
    WorkRequest {
        requested_for: NaiveDate,
        decided_on: Option<NaiveDate>,
        wage_due_on: Option<NaiveDate>,
    },
    /// 有給台帳。
    LeaveLedger {
        grant_base_date: NaiveDate,
        wage_due_on: Option<NaiveDate>,
        has_live_grant: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionPeriod {
    Years(u32),
    Forever,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionRule {
    pub statutory_minimum_years: u32,
    pub configured: RetentionPeriod,
    pub legal_hold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainReason {
    LegalHold,
    Forever,
    LiveGrant,
    /// 起算日または満了日を確定できない。
    Undetermined,
    WithinPeriod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeDecision {
    Deletable,
    Retain(RetainReason),
}

/// 起算日。必要な日付が一つでも未確定なら `None`。
pub fn retention_starts_on(basis: &RetentionBasis) -> Option<NaiveDate> {
    match *basis {
        RetentionBasis::Attendance {
            closed_on,
            last_updated_on,
            wage_due_on,
        } => Some(closed_on?.max(last_updated_on).max(wage_due_on?)),
        RetentionBasis::WorkRequest {
            requested_for,
            decided_on,
            wage_due_on,
        } => Some(requested_for.max(decided_on?).max(wage_due_on?)),
        RetentionBasis::LeaveLedger {
            grant_base_date,
            wage_due_on,
            ..
        } => Some(same_day_after_years(grant_base_date, 1)?.max(wage_due_on?)),
    }
}

/// 保存期間が満了した翌日。起算日は期間に算入しない。
pub fn first_deletable_on(starts_on: NaiveDate, years: u32) -> Option<NaiveDate> {
    same_day_after_years(starts_on.succ_opt()?, years)
}

pub fn purge_decision(
    basis: &RetentionBasis,
    rule: &RetentionRule,
    as_of: NaiveDate,
) -> PurgeDecision {
    if rule.legal_hold {
        return PurgeDecision::Retain(RetainReason::LegalHold);
    }
    let RetentionPeriod::Years(configured_years) = rule.configured else {
        return PurgeDecision::Retain(RetainReason::Forever);
    };
    if matches!(
        basis,
        RetentionBasis::LeaveLedger {
            has_live_grant: true,
            ..
        }
    ) {
        return PurgeDecision::Retain(RetainReason::LiveGrant);
    }
    let years = configured_years.max(rule.statutory_minimum_years);
    match retention_starts_on(basis).and_then(|start| first_deletable_on(start, years)) {
        None => PurgeDecision::Retain(RetainReason::Undetermined),
        Some(deletable_on) if as_of < deletable_on => {
            PurgeDecision::Retain(RetainReason::WithinPeriod)
        }
        Some(_) => PurgeDecision::Deletable,
    }
}

/// `years` 年後の応当日。応当日が無い 2 月 29 日は 3 月 1 日とする。
///
/// chrono の月加算は 2 月 28 日へ丸めるため使わない。満了日当日に削除できてしまう。
fn same_day_after_years(date: NaiveDate, years: u32) -> Option<NaiveDate> {
    let year = date.year().checked_add(i32::try_from(years).ok()?)?;
    NaiveDate::from_ymd_opt(year, date.month(), date.day())
        .or_else(|| NaiveDate::from_ymd_opt(year, 3, 1))
}
