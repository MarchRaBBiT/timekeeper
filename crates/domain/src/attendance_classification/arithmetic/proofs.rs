//! 勤怠算術の Kani 証明。暦を含む入口側の証明は `attendance_classification/proofs.rs` に置く。

use super::*;

const DAY: i64 = 1440;
const WEEK: i64 = 7 * DAY;

fn any_in(low: i64, high: i64) -> i64 {
    let value: i16 = kani::any();
    let value = i64::from(value);
    kani::assume(low <= value && value <= high);
    value
}

// --- breaks --------------------------------------------------------------------

/// 任意の時点は「勤務範囲内かつ、どの休憩にも入っていない」ときにだけ実労働区間に入る。
fn assert_breaks_are_removed<const N: usize>() {
    let start: u8 = kani::any();
    let end: u8 = kani::any();
    let breaks: [(u8, u8); N] = kani::any();
    kani::assume(breaks.windows(2).all(|pair| pair[0].0 <= pair[1].0));

    let worked = subtract_breaks(start, end, breaks);

    let instant: u8 = kani::any();
    let on_break = breaks.iter().any(|(s, e)| *s <= instant && instant < *e);
    assert_eq!(
        worked.iter().any(|(s, e)| *s <= instant && instant < *e),
        start <= instant && instant < end && !on_break
    );
    assert!(worked.iter().all(|(s, e)| s < e));
    // 隣り合う区間の間には必ず休憩があり、同じ勤務を二つに割らない。
    assert!(worked.windows(2).all(|pair| pair[0].1 < pair[1].0));
    kani::cover!(worked.len() == N + 1);
}

#[kani::proof]
#[kani::unwind(3)]
fn one_break_is_removed_from_work() {
    assert_breaks_are_removed::<1>();
}

#[kani::proof]
#[kani::unwind(4)]
fn two_breaks_are_removed_from_work() {
    assert_breaks_are_removed::<2>();
}

#[kani::proof]
#[kani::unwind(5)]
fn three_breaks_are_removed_from_work() {
    assert_breaks_are_removed::<3>();
}

// --- night ---------------------------------------------------------------------

fn overlap(start: i64, end: i64, from: i64, to: i64) -> i64 {
    (end.min(to) - start.max(from)).max(0)
}

fn band(start: i64, end: i64) -> NightBand {
    NightBand {
        start: i128::from(start),
        end: i128::from(end),
        ticks_per_minute: 1,
    }
}

