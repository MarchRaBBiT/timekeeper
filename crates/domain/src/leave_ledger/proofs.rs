//! 休暇台帳の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 期待値は実装の式を写さず、台帳の仕様として書く。
//! 引当の算術は `arithmetic/proofs.rs` に置く。
//! ロットは 2 件まで、付与ルールは 3 行まで、分・日数は 16 bit に収まる範囲の有界検証とする。

use chrono::Datelike;

use super::*;

const LOT_IDS: [&str; 2] = ["a", "b"];

fn any_in(low: i64, high: i64) -> i64 {
    let value: i16 = kani::any();
    let value = i64::from(value);
    kani::assume(low <= value && value <= high);
    value
}

/// 2026 年の任意の日。
fn any_date() -> NaiveDate {
    NaiveDate::from_yo_opt(2026, any_in(1, 365) as u32).unwrap()
}

fn any_lot(lot_id: &str) -> LeaveLot {
    LeaveLot {
        lot_id: lot_id.to_string(),
        granted_at: None,
        expires_at: kani::any::<bool>().then(any_date),
        grant_base_date: None,
        day_equivalent_minutes: any_in(1, 1440),
        granted_minutes: 0,
        remaining_minutes: i64::from(kani::any::<i16>()),
        has_expire_event: kani::any(),
    }
}

fn any_balance<const N: usize>() -> LeaveBalance {
    let as_of = any_date();
    let lots: [LeaveLot; N] = std::array::from_fn(|index| any_lot(LOT_IDS[index]));
    LeaveBalance {
        as_of,
        available_minutes: lots.iter().map(|lot| lot.available_minutes(as_of)).sum(),
        lots: Vec::from(lots),
    }
}

// --- expiry --------------------------------------------------------------------

/// 時効日の前日までは残分を使え、時効日当日からは使えない。
#[kani::proof]
fn a_lot_is_usable_until_the_day_before_expiry() {
    let lot = any_lot("a");
    let as_of = any_date();
    let usable = lot.expires_at.map_or(true, |expiry| as_of < expiry);

    assert_eq!(lot.is_expired(as_of), !usable);
    assert_eq!(
        lot.available_minutes(as_of),
        if usable && lot.remaining_minutes > 0 {
            lot.remaining_minutes
        } else {
            0
        }
    );
    kani::cover!(lot.expires_at == Some(as_of));
}

/// 補記するのは「失効済み・残分あり・未記帳」のロットだけで、記帳すると残分は 0 になる。
#[kani::proof]
#[kani::unwind(4)]
fn pending_expirations_zero_out_exactly_the_unrecorded_expired_lots() {
    let balance = any_balance::<2>();

    let drafts = pending_expirations(&balance);

    let mut listed = drafts.iter();
    for lot in &balance.lots {
        let unrecorded = lot.expires_at.is_some_and(|expiry| expiry <= balance.as_of)
            && lot.remaining_minutes > 0
            && !lot.has_expire_event;
        if unrecorded {
            let draft = listed.next().unwrap();
            assert!(draft.lot_id == lot.lot_id);
            assert_eq!(lot.remaining_minutes + draft.amount_minutes, 0);
            assert_eq!(Some(draft.expires_at), lot.expires_at);
            assert_eq!(draft.day_equivalent_minutes, lot.day_equivalent_minutes);
        }
    }
    assert!(listed.next().is_none());
    kani::cover!(drafts.len() == 2);
}

// --- grant rule ------------------------------------------------------------------

/// 選ばれるのは勤続月数に達した行のうち最長のもので、無ければどの行も未到達。
#[kani::proof]
#[kani::unwind(5)]
fn grant_rule_is_the_longest_tenure_already_reached() {
    let rules: [LeaveGrantRule; 3] = std::array::from_fn(|_| LeaveGrantRule {
        tenure_months: kani::any(),
        granted_days: kani::any(),
        expiry_months: kani::any(),
        day_equivalent_minutes: kani::any(),
    });
    let tenure: i64 = kani::any();

    match select_grant_rule(&rules, tenure) {
        Some(selected) => {
            assert!(rules.iter().any(|rule| std::ptr::eq(rule, selected)));
            assert!(selected.tenure_months <= tenure);
            assert!(rules
                .iter()
                .all(|rule| rule.tenure_months > tenure
                    || rule.tenure_months <= selected.tenure_months));
        }
        None => assert!(rules.iter().all(|rule| rule.tenure_months > tenure)),
    }
}

// --- annual obligation -------------------------------------------------------------

/// 残日数のすべてを休んでも足りないときだけ AtRisk。警告はそれより弱い状態にだけ付く。
#[kani::proof]
#[kani::solver(kissat)]
fn obligation_status_follows_what_is_still_achievable() {
    let required = any_in(0, 7200);
    let taken = any_in(-1440, 7200);
    let day_equivalent = any_in(1, 1440);
    let (window_end, as_of) = (any_date(), any_date());
    let warning_lead_days = any_in(0, 365);
    let days_left = i64::from(window_end.ordinal()) - i64::from(as_of.ordinal());

    let status = obligation_status(
        required,
        taken,
        day_equivalent,
        window_end,
        as_of,
        warning_lead_days,
    );

    let achievable = taken + days_left.max(0) * day_equivalent >= required;
    let expected = if taken >= required {
        ObligationStatus::Fulfilled
    } else if !achievable {
        ObligationStatus::AtRisk
    } else if days_left <= warning_lead_days {
        ObligationStatus::Warning
    } else {
        ObligationStatus::Ok
    };
    assert_eq!(status, expected);
}
