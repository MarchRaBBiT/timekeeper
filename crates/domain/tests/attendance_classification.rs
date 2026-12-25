//! 計算そのものは `src/attendance_classification/` の Kani 証明で確認する。
//! ここには、証明が扱わない日時の変換と複数日の受け渡しを確かめる具体例だけを置く。

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use timekeeper_domain::attendance_classification::{
    build_actual_intervals, classify_days, ActualWorkInterval, ClassificationDayInput,
    WorkRuleParameters,
};
use timekeeper_domain::work_schedules::{ResolvedDayKind, ScheduleType};

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    date(year, month, day)
        .and_hms_opt(hour, minute, 0)
        .expect("valid datetime")
}

fn time(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).expect("valid time")
}

fn default_rules() -> WorkRuleParameters {
    WorkRuleParameters {
        statutory_daily_minutes: 480,
        statutory_weekly_minutes: 2400,
        night_start: time(22, 0),
        night_end: time(5, 0),
        week_start_weekday: 7,
        legal_holiday_weekday: 7,
    }
}

fn workday(
    work_date: NaiveDate,
    expected: i64,
    intervals: Vec<ActualWorkInterval>,
) -> ClassificationDayInput {
    ClassificationDayInput {
        work_date,
        day_kind: ResolvedDayKind::ScheduledWorkday,
        schedule_type: ScheduleType::Fixed,
        expected_work_minutes: expected,
        intervals,
        rules: default_rules(),
    }
}

fn non_working_day(
    work_date: NaiveDate,
    intervals: Vec<ActualWorkInterval>,
) -> ClassificationDayInput {
    ClassificationDayInput {
        work_date,
        day_kind: ResolvedDayKind::ScheduledNonWorkingDay,
        schedule_type: ScheduleType::Fixed,
        expected_work_minutes: 0,
        intervals,
        rules: default_rules(),
    }
}

fn interval(start: NaiveDateTime, end: NaiveDateTime) -> ActualWorkInterval {
    ActualWorkInterval { start, end }
}

// --- build_actual_intervals -------------------------------------------------

#[test]
fn build_intervals_ignores_open_breaks_and_clips_out_of_range_breaks() {
    let intervals = build_actual_intervals(
        Some(at(2026, 7, 6, 9, 0)),
        Some(at(2026, 7, 6, 12, 0)),
        &[
            (at(2026, 7, 6, 10, 0), None),
            (at(2026, 7, 6, 11, 30), Some(at(2026, 7, 6, 12, 30))),
        ],
    );

    assert_eq!(
        intervals,
        vec![interval(at(2026, 7, 6, 9, 0), at(2026, 7, 6, 11, 30)),]
    );
}

#[test]
fn build_intervals_accepts_breaks_in_any_order() {
    let intervals = build_actual_intervals(
        Some(at(2026, 7, 6, 9, 0)),
        Some(at(2026, 7, 6, 18, 0)),
        &[
            (at(2026, 7, 6, 15, 0), Some(at(2026, 7, 6, 15, 15))),
            (at(2026, 7, 6, 12, 0), Some(at(2026, 7, 6, 13, 0))),
        ],
    );

    assert_eq!(
        intervals,
        vec![
            interval(at(2026, 7, 6, 9, 0), at(2026, 7, 6, 12, 0)),
            interval(at(2026, 7, 6, 13, 0), at(2026, 7, 6, 15, 0)),
            interval(at(2026, 7, 6, 15, 15), at(2026, 7, 6, 18, 0)),
        ]
    );
}

#[test]
fn build_intervals_returns_empty_for_in_progress_attendance() {
    assert!(build_actual_intervals(Some(at(2026, 7, 6, 9, 0)), None, &[]).is_empty());
    assert!(build_actual_intervals(None, Some(at(2026, 7, 6, 18, 0)), &[]).is_empty());
}

// --- night overlay (Decision 3) ----------------------------------------------

#[test]
fn night_minutes_truncate_partial_minutes_on_each_side_of_midnight() {
    // 23:00:30.9-0:30:00.5 → 0:00 の前が 59分29.1秒、後が 30分0.5秒。
    let start = date(2026, 7, 6)
        .and_hms_milli_opt(23, 0, 30, 900)
        .expect("time");
    let end = date(2026, 7, 7)
        .and_hms_milli_opt(0, 30, 0, 500)
        .expect("time");

    let result = classify_days(&[workday(date(2026, 7, 6), 480, vec![interval(start, end)])]);
    assert_eq!(result[0].night_minutes, 59 + 30);
    assert_eq!(result[0].actual_minutes, 89);
}