/// 翌日末までの勤務で、日跨ぎ帯は「当日未明・当夜から翌朝・翌夜」の三つの連続帯になる。
#[kani::proof]
#[kani::unwind(4)]
fn overnight_band_counts_each_continuous_night_once() {
    let (start, end) = (any_in(0, DAY - 1), any_in(0, 2 * DAY));
    let (night_start, night_end) = (any_in(0, DAY - 1), any_in(0, DAY - 1));
    kani::assume(night_start > night_end);

    let minutes = band(night_start, night_end).overlap_minutes(start.into(), end.into());

    assert_eq!(
        minutes,
        overlap(start, end, 0, night_end)
            + overlap(start, end, night_start, DAY + night_end)
            + overlap(start, end, DAY + night_start, 2 * DAY)
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn same_day_band_repeats_daily_and_an_empty_band_counts_nothing() {
    let (start, end) = (any_in(0, DAY - 1), any_in(0, 2 * DAY));
    let (night_start, night_end) = (any_in(0, DAY - 1), any_in(0, DAY - 1));
    kani::assume(night_start <= night_end);

    let minutes = band(night_start, night_end).overlap_minutes(start.into(), end.into());

    assert_eq!(
        minutes,
        overlap(start, end, night_start, night_end)
            + overlap(start, end, DAY + night_start, DAY + night_end)
    );
    kani::cover!(night_start < night_end && minutes > 0);
}

// --- daily / weekly buckets ------------------------------------------------------

fn any_treatment() -> DayTreatment {
    if kani::any() {
        DayTreatment::Flex
    } else {
        DayTreatment::Regular
    }
}

fn any_shift() -> ShiftMinutes {
    let shift = ShiftMinutes {
        legal_holiday: any_in(0, 2 * DAY),
        ordinary: any_in(0, 2 * DAY),
        within_daily_limit: any_in(0, DAY),
    };
    kani::assume(shift.within_daily_limit <= shift.ordinary);
    shift
}

/// 法定休日をはさむ勤務でも、日次の 8 時間は勤務の開始から通算する。
#[kani::proof]
#[kani::unwind(4)]
fn the_daily_limit_runs_through_a_legal_holiday() {
    let (before, holiday, after) = (any_in(0, DAY), any_in(0, DAY), any_in(0, DAY));
    let limit = any_in(-1, DAY);
    let segment = |minutes, on_legal_holiday| ShiftSegment {
        minutes,
        on_legal_holiday,
    };

    let shift = split_shift(
        [
            segment(before, false),
            segment(holiday, true),
            segment(after, false),
        ],
        limit,
    );

    let over = |minutes: i64| (minutes - limit.max(0)).max(0);
    assert_eq!(shift.legal_holiday, holiday);
    assert_eq!(shift.ordinary, before + after);
    assert_eq!(
        shift.ordinary - shift.within_daily_limit,
        over(before) + over(before + holiday + after).min(after)
    );
}

fn any_day(statutory_weekly: i64) -> DayMinutes<u8> {
    DayMinutes {
        week: kani::any(),
        treatment: any_treatment(),
        shift: any_shift(),
        expected: any_in(-1, DAY),
        statutory_weekly,
    }
}

fn countable(day: &DayMinutes<u8>) -> i64 {
    match day.treatment {
        DayTreatment::Regular => day.shift.within_daily_limit,
        DayTreatment::Flex => 0,
    }
}

fn assert_partition(day: &DayMinutes<u8>, buckets: &Buckets) {
    let Buckets {
        scheduled,
        statutory_within,
        statutory_excess,
        legal_holiday,
    } = *buckets;
    assert!(scheduled >= 0 && statutory_within >= 0 && statutory_excess >= 0);
    assert_eq!(legal_holiday, day.shift.legal_holiday);
    match day.treatment {
        DayTreatment::Flex => assert_eq!(scheduled + statutory_within + statutory_excess, 0),
        DayTreatment::Regular => {
            assert_eq!(
                scheduled + statutory_within + statutory_excess,
                day.shift.ordinary
            );
            assert!(scheduled <= day.expected.max(0));
            // 法定内残業は、所定を満たした後にだけ発生する。
            assert!(statutory_within == 0 || scheduled == day.expected.max(0));
        }
    }
}

/// 帰納の一段。同じ週の累積は日次法定内の分だけ増え、週上限で止まる。
/// 週の途中で上限が下がり、累積が既に上限を超えている場合は据え置く。
#[kani::proof]
fn weekly_tally_is_the_capped_sum_of_daily_countable_minutes() {
    let day = any_day(any_in(0, WEEK));
    let previous = WeekTally {
        week: kani::any(),
        counted: any_in(0, WEEK),
    };
    let carried = if previous.week == day.week {
        previous.counted
    } else {
        0
    };

    let (buckets, next) = classify_day(day, Some(previous));

    assert_partition(&day, &buckets);
    assert_eq!(next.week, day.week);
    assert_eq!(
        next.counted,
        (carried + countable(&day))
            .min(day.statutory_weekly)
            .max(carried)
    );
    assert_eq!(
        buckets.scheduled + buckets.statutory_within,
        next.counted - carried
    );
}

/// 帰納の起点。週の最初の日は累積 0 から始まる。
#[kani::proof]
fn first_day_starts_from_an_empty_tally() {
    let day = any_day(any_in(0, WEEK));

    let (buckets, next) = classify_day(day, None);

    assert_partition(&day, &buckets);
    assert_eq!(next.week, day.week);
    assert_eq!(next.counted, countable(&day).min(day.statutory_weekly));
}
