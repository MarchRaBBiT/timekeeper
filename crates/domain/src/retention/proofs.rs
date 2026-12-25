//! 保存期間の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 各証明は docs/design-docs/data-retention.md の規則 `RET-*` に対応し、対応表は harness-contract が照合する。
//! 期待値は実装の式を写さず、年・月・日の比較として書く。
//! 日付は 2000〜2100 年、年数は 0〜100 年に限った有界検証とする。

use super::*;

fn any_date() -> NaiveDate {
    let year: u16 = kani::any();
    let month: u8 = kani::any();
    let day: u8 = kani::any();
    kani::assume((2000..=2100).contains(&year));
    kani::assume((1..=12).contains(&month) && (1..=31).contains(&day));
    let date = NaiveDate::from_ymd_opt(i32::from(year), u32::from(month), u32::from(day));
    kani::assume(date.is_some());
    date.unwrap()
}

fn any_optional_date() -> Option<NaiveDate> {
    kani::any::<bool>().then(any_date)
}

fn any_years() -> u32 {
    let years: u8 = kani::any();
    kani::assume(years <= 100);
    u32::from(years)
}

fn any_basis() -> RetentionBasis {
    match kani::any::<u8>() % 3 {
        0 => RetentionBasis::Attendance {
            closed_on: any_optional_date(),
            last_updated_on: any_date(),
            wage_due_on: any_optional_date(),
        },
        1 => RetentionBasis::WorkRequest {
            requested_for: any_date(),
            decided_on: any_optional_date(),
            wage_due_on: any_optional_date(),
        },
        _ => RetentionBasis::LeaveLedger {
            grant_base_date: any_date(),
            wage_due_on: any_optional_date(),
            has_live_grant: kani::any(),
        },
    }
}

fn any_rule() -> RetentionRule {
    RetentionRule {
        statutory_minimum_years: any_years(),
        configured: if kani::any() {
            RetentionPeriod::Years(any_years())
        } else {
            RetentionPeriod::Forever
        },
        legal_hold: kani::any(),
    }
}

/// `date` が `origin` の `years` 年後の応当日以降か。応当日が無ければ翌日以降を指す。
fn reaches_anniversary(origin: NaiveDate, years: u32, date: NaiveDate) -> bool {
    let elapsed = date.year() - origin.year();
    let years = years as i32;
    elapsed > years
        || (elapsed == years && (date.month(), date.day()) >= (origin.month(), origin.day()))
}

fn assert_is_latest<const N: usize>(start: NaiveDate, dates: [NaiveDate; N]) {
    assert!(dates.iter().all(|date| *date <= start));
    assert!(dates.iter().any(|date| *date == start));
}

/// RET-01
#[kani::proof]
#[kani::unwind(4)]
fn attendance_starts_on_the_latest_date() {
    let (closed, updated, wage_due) = (any_date(), any_date(), any_date());
    let start = retention_starts_on(&RetentionBasis::Attendance {
        closed_on: Some(closed),
        last_updated_on: updated,
        wage_due_on: Some(wage_due),
    });
    assert_is_latest(start.unwrap(), [closed, updated, wage_due]);
    kani::cover!(wage_due > closed && wage_due > updated);
}

/// RET-02
#[kani::proof]
#[kani::unwind(4)]
fn work_request_starts_on_the_latest_date() {
    let (requested, decided, wage_due) = (any_date(), any_date(), any_date());
    let start = retention_starts_on(&RetentionBasis::WorkRequest {
        requested_for: requested,
        decided_on: Some(decided),
        wage_due_on: Some(wage_due),
    });
    assert_is_latest(start.unwrap(), [requested, decided, wage_due]);
}

