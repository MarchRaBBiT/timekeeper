use chrono::NaiveDate;
use timekeeper_domain::retention::{
    first_deletable_on, purge_decision, PurgeDecision, RetainReason, RetentionBasis,
    RetentionPeriod, RetentionRule,
};

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

#[test]
fn march_attendance_paid_in_april_is_kept_for_three_years_from_the_wage_due_date() {
    let attendance = RetentionBasis::Attendance {
        closed_on: Some(date(2026, 4, 3)),
        last_updated_on: date(2026, 3, 31),
        wage_due_on: Some(date(2026, 4, 25)),
    };
    let rule = RetentionRule {
        statutory_minimum_years: 3,
        configured: RetentionPeriod::Years(3),
        legal_hold: false,
    };

    assert_eq!(
        purge_decision(&attendance, &rule, date(2029, 4, 25)),
        PurgeDecision::Retain(RetainReason::WithinPeriod)
    );
    assert_eq!(
        purge_decision(&attendance, &rule, date(2029, 4, 26)),
        PurgeDecision::Deletable
    );
}

#[test]
fn a_period_without_a_corresponding_day_ends_on_the_last_day_of_february() {
    // 翌日の 2028-02-29 から 3 年。2031 年 2 月は 28 日で満了する。
    assert_eq!(
        first_deletable_on(date(2028, 2, 28), 3),
        Some(date(2031, 3, 1))
    );
}

/// 証明の対象外にしている、暦の上限を超える年数。
#[test]
fn a_period_beyond_the_calendar_is_retained() {
    let request = RetentionBasis::WorkRequest {
        requested_for: date(2026, 4, 1),
        decided_on: Some(date(2026, 4, 2)),
        wage_due_on: Some(date(2026, 5, 25)),
    };
    for years in [300_000, u32::MAX] {
        let rule = RetentionRule {
            statutory_minimum_years: 3,
            configured: RetentionPeriod::Years(years),
            legal_hold: false,
        };
        assert_eq!(
            purge_decision(&request, &rule, NaiveDate::MAX),
            PurgeDecision::Retain(RetainReason::Undetermined)
        );
    }
}
