//! 36 協定の上限判定の Kani 証明。実行は `cargo kani -p timekeeper-domain`。
//!
//! 1 か月の分数は 31 日分まで、日付は 2000〜2100 年の有界検証とする。

use super::*;

const LONGEST_MONTH: i64 = 31 * 1440;

fn any_in(low: i64, high: i64) -> i64 {
    let value: i32 = kani::any();
    let value = i64::from(value);
    kani::assume(low <= value && value <= high);
    value
}

fn any_month() -> MonthMinutes {
    let month = MonthMinutes {
        statutory_excess: any_in(0, LONGEST_MONTH),
        legal_holiday: any_in(0, LONGEST_MONTH),
    };
    kani::assume(month.statutory_excess + month.legal_holiday <= LONGEST_MONTH);
    month
}

/// 労基法 36 条 6 項 3 号: 時間外と休日の合計について、2・3・4・5・6 か月のどの平均も上限を
/// 超えないときに限り、最大の平均は上限を超えない。
#[kani::proof]
#[kani::unwind(8)]
fn highest_average_exceeds_the_limit_only_when_some_period_does() {
    let recent: [MonthMinutes; LONGEST_AVERAGE_MONTHS] = std::array::from_fn(|_| any_month());
    let limit = any_in(0, LONGEST_MONTH);
    let worked = recent.map(|month| month.statutory_excess + month.legal_holiday);
    let two = worked[0] + worked[1];
    let three = two + worked[2];
    let four = three + worked[3];
    let five = four + worked[4];
    let six = five + worked[5];

    let some_period_exceeds = two > 2 * limit
        || three > 3 * limit
        || four > 4 * limit
        || five > 5 * limit
        || six > 6 * limit;

    assert_eq!(highest_average(&recent) > limit, some_period_exceeds);
    kani::cover!(some_period_exceeds && two <= 2 * limit);
}

/// 上限ちょうどは超過ではない。警告は、上限に対する割合へ達する 1 分前より早くは出ない。
#[kani::proof]
fn a_value_is_exceeded_only_above_the_limit_and_warned_from_the_ratio() {
    let value = any_in(0, 12 * LONGEST_MONTH);
    let limit = any_in(1, 5_270_400);
    let ratio = any_in(1, 100);

    let status = limit_status(value, limit, ratio);

    assert_eq!(status == LimitStatus::Exceeded, value > limit);
    match status {
        LimitStatus::Ok => assert!(value * 100 < limit * ratio),
        LimitStatus::Warning => assert!((value + 1) * 100 > limit * ratio),
        LimitStatus::Exceeded => {}
    }
    kani::cover!(value == limit);
}

/// どの月も、設定した月に始まる 12 か月の年度にちょうど 1 回だけ属する。
#[kani::proof]
fn every_month_belongs_to_the_fiscal_year_that_started_within_twelve_months() {
    let month_start =
        NaiveDate::from_ymd_opt(any_in(2000, 2100) as i32, any_in(1, 12) as u32, 1).unwrap();
    let fiscal_start_month = any_in(1, 12) as u32;

    let start = fiscal_year_start(month_start, fiscal_start_month).unwrap();

    assert_eq!((start.month(), start.day()), (fiscal_start_month, 1));
    let elapsed = (month_start.year() - start.year()) * 12 + month_start.month() as i32
        - start.month() as i32;
    assert!((0..12).contains(&elapsed));
}
