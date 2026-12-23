//! 休暇台帳の算術。ロットの識別子と暦から切り離した純関数だけを置く。

#[cfg(kani)]
mod proofs;

/// `amount` を先頭のロットから順に割り当て、ロットごとの引当分を同じ並びで返す。
///
/// 残高が足りない場合は、全ロットを使い切った引当を返す。
pub(super) fn split_fifo(amount: i64, available: impl IntoIterator<Item = i64>) -> Vec<i64> {
    let mut unmet = amount;
    let mut takes = Vec::new();
    for lot_minutes in available {
        let take = unmet.min(lot_minutes);
        takes.push(take);
        unmet -= take;
    }
    takes
}
