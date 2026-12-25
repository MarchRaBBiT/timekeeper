//! 勤怠区分の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 期待値は実装の式を写さず、整数分の仕様として書く。
//! 1 勤務・1 区間（翌日末まで）に限った有界検証で、時刻は分単位とする。複数日の週次累積、
//! 法定休日をはさむ日次の通算、休憩の控除、深夜帯は chrono を含めると求解が終わらないため、`arithmetic/proofs.rs` で整数として扱う。

use super::*;

const DAY: i64 = 1440;

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 7, day).unwrap()
}

fn time(minute: i64) -> NaiveTime {
    NaiveTime::from_num_seconds_from_midnight_opt(minute as u32 * 60, 0).unwrap()
}

fn any_in(low: i64, high: i64) -> i64 {
    let value: i32 = kani::any();
    let value = i64::from(value);
    kani::assume(low <= value && value <= high);
    value
}

fn any_kind() -> ResolvedDayKind {
    match kani::any::<u8>() % 3 {
        0 => ResolvedDayKind::ScheduledWorkday,
        1 => ResolvedDayKind::ScheduledNonWorkingDay,
        _ => ResolvedDayKind::PublicHoliday,
    }
}

fn any_schedule_type() -> ScheduleType {
    if kani::any() {
        ScheduleType::Fixed
    } else {
        ScheduleType::Flex
    }
}

fn rules(daily: i64, weekly: i64) -> WorkRuleParameters {
    WorkRuleParameters {
        statutory_daily_minutes: daily,
        statutory_weekly_minutes: weekly,
        // 深夜分は区分の合計に影響しないため、空帯にして式を小さくする。
        night_start: time(0),
        night_end: time(0),
        week_start_weekday: 7,
        legal_holiday_weekday: 7,
    }
}

/// 当日 0:00 から `minutes` 分働いた日。
fn day(
    work_date: NaiveDate,
    minutes: i64,
    expected: i64,
    rules: WorkRuleParameters,
) -> ClassificationDayInput {
    ClassificationDayInput {
        work_date,
        day_kind: ResolvedDayKind::ScheduledWorkday,
        schedule_type: ScheduleType::Fixed,
        expected_work_minutes: expected,
        intervals: vec![ActualWorkInterval {
            start: work_date.and_time(time(0)),
            end: work_date.and_time(time(minutes)),
        }],
        rules,
    }
}

fn assert_partition(result: &DailyClassification) {
    assert!(result.scheduled_minutes >= 0);
    assert!(result.statutory_within_minutes >= 0);
    assert!(result.statutory_excess_minutes >= 0);
    assert!(result.legal_holiday_minutes >= 0);
    assert_eq!(
        result.scheduled_minutes
            + result.statutory_within_minutes
            + result.statutory_excess_minutes
            + result.legal_holiday_minutes,
        result.actual_minutes
    );
}

// --- daily statutory judgment / week start ------------------------------------

#[kani::proof]
#[kani::unwind(4)]
fn daily_excess_is_exactly_the_time_over_the_limit() {
    let minutes = any_in(0, DAY - 1);
    let daily = any_in(0, DAY);
    let expected = any_in(0, DAY);

    let result = classify_days(&[day(date(6), minutes, expected, rules(daily, 7 * DAY))]);

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].actual_minutes, minutes);
    assert_eq!(result[0].statutory_excess_minutes, (minutes - daily).max(0));
    assert_eq!(
        result[0].scheduled_minutes,
        minutes.min(daily).min(expected)
    );
    assert_partition(&result[0]);
}

#[kani::proof]
fn week_start_is_the_latest_configured_weekday() {
    let year = any_in(1900, 9999) as i32;
    let ordinal = any_in(1, 366) as u32;
    let Some(work_date) = NaiveDate::from_yo_opt(year, ordinal) else {
        return;
    };
    let start_weekday = any_in(1, 7) as u8;

    let start = week_start_date(work_date, start_weekday);

    assert_eq!(
        start.weekday().number_from_monday(),
        u32::from(start_weekday)
    );
    let distance = work_date.signed_duration_since(start).num_days();
    assert!((0..7).contains(&distance));
}

// --- legal holiday / flex ----------------------------------------------------