// --- daily statutory judgment (Decision 4) -----------------------------------

#[test]
fn overnight_shift_is_judged_as_one_continuous_workday() {
    // 夜勤: 20:00-翌7:00（休憩1h）= 実労働 600分。暦日で切らず一体で判定する。
    let days = vec![workday(
        date(2026, 7, 31),
        480,
        build_actual_intervals(
            Some(at(2026, 7, 31, 20, 0)),
            Some(at(2026, 8, 1, 7, 0)),
            &[(at(2026, 8, 1, 0, 0), Some(at(2026, 8, 1, 1, 0)))],
        ),
    )];

    let result = classify_days(&days);
    assert_eq!(result[0].actual_minutes, 600);
    assert_eq!(result[0].statutory_excess_minutes, 120);
    assert_eq!(result[0].scheduled_minutes, 480);
    // 深夜帯 22:00-5:00 のうち 0:00-1:00 は休憩 → 6時間。
    assert_eq!(result[0].night_minutes, 360);
    // 帰属は work_date = 7/31（区分値は当日行にすべて載る）。
    assert_eq!(result[0].work_date, date(2026, 7, 31));
}

// --- legal holiday across midnight (Decision 6) -------------------------------

#[test]
fn flex_shift_into_a_legal_holiday_keeps_only_the_holiday_part() {
    // 土曜 20:00-翌 2:00。flex でも、日曜 0:00 以降は法定休日労働になる。
    let mut saturday = workday(
        date(2026, 7, 11),
        480,
        vec![interval(at(2026, 7, 11, 20, 0), at(2026, 7, 12, 2, 0))],
    );
    saturday.schedule_type = ScheduleType::Flex;
    let mut sunday = non_working_day(date(2026, 7, 12), Vec::new());
    sunday.schedule_type = ScheduleType::Flex;

    let result = classify_days(&[saturday, sunday]);

    assert_eq!(result[0].actual_minutes, 360);
    assert_eq!(result[0].legal_holiday_minutes, 120);
    assert_eq!(result[0].statutory_excess_minutes, 0);
}

#[test]
fn a_designated_weekday_that_is_a_workday_is_not_a_legal_holiday_after_midnight() {
    // 日曜が振替等で勤務日になっている場合は、0 時をまたいでも一勤務のまま判定する。
    let saturday = workday(
        date(2026, 7, 11),
        480,
        vec![interval(at(2026, 7, 11, 20, 0), at(2026, 7, 12, 6, 0))],
    );
    let sunday = workday(date(2026, 7, 12), 480, Vec::new());

    let result = classify_days(&[saturday, sunday]);

    assert_eq!(result[0].legal_holiday_minutes, 0);
    assert_eq!(result[0].statutory_excess_minutes, 120);
}

#[test]
fn work_after_a_legal_holiday_counts_the_daily_limit_from_the_start_of_the_shift() {
    // 日曜 18:00-月曜 4:00 の 10 時間。24 時までの 6 時間が休日労働、
    // 残る 4 時間のうち、開始から 8 時間を超えた 2 時間だけが法定外になる。
    let sunday = non_working_day(
        date(2026, 7, 12),
        vec![interval(at(2026, 7, 12, 18, 0), at(2026, 7, 13, 4, 0))],
    );
    let monday = workday(date(2026, 7, 13), 480, Vec::new());

    let result = classify_days(&[sunday, monday]);

    assert_eq!(result[0].actual_minutes, 600);
    assert_eq!(result[0].legal_holiday_minutes, 360);
    assert_eq!(result[0].statutory_within_minutes, 120);
    assert_eq!(result[0].statutory_excess_minutes, 120);
}

#[test]
fn splitting_at_midnight_keeps_the_total_of_partial_minutes() {
    // 土曜 23:00:30-日曜 1:00:30 の 120 分。分未満を断片ごとに切り捨てると 119 分になる。
    let start = date(2026, 7, 11).and_hms_opt(23, 0, 30).expect("time");
    let end = date(2026, 7, 12).and_hms_opt(1, 0, 30).expect("time");
    let sunday = non_working_day(date(2026, 7, 12), Vec::new());

    let result = classify_days(&[
        workday(date(2026, 7, 11), 480, vec![interval(start, end)]),
        sunday,
    ]);

    assert_eq!(result[0].actual_minutes, 120);
    assert_eq!(
        result[0].scheduled_minutes + result[0].legal_holiday_minutes,
        120
    );
}

// --- weekly statutory judgment (Decision 5) ----------------------------------

