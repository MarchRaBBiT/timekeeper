//! 勤務予定の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 期待値は実装の式を写さず、当日 0:00 からの分数の仕様として書く。
//! 休憩は 2 件まで。IANA タイムゾーン、7 曜日の網羅、日種別ごとの件数制限は `tests/` の具体例で確認する。

use super::*;

const WEEKDAY: u8 = 1;

/// 分単位の時刻と日オフセット。`offset` は不正値を含む。
#[derive(Clone, Copy)]
struct Moment {
    minute: u32,
    offset: u8,
}

impl Moment {
    fn any() -> Self {
        let minute = u32::from(kani::any::<u16>());
        let offset = kani::any();
        kani::assume(minute < 1440 && offset <= 2);
        Self { minute, offset }
    }

    fn time(self) -> NaiveTime {
        NaiveTime::from_num_seconds_from_midnight_opt(self.minute * 60, 0).unwrap()
    }

    fn index(self) -> i64 {
        i64::from(self.offset) * 1440 + i64::from(self.minute)
    }
}

fn any_kind() -> DayKind {
    if kani::any() {
        DayKind::WorkingDay
    } else {
        DayKind::NonWorkingDay
    }
}

fn work_interval((start, end): (Moment, Moment)) -> PlannedWorkInterval {
    PlannedWorkInterval {
        start_time: start.time(),
        start_day_offset: start.offset,
        end_time: end.time(),
        end_day_offset: end.offset,
    }
}

fn planned_break((start, end): (Moment, Moment)) -> PlannedBreak {
    PlannedBreak {
        start_time: start.time(),
        start_day_offset: start.offset,
        end_time: end.time(),
        end_day_offset: end.offset,
    }
}

fn any_range() -> (Moment, Moment) {
    (Moment::any(), Moment::any())
}

fn working_day(work: (Moment, Moment), planned_breaks: Vec<PlannedBreak>) -> WeekdayRule {
    WeekdayRule {
        weekday: WEEKDAY,
        day_kind: DayKind::WorkingDay,
        work_intervals: vec![work_interval(work)],
        planned_breaks,
    }
}

// --- day rules -------------------------------------------------------------------

/// 受理されるのは、当日開始・翌日までの勤務に、互いに重ならない空でない休憩が収まる場合だけ。
/// 受理された日の所定分は、勤務から休憩を引いた分数になる。
fn assert_day_acceptance<const N: usize>() {
    let work = any_range();
    let breaks: [(Moment, Moment); N] = std::array::from_fn(|_| any_range());
    let day = working_day(work, breaks.iter().copied().map(planned_break).collect());

    let result = validate_day(&day);
    let accepted = result.is_ok();

    let (start, end) = (work.0.index(), work.1.index());
    let work_is_valid = work.0.offset == 0 && work.1.offset <= 1 && start < end;
    let breaks_fit = breaks
        .iter()
        .all(|(from, to)| start <= from.index() && from.index() < to.index() && to.index() <= end);
    let breaks_are_disjoint = N < 2
        || breaks[0].1.index() <= breaks[1].0.index()
        || breaks[1].1.index() <= breaks[0].0.index();
    assert_eq!(accepted, work_is_valid && breaks_fit && breaks_are_disjoint);
    if accepted {
        let rest: i64 = breaks
            .iter()
            .map(|(from, to)| to.index() - from.index())
            .sum();
        assert_eq!(i64::from(day.expected_work_minutes()), end - start - rest);
    }
    let break_offsets_are_valid = breaks
        .iter()
        .all(|(from, to)| from.offset <= to.offset && to.offset <= 1);
    if work.0.offset != 0 || work.1.offset > 1 {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::InvalidDayOffset { weekday: WEEKDAY })
        ));
    } else if start >= end {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::InvalidWorkInterval { weekday: WEEKDAY })
        ));
    } else if breaks_fit && !breaks_are_disjoint {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::OverlappingBreaks { weekday: WEEKDAY })
        ));
    } else if !breaks_fit && break_offsets_are_valid {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::BreakOutsideWorkInterval { weekday: WEEKDAY })
        ));
    }
    kani::cover!(accepted && work.1.offset == 1);
    kani::cover!(!accepted);
}

#[kani::proof]
#[kani::unwind(3)]
fn a_day_with_one_break_is_accepted_only_when_it_fits() {
    assert_day_acceptance::<1>();
}

#[kani::proof]
#[kani::solver(kissat)]
#[kani::unwind(4)]
fn a_day_with_two_breaks_is_accepted_only_when_they_fit_apart() {
    assert_day_acceptance::<2>();
}

// --- flex policy -------------------------------------------------------------------

fn definition(
    schedule_type: ScheduleType,
    flex_policy: Option<FlexPolicy>,
    days: Vec<WeekdayRule>,
) -> ScheduleDefinition {
    ScheduleDefinition {
        effective_from: NaiveDate::MIN,
        effective_until: None,
        timezone: String::new(),
        workday_boundary: NaiveTime::MIN,
        schedule_type,
        flex_policy,
        days,
    }
}

