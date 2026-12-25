//! 休憩と勤務間の休息の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 勤務は 2 日分まで、休息は 4 日以内に限った有界検証とする。

use chrono::{NaiveDate, NaiveTime};

use super::*;

const DAY: i64 = 1440;

fn any_in(low: i64, high: i64) -> i64 {
    let value: i32 = kani::any();
    let value = i64::from(value);
    kani::assume(low <= value && value <= high);
    value
}

/// 労基法 34 条 1 項: 休憩を除いた労働時間が 6 時間を超えれば 45 分、8 時間を超えれば 1 時間の
/// 休憩が要る。
#[kani::proof]
fn breaks_are_judged_against_the_time_actually_worked() {
    let work = any_in(0, 2 * DAY);
    let taken = any_in(0, DAY);
    let statutory = BreakRule {
        six_hour_threshold_minutes: 360,
        six_hour_minimum_minutes: 45,
        eight_hour_threshold_minutes: 480,
        eight_hour_minimum_minutes: 60,
    };

    let insufficient = has_insufficient_break(work + taken, taken, &statutory);

    assert_eq!(
        insufficient,
        (work > 360 && taken < 45) || (work > 480 && taken < 60)
    );
    kani::cover!(work == 480 && taken == 45);
}

/// 日付をまたいでも、終業から始業までの実時間が下限に満たないときだけ不足とする。
#[kani::proof]
fn rest_is_the_elapsed_time_between_shifts() {
    let (out_day, in_day) = (any_in(1, 4), any_in(1, 4));
    let (out_second, in_second) = (any_in(0, 86_399), any_in(0, 86_399));
    let minimum = any_in(1, 44_640);
    let at = |day: i64, second: i64| {
        NaiveDate::from_ymd_opt(2026, 7, day as u32)
            .unwrap()
            .and_time(NaiveTime::from_num_seconds_from_midnight_opt(second as u32, 0).unwrap())
    };
    let elapsed_seconds = (in_day - out_day) * 86_400 + in_second - out_second;

    let insufficient =
        has_insufficient_rest(at(out_day, out_second), at(in_day, in_second), minimum);

    assert_eq!(insufficient, elapsed_seconds < minimum * 60);
    kani::cover!(elapsed_seconds == minimum * 60);
}
