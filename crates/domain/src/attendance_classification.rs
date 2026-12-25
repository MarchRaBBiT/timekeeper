//! 日次労働時間区分の純ロジック（attendance-calculation-policy.md Decision 1–8, 10 の実装）。
//!
//! 入力は resolved workday snapshot（予定側）と effective 打刻から導出した
//! 実労働区間の列（Decision 2）。出力は基本区分 4 種（所定内 / 法定内残業 /
//! 法定外残業 / 法定休日）の partition と深夜 overlay の分値（整数分・丸めなし）。

use std::iter;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};

use crate::work_schedules::{ResolvedDayKind, ScheduleType};

use arithmetic::{
    classify_day, split_shift, subtract_breaks, DayMinutes, DayTreatment, NightBand, ShiftSegment,
    WeekTally,
};

mod arithmetic;
#[cfg(kani)]
mod proofs;

const MINUTES_PER_DAY: i64 = 24 * 60;
const NANOS_PER_SECOND: i128 = 1_000_000_000;
const NANOS_PER_MINUTE: i128 = 60 * NANOS_PER_SECOND;

/// 就業規則マスタの 1 行分のパラメータ（Decision 11）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkRuleParameters {
    pub statutory_daily_minutes: i64,
    pub statutory_weekly_minutes: i64,
    pub night_start: NaiveTime,
    pub night_end: NaiveTime,
    /// ISO weekday (1 = Monday .. 7 = Sunday)
    pub week_start_weekday: u8,
    /// ISO weekday (1 = Monday .. 7 = Sunday)
    pub legal_holiday_weekday: u8,
}

/// 実労働区間（閉開区間 `[start, end)`、Decision 2 の唯一の中間表現）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActualWorkInterval {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

impl ActualWorkInterval {
    pub fn minutes(&self) -> i64 {
        (self.end - self.start).num_minutes().max(0)
    }
}

/// 区分計算への日次入力。`intervals` は当該 `work_date` に帰属する実労働区間列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassificationDayInput {
    pub work_date: NaiveDate,
    pub day_kind: ResolvedDayKind,
    pub schedule_type: ScheduleType,
    pub expected_work_minutes: i64,
    pub intervals: Vec<ActualWorkInterval>,
    /// その日時点で有効な就業規則パラメータ。
    pub rules: WorkRuleParameters,
}

/// 日次区分の出力（すべて丸めなしの整数分、Decision 10）。
///
/// 不変条件: `scheduled + statutory_within + statutory_excess + legal_holiday == actual`
/// （fixed 日）。flex 日は partition を持たず `actual` / `night` のみ（Decision 8）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyClassification {
    pub work_date: NaiveDate,
    pub schedule_type: ScheduleType,
    pub actual_minutes: i64,
    pub scheduled_minutes: i64,
    pub statutory_within_minutes: i64,
    pub statutory_excess_minutes: i64,
    pub legal_holiday_minutes: i64,
    pub night_minutes: i64,
}

/// effective 打刻（clock/break）から実労働区間列を導出する（Decision 2）。
///
/// - clock_in / clock_out のどちらかが欠ける進行中 attendance は区間なし（全区分 0 分）
/// - 休憩は完了済み（end あり）のもののみ、実際に発生した時刻で除去する
/// - 勤務範囲外にはみ出した休憩は勤務範囲へクリップする
pub fn build_actual_intervals(
    clock_in: Option<NaiveDateTime>,
    clock_out: Option<NaiveDateTime>,
    breaks: &[(NaiveDateTime, Option<NaiveDateTime>)],
) -> Vec<ActualWorkInterval> {
    let (Some(start), Some(end)) = (clock_in, clock_out) else {
        return Vec::new();
    };
    let mut completed: Vec<(NaiveDateTime, NaiveDateTime)> = breaks
        .iter()
        .filter_map(|(break_start, break_end)| break_end.map(|break_end| (*break_start, break_end)))
        .collect();
    completed.sort();

    subtract_breaks(start, end, completed)
        .into_iter()
        .map(|(start, end)| ActualWorkInterval { start, end })
        .collect()
}

/// `week_start_weekday` を起算曜日として、`date` の属する週の開始日を返す（Decision 5）。
pub fn week_start_date(date: NaiveDate, week_start_weekday: u8) -> NaiveDate {
    let weekday = i64::from(date.weekday().number_from_monday());
    let start = i64::from(week_start_weekday);
    date - Duration::days((weekday - start).rem_euclid(7))
}

/// 窓内の日次入力を時系列で区分計算する。
///
/// 呼び出し側は週次判定（Decision 5）のため、対象月に重なる週の全日
/// （前月末・翌月頭を含む）を渡すこと。欠測日（入力に無い日）は 0 分として扱われる。
/// 0:00 をまたぐ勤務の休日判定（Decision 6）のため、最後の勤務の翌日も打刻の有無によらず渡すこと。
/// 翌日の欠落は [`reaches_unresolved_legal_holiday`] で検出できる。
pub fn classify_days(days: &[ClassificationDayInput]) -> Vec<DailyClassification> {
    let mut ordered: Vec<&ClassificationDayInput> = days.iter().collect();
    ordered.sort_by_key(|day| day.work_date);

    let is_legal_holiday_on = |date: NaiveDate| {
        days.iter()
            .any(|day| day.work_date == date && is_legal_holiday(day))
    };
    let mut results = Vec::with_capacity(ordered.len());
    let mut tally: Option<WeekTally<NaiveDate>> = None;

    for day in ordered {
        let shift = split_shift(
            day.intervals
                .iter()
                .flat_map(|interval| split_at_midnights(*interval))
                .map(|(date, minutes)| ShiftSegment {
                    minutes,
                    on_legal_holiday: is_legal_holiday_on(date),
                }),
            day.rules.statutory_daily_minutes,
        );
        let (buckets, next_tally) = classify_day(
            DayMinutes {
                week: week_start_date(day.work_date, day.rules.week_start_weekday),
                treatment: match day.schedule_type {
                    ScheduleType::Flex => DayTreatment::Flex,
                    ScheduleType::Fixed => DayTreatment::Regular,
                },
                shift,
                expected: day.expected_work_minutes,
                statutory_weekly: day.rules.statutory_weekly_minutes,
            },
            tally,
        );
        tally = Some(next_tally);

        results.push(DailyClassification {
            work_date: day.work_date,
            schedule_type: day.schedule_type,
            actual_minutes: shift.legal_holiday + shift.ordinary,
            scheduled_minutes: buckets.scheduled,
            statutory_within_minutes: buckets.statutory_within,
            statutory_excess_minutes: buckets.statutory_excess,
            legal_holiday_minutes: buckets.legal_holiday,
            night_minutes: night_minutes(
                &day.intervals,
                day.rules.night_start,
                day.rules.night_end,
            ),
        });
    }
    results
}