fn policy(contracted_minutes_per_period: i32, windows: Vec<CoreTimeWindow>) -> FlexPolicy {
    FlexPolicy {
        settlement_period: SettlementPeriod {
            unit: SettlementPeriodUnit::Monthly,
            contracted_minutes_per_period,
        },
        core_time_windows: windows,
    }
}

/// flex だけが policy を持ち、契約分は 1 分から 31 日分まで（両端を含む）。
#[kani::proof]
#[kani::unwind(2)]
fn flex_policy_presence_and_contracted_minutes_are_checked() {
    let flex: bool = kani::any();
    let has_policy: bool = kani::any();
    let minutes: i32 = kani::any();
    let schedule = definition(
        if flex {
            ScheduleType::Flex
        } else {
            ScheduleType::Fixed
        },
        has_policy.then(|| policy(minutes, Vec::new())),
        Vec::new(),
    );

    let result = schedule.validate_flex_policy();

    match (flex, has_policy) {
        (false, false) => assert!(result.is_ok()),
        (false, true) => assert!(matches!(
            result,
            Err(ScheduleValidationError::FlexPolicyNotAllowedForFixedSchedule)
        )),
        (true, false) => assert!(matches!(
            result,
            Err(ScheduleValidationError::FlexPolicyRequiredForFlexSchedule)
        )),
        (true, true) if (1..=44_640).contains(&minutes) => assert!(result.is_ok()),
        (true, true) => assert!(matches!(
            result,
            Err(ScheduleValidationError::InvalidSettlementPeriod)
        )),
    }
}

/// コアタイムは、勤務日の勤務範囲に収まる空でない時間帯だけが受理される。
#[kani::proof]
#[kani::unwind(3)]
fn core_time_is_accepted_only_inside_the_work_interval() {
    let work = any_range();
    let core = any_range();
    let window_weekday: u8 = kani::any();
    let day = WeekdayRule {
        day_kind: any_kind(),
        ..working_day(work, Vec::new())
    };
    let is_working_day = day.day_kind == DayKind::WorkingDay;
    let window = CoreTimeWindow {
        weekday: window_weekday,
        start_time: core.0.time(),
        start_day_offset: core.0.offset,
        end_time: core.1.time(),
        end_day_offset: core.1.offset,
    };
    let schedule = definition(
        ScheduleType::Flex,
        Some(policy(9600, vec![window])),
        vec![day],
    );

    let result = schedule.validate_flex_policy();

    let (start, end) = (core.0.index(), core.1.index());
    if window_weekday != WEEKDAY {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::CoreTimeWeekdayOutOfRange { weekday }) if weekday == window_weekday
        ));
    } else if !is_working_day {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::CoreTimeOnNonWorkingDay { weekday: WEEKDAY })
        ));
    } else if core.0.offset != 0 || core.1.offset > 1 {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::InvalidDayOffset { weekday: WEEKDAY })
        ));
    } else if start >= end {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::InvalidCoreTimeWindow { weekday: WEEKDAY })
        ));
    } else if start < work.0.index() || work.1.index() < end {
        assert!(matches!(
            result,
            Err(ScheduleValidationError::CoreTimeOutsideFlexBand { weekday: WEEKDAY })
        ));
    } else {
        assert!(result.is_ok());
    }
    kani::cover!(result.is_ok() && core.1.offset == 1);
}

/// 週は日曜の終わりで月曜へ循環する。重なりは、両方に含まれる時点があることと同値。
#[kani::proof]
#[kani::unwind(4)]
fn weekly_overlap_means_sharing_an_instant_of_the_cyclic_week() {
    fn any_in(low: i64, high: i64) -> i64 {
        let value = i64::from(kani::any::<i16>());
        kani::assume(low <= value && value <= high);
        value
    }
    let contains =
        |start: i64, end: i64, instant: i64| (instant - start).rem_euclid(7 * 1440) < end - start;
    // 開始は週内、長さは当日開始・翌日終了の最大（2 日未満）まで。
    let (start_a, start_b) = (any_in(0, 7 * 1440 - 1), any_in(0, 7 * 1440 - 1));
    let (end_a, end_b) = (
        start_a + any_in(1, 2 * 1440 - 1),
        start_b + any_in(1, 2 * 1440 - 1),
    );
    let instant = any_in(0, 7 * 1440 - 1);

    let overlap = weekly_ranges_overlap(start_a, end_a, start_b, end_b);

    if contains(start_a, end_a, instant) && contains(start_b, end_b, instant) {
        assert!(overlap);
    }
    // 重なるなら、どちらかの開始時点が必ず共有される。
    if overlap {
        assert!(contains(start_a, end_a, start_b) || contains(start_b, end_b, start_a));
    }
    kani::cover!(overlap && end_a > 7 * 1440 && start_b < 1440);
}