/// 曜日 × 日種別 × 勤務形態 × 指定曜日の全組合せで、区分先が一意に決まる。
#[kani::proof]
#[kani::unwind(4)]
fn day_kind_and_schedule_type_select_the_bucket() {
    let weekday = any_in(1, 7) as u32;
    let legal_weekday = any_in(1, 7) as u8;
    let minutes = any_in(0, DAY - 1);
    // 2026-07-06 は月曜なので、5 + ISO 曜日がその曜日の日付になる。
    let input = ClassificationDayInput {
        day_kind: any_kind(),
        schedule_type: any_schedule_type(),
        ..day(
            date(5 + weekday),
            minutes,
            any_in(0, DAY),
            WorkRuleParameters {
                legal_holiday_weekday: legal_weekday,
                ..rules(480, 2400)
            },
        )
    };
    let expected = input.expected_work_minutes;
    let on_legal_weekday = weekday == u32::from(legal_weekday);
    let workday = input.day_kind == ResolvedDayKind::ScheduledWorkday;
    let flex = input.schedule_type == ScheduleType::Flex;

    let result = classify_days(&[input])[0];

    assert_eq!(result.actual_minutes, minutes);
    if on_legal_weekday && !workday {
        assert_eq!(result.legal_holiday_minutes, minutes);
        assert_partition(&result);
    } else if flex {
        assert_eq!(result.legal_holiday_minutes, 0);
        assert_eq!(result.scheduled_minutes, 0);
        assert_eq!(result.statutory_within_minutes, 0);
        assert_eq!(result.statutory_excess_minutes, 0);
    } else {
        assert_eq!(result.legal_holiday_minutes, 0);
        assert_eq!(result.statutory_excess_minutes, (minutes - 480).max(0));
        assert_eq!(result.scheduled_minutes, minutes.min(480).min(expected));
        assert_partition(&result);
    }
}

/// 翌日へ続く勤務は、0:00 までが当日、0:00 以降が翌日の分になる。
#[kani::proof]
#[kani::unwind(4)]
fn work_is_divided_between_days_at_midnight() {
    let (start, end) = (any_in(0, DAY - 1), any_in(0, 2 * DAY - 1));
    kani::assume(start < end);
    let (end_date, end_minute) = if end < DAY {
        (date(11), end)
    } else {
        (date(12), end - DAY)
    };

    let mut segments = split_at_midnights(ActualWorkInterval {
        start: date(11).and_time(time(start)),
        end: end_date.and_time(time(end_minute)),
    });

    assert_eq!(segments.next(), Some((date(11), end.min(DAY) - start)));
    let after_midnight = (end > DAY).then(|| (date(12), end - DAY));
    assert_eq!(segments.next(), after_midnight);
    assert_eq!(segments.next(), None);
    kani::cover!(after_midnight.is_some());
}

/// 日種別の無い指定曜日へ勤務が及ぶときだけ、区分を保留する。
#[kani::proof]
#[kani::unwind(4)]
fn work_reaching_an_unresolved_designated_weekday_is_detected() {
    // 2026-07-11 は土曜、翌日は日曜。
    let (start, end) = (any_in(0, DAY - 1), any_in(0, 2 * DAY - 1));
    kani::assume(start < end);
    let legal_weekday = any_in(1, 7) as u8;
    let (end_date, end_minute) = if end < DAY {
        (date(11), end)
    } else {
        (date(12), end - DAY)
    };
    let input = ClassificationDayInput {
        intervals: vec![ActualWorkInterval {
            start: date(11).and_time(time(start)),
            end: end_date.and_time(time(end_minute)),
        }],
        ..day(
            date(11),
            0,
            0,
            WorkRuleParameters {
                legal_holiday_weekday: legal_weekday,
                ..rules(480, 2400)
            },
        )
    };

    assert_eq!(
        reaches_unresolved_legal_holiday(&[input]),
        legal_weekday == 7 && end > DAY
    );
}

#[kani::proof]
fn statutory_frame_is_the_floor_of_the_weekly_share() {
    let weekly = any_in(0, 7 * DAY);
    let days = any_in(0, 366);
    let frame = statutory_period_frame_minutes(weekly, days);
    assert!(7 * frame <= weekly * days);
    assert!(weekly * days < 7 * (frame + 1));
}

#[kani::proof]
fn flex_period_partitions_actual_minutes() {
    let actual = i64::from(kani::any::<i32>());
    let contracted = i64::from(kani::any::<i32>());
    let frame = i64::from(kani::any::<i32>());

    let result = classify_flex_period(actual, contracted, frame);

    assert!(result.scheduled_minutes >= 0);
    assert!(result.statutory_within_minutes >= 0);
    assert_eq!(
        result.statutory_excess_minutes,
        (actual.max(0) - frame.max(0)).max(0)
    );
    assert_eq!(
        result.scheduled_minutes
            + result.statutory_within_minutes
            + result.statutory_excess_minutes,
        actual.max(0)
    );
    assert!(result.scheduled_minutes <= contracted.max(0));
    // 法定内残業は、契約所定を満たした後にだけ発生する。
    if result.statutory_within_minutes > 0 {
        assert_eq!(result.scheduled_minutes, contracted.max(0));
    }
}