/// flex 清算期間の法定総枠（週法定 × 清算期間暦日数 ÷ 7、分値切り捨て。Decision 8）。
pub fn statutory_period_frame_minutes(
    statutory_weekly_minutes: i64,
    period_calendar_days: i64,
) -> i64 {
    (statutory_weekly_minutes.max(0) * period_calendar_days.max(0)) / 7
}

/// flex 清算期間単位の区分（Decision 8）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlexPeriodClassification {
    pub scheduled_minutes: i64,
    pub statutory_within_minutes: i64,
    pub statutory_excess_minutes: i64,
}

/// flex 清算期間の実績計（法定休日労働分を除外済み）を区分する。
///
/// 法定外を先に確定してから所定内を clamp することで、契約所定 > 法定総枠の
/// 誤設定でも負値を返さない（`scheduled + within + excess == actual` を常に満たす）。
pub fn classify_flex_period(
    actual_minutes: i64,
    contracted_minutes: i64,
    statutory_frame_minutes: i64,
) -> FlexPeriodClassification {
    let actual = actual_minutes.max(0);
    let excess = (actual - statutory_frame_minutes.max(0)).max(0);
    let scheduled = (actual - excess).min(contracted_minutes.max(0));
    FlexPeriodClassification {
        scheduled_minutes: scheduled,
        statutory_within_minutes: actual - excess - scheduled,
        statutory_excess_minutes: excess,
    }
}

/// 勤務が及ぶ指定曜日の日種別が入力に無く、法定休日労働かどうかを決められない勤務があるか。
///
/// 勤務日とみなして区分しないのは、休日割増の対象が集計から黙って漏れるため。
pub fn reaches_unresolved_legal_holiday(days: &[ClassificationDayInput]) -> bool {
    days.iter().any(|day| {
        day.intervals
            .iter()
            .flat_map(|interval| split_at_midnights(*interval))
            .any(|(date, minutes)| {
                minutes > 0
                    && is_weekday(date, day.rules.legal_holiday_weekday)
                    && !days.iter().any(|resolved| resolved.work_date == date)
            })
    })
}

/// 実労働区間を暦日ごとに分け、暦日と分数を時系列で返す。
///
/// 断片ごとに時刻の差を取らない。分未満の切り捨てが重なり、合計が区間の分数と一致しなくなるため、
/// 区間の分数を 0:00 までの分数で順に割り当てる。
fn split_at_midnights(interval: ActualWorkInterval) -> impl Iterator<Item = (NaiveDate, i64)> {
    let first_date = interval.start.date();
    let until_midnight = first_date.succ_opt().map_or(MINUTES_PER_DAY, |next_date| {
        (next_date.and_time(NaiveTime::MIN) - interval.start).num_minutes()
    });
    let capacities = iter::once(until_midnight).chain(iter::repeat(MINUTES_PER_DAY));
    first_date.iter_days().zip(capacities).scan(
        interval.minutes(),
        |remaining, (date, capacity)| {
            if *remaining == 0 {
                return None;
            }
            let minutes = capacity.min(*remaining);
            *remaining -= minutes;
            Some((date, minutes))
        },
    )
}

fn is_weekday(date: NaiveDate, iso_weekday: u8) -> bool {
    date.weekday().number_from_monday() == u32::from(iso_weekday)
}

fn is_legal_holiday(day: &ClassificationDayInput) -> bool {
    is_weekday(day.work_date, day.rules.legal_holiday_weekday)
        && matches!(
            day.day_kind,
            ResolvedDayKind::ScheduledNonWorkingDay | ResolvedDayKind::PublicHoliday
        )
}

/// 実労働区間列と暦日ごとの深夜帯の交差分（Decision 3）。
fn night_minutes(
    intervals: &[ActualWorkInterval],
    night_start: NaiveTime,
    night_end: NaiveTime,
) -> i64 {
    let band = NightBand {
        start: nanos_since_midnight(night_start),
        end: nanos_since_midnight(night_end),
        ticks_per_minute: NANOS_PER_MINUTE,
    };
    intervals
        .iter()
        .map(|interval| {
            let work_start = nanos_since_midnight(interval.start.time());
            band.overlap_minutes(
                work_start,
                work_start + nanos(interval.end - interval.start),
            )
        })
        .sum()
}

fn nanos_since_midnight(time: NaiveTime) -> i128 {
    i128::from(time.num_seconds_from_midnight()) * NANOS_PER_SECOND + i128::from(time.nanosecond())
}

fn nanos(duration: TimeDelta) -> i128 {
    i128::from(duration.num_seconds()) * NANOS_PER_SECOND + i128::from(duration.subsec_nanos())
}
