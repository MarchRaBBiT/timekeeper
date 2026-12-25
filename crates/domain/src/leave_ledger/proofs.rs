//! 休暇台帳の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 期待値は実装の式を写さず、台帳の仕様として書く。
//! 引当の算術は `arithmetic/proofs.rs` に置く。
//! ロットは 2 件まで、付与ルールは 3 行まで、分・日数は 16 bit に収まる範囲の有界検証とする。
//! 基準日・時効・取得義務の期間は、docs/design-docs/leave-entitlement.md の「法定期間の数え方」に従う。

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

/// 2000〜2100 年の任意の日。月の加算は、うるう日と月末を含む範囲で確かめる。
fn any_calendar_date() -> NaiveDate {
    let year = any_in(2000, 2100) as i32;
    let date = NaiveDate::from_ymd_opt(year, any_in(1, 12) as u32, any_in(1, 31) as u32);
    kani::assume(date.is_some());
    date.unwrap()
}

fn months_between(origin: NaiveDate, date: NaiveDate) -> i64 {
    i64::from(date.year() - origin.year()) * 12 + i64::from(date.month())
        - i64::from(origin.month())
}

/// `origin` を初日とする `months` か月の期間が、`date` の前日までに満了しているか。
///
/// 民法 143 条 2 項: 応当日の前日に満了し、応当日が無ければその月の末日に満了する。
fn period_has_ended(origin: NaiveDate, months: i64, date: NaiveDate) -> bool {
    let elapsed = months_between(origin, date);
    elapsed > months || (elapsed == months && date.day() >= origin.day())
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

// --- derivation / allocation ------------------------------------------------------

fn any_event(lot_id: &str) -> LeaveLedgerEvent {
    LeaveLedgerEvent {
        lot_id: lot_id.to_string(),
        kind: match kani::any::<u8>() % 5 {
            0 => LeaveLedgerKind::Grant,
            1 => LeaveLedgerKind::Consume,
            2 => LeaveLedgerKind::Release,
            3 => LeaveLedgerKind::Expire,
            _ => LeaveLedgerKind::Adjust,
        },
        amount_minutes: i64::from(kani::any::<i16>()),
        obligation_minutes: i64::from(kani::any::<i16>()),
        day_equivalent_minutes: 480,
        granted_at: None,
        expires_at: None,
        grant_base_date: None,
        effective_on: any_date(),
    }
}

/// 1 イベントの記帳は残分をその分だけ増減し、時効日は最初にロットを新設したイベントだけが決める。
///
/// 任意の状態からの 1 回分を確かめるため、イベントの件数によらず成り立つ。
#[kani::proof]
fn recording_an_event_changes_only_what_the_event_states() {
    let before = LeaveLot {
        granted_minutes: i64::from(kani::any::<i16>()),
        ..any_lot("a")
    };
    let event = LeaveLedgerEvent {
        granted_at: kani::any::<bool>().then(any_date),
        expires_at: kani::any::<bool>().then(any_date),
        ..any_event("a")
    };
    let mut after = before.clone();

    after.record(&event);

    assert_eq!(
        after.remaining_minutes - before.remaining_minutes,
        event.amount_minutes
    );
    assert_eq!(
        after.has_expire_event,
        before.has_expire_event || event.kind == LeaveLedgerKind::Expire
    );
    let opens = event.kind == LeaveLedgerKind::Grant
        || (event.kind == LeaveLedgerKind::Adjust
            && event.granted_at.is_some()
            && event.amount_minutes > 0);
    let granted = if opens { event.amount_minutes } else { 0 };
    assert_eq!(after.granted_minutes - before.granted_minutes, granted);
    let expected_expiry = match before.expires_at {
        None if opens => event.expires_at,
        fixed => fixed,
    };
    assert_eq!(after.expires_at, expected_expiry);
    kani::cover!(opens && before.expires_at.is_some() && event.expires_at.is_some());
}

/// 引当は、残高が足りるときに限り申請分ちょうどになり、失効済みのロットからは取らない。
///
/// 複数のロットにしない。可変長の引当結果の求解時間が安定しないため、ロットをまたぐ順序は
/// `arithmetic/proofs.rs` と具体例のテストで確かめる。
#[kani::proof]
#[kani::unwind(3)]
fn allocation_covers_the_request_from_an_unexpired_lot_only() {
    let as_of = any_date();
    let lot = any_lot("a");
    let usable = if lot.expires_at.is_some_and(|expiry| expiry <= as_of) {
        0
    } else {
        lot.remaining_minutes.max(0)
    };
    let balance = LeaveBalance {
        as_of,
        available_minutes: usable,
        lots: vec![lot],
    };
    let requested = i64::from(kani::any::<i32>());

    match allocate_fifo(&balance, requested) {
        Ok(allocations) => {
            assert!(0 < requested && requested <= usable);
            assert_eq!(allocations.len(), 1);
            assert_eq!(allocations[0].amount_minutes, requested);
        }
        Err(_) => assert!(requested <= 0 || requested > usable),
    }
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

/// 労基法 39 条 1 項・2 項・7 項: 最初の基準日は、雇入れの日から 6 か月が満了した翌日。
/// 以後の基準日は、雇入れの日ではなく最初の基準日から 1 年ごとの期間が満了した翌日。
#[kani::proof]
#[kani::unwind(6)]
fn grant_base_dates_follow_the_completed_service_periods() {
    let (hire, first, base) = (
        any_calendar_date(),
        any_calendar_date(),
        any_calendar_date(),
    );
    let follows = |origin, months, date: NaiveDate| {
        period_has_ended(origin, months, date)
            && !period_has_ended(origin, months, date.pred_opt().unwrap())
    };
    kani::assume(follows(hire, 6, first));
    // 3 回目の付与まで。
    kani::assume(hire <= base && months_between(hire, base) < 42);

    let expected = if base == first {
        Some(6)
    } else if follows(first, 12, base) {
        Some(18)
    } else if follows(first, 24, base) {
        Some(30)
    } else {
        None
    };

    assert_eq!(scheduled_grant_tenure_months(hire, base), expected);
    kani::cover!(expected == Some(6) && base.day() != hire.day());
    kani::cover!(expected == Some(30));
}

/// 付与日から時効の月数が満了するまで使え、満了した翌日から使えない。
///
/// 年次有給休暇の 2 年（労基法 115 条）と、設定で決める代休の期限の両方を含む。
#[kani::proof]
fn a_lot_is_usable_until_its_period_is_completed() {
    let (granted_at, as_of) = (any_calendar_date(), any_calendar_date());
    let expiry_months = any_in(1, 60);
    let lot = LeaveLot {
        granted_at: Some(granted_at),
        expires_at: grant_expiry_date(granted_at, expiry_months),
        ..any_lot("a")
    };

    assert!(lot.expires_at.is_some());
    assert_eq!(
        lot.is_expired(as_of),
        period_has_ended(granted_at, expiry_months, as_of)
    );
    kani::cover!(lot.expires_at == Some(as_of) && expiry_months == 24);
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

/// 労基法 39 条 7 項: 取得義務の期間は、基準日から 1 年が満了する日まで続く。
#[kani::proof]
fn obligation_window_lasts_one_full_year_from_the_base_date() {
    let (base, taken_on) = (any_calendar_date(), any_calendar_date());

    let window_end = day_after_period(base, 12).unwrap();

    assert_eq!(taken_on < window_end, !period_has_ended(base, 12, taken_on));
    kani::cover!(taken_on == window_end);
}

/// 取得分に数えるのは、期間内に取得した分と取り消した分のうち、判定日までに発生したものだけ。
#[kani::proof]
#[kani::unwind(4)]
fn only_leave_taken_within_the_window_counts_toward_the_obligation() {
    let events = [any_event("a"), any_event("a")];
    let (base, window_end, as_of) = (any_date(), any_date(), any_date());
    let counted = |event: &LeaveLedgerEvent| {
        let on = event.effective_on;
        let taken_or_released =
            event.kind == LeaveLedgerKind::Consume || event.kind == LeaveLedgerKind::Release;
        if taken_or_released && base <= on && on < window_end && on <= as_of {
            -event.obligation_minutes
        } else {
            0
        }
    };

    assert_eq!(
        taken_minutes(&events, base, window_end, as_of),
        counted(&events[0]) + counted(&events[1])
    );
}