fn full_week_of_480(days_of_week: &[NaiveDate]) -> Vec<ClassificationDayInput> {
    days_of_week
        .iter()
        .map(|&d| {
            workday(
                d,
                420,
                vec![interval(
                    d.and_hms_opt(9, 0, 0).expect("time"),
                    d.and_hms_opt(17, 0, 0).expect("time"),
                )],
            )
        })
        .collect()
}

#[test]
fn weekly_excess_lands_on_the_day_where_cumulative_crosses_the_limit() {
    // 月-金 2400分 + 土曜（所定休日）240分 → 土曜の240分は全量週次法定外。
    let mut days = full_week_of_480(&[
        date(2026, 7, 6),
        date(2026, 7, 7),
        date(2026, 7, 8),
        date(2026, 7, 9),
        date(2026, 7, 10),
    ]);
    // 入力順に依存しないことも兼ねて、土曜を先頭に置く。
    days.insert(
        0,
        non_working_day(
            date(2026, 7, 11),
            vec![interval(at(2026, 7, 11, 9, 0), at(2026, 7, 11, 13, 0))],
        ),
    );

    let result = classify_days(&days);
    let saturday = result.last().expect("saturday");
    assert_eq!(saturday.work_date, date(2026, 7, 11));
    assert_eq!(saturday.actual_minutes, 240);
    assert_eq!(saturday.statutory_excess_minutes, 240);
    assert_eq!(saturday.scheduled_minutes, 0);
    assert_eq!(saturday.legal_holiday_minutes, 0);
}

#[test]
fn weekly_accumulation_resets_even_when_the_week_start_day_is_absent() {
    // 前週金曜 480分で週上限（480分）を使い切った後、日曜（週起算日）のデータが無くても
    // 翌週月曜で累積がリセットされること。
    let mut days = vec![
        workday(
            date(2026, 7, 10),
            420,
            vec![interval(at(2026, 7, 10, 9, 0), at(2026, 7, 10, 17, 0))],
        ),
        workday(
            date(2026, 7, 13),
            420,
            vec![interval(at(2026, 7, 13, 9, 0), at(2026, 7, 13, 17, 0))],
        ),
    ];

    for day in &mut days {
        day.rules.statutory_weekly_minutes = 480;
    }

    let result = classify_days(&days);
    // 月曜 480分は新しい週として週次法定外なし（日次480以内）。
    let monday = &result[1];
    assert_eq!(monday.work_date, date(2026, 7, 13));
    assert_eq!(monday.statutory_excess_minutes, 0);
}

#[test]
fn changing_week_start_weekday_resets_accumulation_at_the_new_boundary() {
    // 月曜起算の規則で月火 960分（週上限）、水曜から水曜起算の規則 → 水曜で週リセット。
    let monday_rules = WorkRuleParameters {
        week_start_weekday: 1,
        statutory_weekly_minutes: 960,
        ..default_rules()
    };
    let wednesday_rules = WorkRuleParameters {
        week_start_weekday: 3,
        statutory_weekly_minutes: 960,
        ..default_rules()
    };
    let mut monday = workday(
        date(2026, 7, 6),
        420,
        vec![interval(at(2026, 7, 6, 0, 0), at(2026, 7, 7, 0, 0))],
    );
    monday.rules = monday_rules;
    let mut tuesday = workday(
        date(2026, 7, 7),
        420,
        vec![interval(at(2026, 7, 7, 0, 0), at(2026, 7, 8, 0, 0))],
    );
    tuesday.rules = monday_rules;
    let mut wednesday = workday(
        date(2026, 7, 8),
        420,
        vec![interval(at(2026, 7, 8, 9, 0), at(2026, 7, 8, 17, 0))],
    );
    wednesday.rules = wednesday_rules;

    let result = classify_days(&[monday, tuesday, wednesday]);
    // 水曜は新しい週の初日 → 週次法定外 0（日次480以内）。
    assert_eq!(result[2].statutory_excess_minutes, 0);
}

// --- flex (Decision 8) ----------------------------------------------------------

#[test]
fn flex_days_have_no_daily_partition_but_keep_actual_and_night() {
    let mut day = workday(
        date(2026, 7, 6),
        540,
        vec![interval(at(2026, 7, 6, 15, 0), at(2026, 7, 6, 23, 0))],
    );
    day.schedule_type = ScheduleType::Flex;

    let result = classify_days(&[day]);
    assert_eq!(result[0].actual_minutes, 480);
    assert_eq!(result[0].night_minutes, 60);
    assert_eq!(result[0].scheduled_minutes, 0);
    assert_eq!(result[0].statutory_within_minutes, 0);
    assert_eq!(result[0].statutory_excess_minutes, 0);
}
