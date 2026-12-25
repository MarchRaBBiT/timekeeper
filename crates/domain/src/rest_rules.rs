//! 休憩（労基法 34 条）と勤務間の休息の判定。
//!
//! 下限値はここに持たず、呼び出し側が設定マスタから渡す（共通作業規約 8）。

use chrono::NaiveDateTime;

#[cfg(kani)]
mod proofs;

/// 労働時間の長さに応じた休憩の下限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakRule {
    pub six_hour_threshold_minutes: i64,
    pub six_hour_minimum_minutes: i64,
    pub eight_hour_threshold_minutes: i64,
    pub eight_hour_minimum_minutes: i64,
}

/// 始業から終業までの `span_minutes` のうち、休憩 `break_minutes` が下限に足りないか。
///
/// 拘束時間を閾値と比べない。労働時間がちょうど 8 時間の日でも、45 分の休憩を加えると
/// 8 時間を超え、適法な休憩を不足と判定するため。
pub fn has_insufficient_break(span_minutes: i64, break_minutes: i64, rule: &BreakRule) -> bool {
    let work_minutes = span_minutes - break_minutes;
    let required = if work_minutes > rule.eight_hour_threshold_minutes {
        rule.eight_hour_minimum_minutes
    } else if work_minutes > rule.six_hour_threshold_minutes {
        rule.six_hour_minimum_minutes
    } else {
        0
    };
    break_minutes < required
}

/// 前の勤務の終業から次の始業までの休息が、`minimum_minutes` に足りないか。
pub fn has_insufficient_rest(
    previous_clock_out: NaiveDateTime,
    clock_in: NaiveDateTime,
    minimum_minutes: i64,
) -> bool {
    (clock_in - previous_clock_out).num_minutes() < minimum_minutes
}