/// RET-03
#[kani::proof]
fn leave_ledger_starts_after_one_year_or_on_the_wage_due_date() {
    let (base, wage_due) = (any_date(), any_date());
    let start = retention_starts_on(&RetentionBasis::LeaveLedger {
        grant_base_date: base,
        wage_due_on: Some(wage_due),
        has_live_grant: kani::any(),
    })
    .unwrap();

    assert!(start >= wage_due && reaches_anniversary(base, 1, start));
    // 支払期日より後になるのは、1 年経過時そのものであるときだけ。
    assert!(start == wage_due || !reaches_anniversary(base, 1, start.pred_opt().unwrap()));
    kani::cover!(start == wage_due);
    kani::cover!(start > wage_due);
}

/// RET-04
#[kani::proof]
fn an_undetermined_date_prevents_deletion() {
    let basis = any_basis();
    let undetermined = match basis {
        RetentionBasis::Attendance {
            closed_on,
            wage_due_on,
            ..
        } => closed_on.is_none() || wage_due_on.is_none(),
        RetentionBasis::WorkRequest {
            decided_on,
            wage_due_on,
            ..
        } => decided_on.is_none() || wage_due_on.is_none(),
        RetentionBasis::LeaveLedger { wage_due_on, .. } => wage_due_on.is_none(),
    };
    kani::assume(undetermined);

    let decision = purge_decision(&basis, &any_rule(), any_date());

    assert!(matches!(decision, PurgeDecision::Retain(_)));
    kani::cover!(decision == PurgeDecision::Retain(RetainReason::Undetermined));
}

/// RET-05
#[kani::proof]
fn a_record_is_deletable_only_after_the_period_ends() {
    let (start, as_of, years) = (any_date(), any_date(), any_years());
    let deletable_on = first_deletable_on(start, years).unwrap();

    assert_eq!(
        as_of >= deletable_on,
        reaches_anniversary(start.succ_opt().unwrap(), years, as_of)
    );
    kani::cover!(as_of == deletable_on && years > 0);
    // 応当日が無い年に満了する場合。
    kani::cover!(start.succ_opt().unwrap().day() == 29 && deletable_on.day() == 1);
}

/// RET-06
#[kani::proof]
fn configuration_cannot_shorten_the_statutory_period() {
    let (basis, rule, as_of) = (any_basis(), any_rule(), any_date());
    kani::assume(purge_decision(&basis, &rule, as_of) == PurgeDecision::Deletable);

    let start = retention_starts_on(&basis).unwrap().succ_opt().unwrap();

    assert!(reaches_anniversary(
        start,
        rule.statutory_minimum_years,
        as_of
    ));
    if let RetentionPeriod::Years(years) = rule.configured {
        assert!(reaches_anniversary(start, years, as_of));
        kani::cover!(years < rule.statutory_minimum_years);
    }
}

/// RET-07
#[kani::proof]
fn holds_and_live_grants_prevent_deletion() {
    let (basis, rule) = (any_basis(), any_rule());
    let live_grant = matches!(
        basis,
        RetentionBasis::LeaveLedger {
            has_live_grant: true,
            ..
        }
    );
    kani::assume(rule.legal_hold || rule.configured == RetentionPeriod::Forever || live_grant);

    assert!(purge_decision(&basis, &rule, any_date()) != PurgeDecision::Deletable);
    kani::cover!(!rule.legal_hold && rule.configured != RetentionPeriod::Forever);
}

/// RET-08
#[kani::proof]
fn an_expired_record_without_blockers_is_deletable() {
    let (basis, rule, as_of) = (any_basis(), any_rule(), any_date());
    let RetentionPeriod::Years(years) = rule.configured else {
        return;
    };
    let Some(start) = retention_starts_on(&basis) else {
        return;
    };
    let live_grant = matches!(
        basis,
        RetentionBasis::LeaveLedger {
            has_live_grant: true,
            ..
        }
    );
    let origin = start.succ_opt().unwrap();
    kani::assume(!rule.legal_hold && !live_grant);
    kani::assume(reaches_anniversary(origin, years, as_of));
    kani::assume(reaches_anniversary(
        origin,
        rule.statutory_minimum_years,
        as_of,
    ));

    assert_eq!(
        purge_decision(&basis, &rule, as_of),
        PurgeDecision::Deletable
    );
    kani::cover!(years > 0);
}
