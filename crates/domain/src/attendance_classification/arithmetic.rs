//! 勤怠区分の算術。暦（chrono）と打刻の取得元から切り離した純関数だけを置く。

#[cfg(kani)]
mod proofs;

const MINUTES_PER_DAY: i128 = 24 * 60;

/// 勤務範囲 `[start, end)` から休憩を除いた、空でない区間を時系列で返す。
///
/// `breaks` は開始時刻の昇順で渡すこと。重複・範囲外・空の休憩は許容する。
pub(super) fn subtract_breaks<T: Ord + Copy>(
    start: T,
    end: T,
    breaks: impl IntoIterator<Item = (T, T)>,
) -> Vec<(T, T)> {
    let mut worked = Vec::new();
    let mut cursor = start;
    for (break_start, break_end) in breaks {
        let break_start = break_start.max(start);
        let break_end = break_end.min(end);
        if break_start >= break_end {
            continue;
        }
        if cursor < break_start {
            worked.push((cursor, break_start));
        }
        cursor = cursor.max(break_end);
    }
    if cursor < end {
        worked.push((cursor, end));
    }
    worked
}

/// 暦日ごとに繰り返す深夜帯。`start > end` は日跨ぎ帯、`start == end` は空帯。
///
/// 値は 0:00 からの tick 数。tick を分に固定しないのは、秒以下を含む打刻を先に分へ丸めると、
/// 帯の境界で切り捨てる現行の分数と結果が変わるため。
#[derive(Clone, Copy)]
pub(super) struct NightBand {
    pub start: i128,
    pub end: i128,
    pub ticks_per_minute: i128,
}

impl NightBand {
    /// 区間 `[work_start, work_end)` と深夜帯の交差分。
    ///
    /// 引数は勤務開始日の 0:00 からの tick 数。0:00 と帯の端で区切った断片ごとに分未満を切り捨てる。
    pub(super) fn overlap_minutes(&self, work_start: i128, work_end: i128) -> i64 {
        if self.start == self.end {
            return 0;
        }
        let day_length = MINUTES_PER_DAY * self.ticks_per_minute;
        let minutes_within = |from: i128, to: i128| {
            (work_end.min(to) - work_start.max(from)).max(0) / self.ticks_per_minute
        };

        let mut total = 0;
        let mut midnight = 0;
        while midnight < work_end {
            let band_start = midnight + self.start;
            let band_end = midnight + self.end;
            total += if self.start > self.end {
                minutes_within(midnight, band_end)
                    + minutes_within(band_start, midnight + day_length)
            } else {
                minutes_within(band_start, band_end)
            };
            midnight += day_length;
        }
        total as i64
    }
}

/// 0:00 で区切った勤務の一部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShiftSegment {
    pub minutes: i64,
    pub on_legal_holiday: bool,
}

/// 1 勤務の内訳。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ShiftMinutes {
    /// Decision 6: 法定休日の暦日に働いた分。日次・週次の法定判定から除外する。
    pub legal_holiday: i64,
    pub ordinary: i64,
    /// `ordinary` のうち、勤務の開始から通算して日次法定労働時間に収まる分。
    pub within_daily_limit: i64,
}

/// 時系列の部分から 1 勤務の内訳を求める。
///
/// 日次の通算を法定休日の前後で打ち切らないのは、0:00 をまたいでも一つの継続勤務であるため。
pub(super) fn split_shift(
    segments: impl IntoIterator<Item = ShiftSegment>,
    statutory_daily: i64,
) -> ShiftMinutes {
    let mut shift = ShiftMinutes::default();
    let mut daily_remaining = statutory_daily.max(0);
    for segment in segments {
        if segment.on_legal_holiday {
            shift.legal_holiday += segment.minutes;
        } else {
            shift.ordinary += segment.minutes;
            shift.within_daily_limit += segment.minutes.min(daily_remaining);
        }
        daily_remaining = (daily_remaining - segment.minutes).max(0);
    }
    shift
}

/// 法定休日労働を除いた分の扱い。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DayTreatment {
    /// Decision 8: 日次・週次判定の対象外。清算期間単位で別途区分する。
    Flex,
    Regular,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DayMinutes<W> {
    /// 属する週の識別子（週の開始日）。
    pub week: W,
    pub treatment: DayTreatment,
    pub shift: ShiftMinutes,
    pub expected: i64,
    pub statutory_weekly: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Buckets {
    pub scheduled: i64,
    pub statutory_within: i64,
    pub statutory_excess: i64,
    pub legal_holiday: i64,
}

/// 週次判定のために日をまたいで持ち越す累積。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WeekTally<W> {
    pub week: W,
    pub counted: i64,
}

/// 1 日分を区分し、次の日へ渡す週次累積とともに返す。日付の昇順に呼ぶこと。
pub(super) fn classify_day<W: PartialEq>(
    day: DayMinutes<W>,
    previous: Option<WeekTally<W>>,
) -> (Buckets, WeekTally<W>) {
    let counted = previous
        .filter(|tally| tally.week == day.week)
        .map_or(0, |tally| tally.counted);

    let (buckets, newly_counted) = match day.treatment {
        DayTreatment::Flex => (Buckets::default(), 0),
        DayTreatment::Regular => {
            // Decision 4・5: 週次累積は「日次法定外にならなかった分」のみを対象とする。
            let available = (day.statutory_weekly - counted).max(0);
            let statutory = day.shift.within_daily_limit.min(available);
            // Decision 7: 所定内 / 法定内残業は日次の分量比較。
            let scheduled = statutory.min(day.expected.max(0));
            (
                Buckets {
                    scheduled,
                    statutory_within: statutory - scheduled,
                    statutory_excess: day.shift.ordinary - statutory,
                    legal_holiday: 0,
                },
                statutory,
            )
        }
    };

    (
        Buckets {
            legal_holiday: day.shift.legal_holiday,
            ..buckets
        },
        WeekTally {
            week: day.week,
            counted: counted + newly_counted,
        },
    )
}
