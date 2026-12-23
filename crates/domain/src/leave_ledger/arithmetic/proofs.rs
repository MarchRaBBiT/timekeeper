//! 休暇台帳の算術の Kani 証明。日付を含む証明は `leave_ledger/proofs.rs` に置く。

use super::*;

/// 引当の合計は要求量（不足時は全残高）で、先のロットを使い切るまで次のロットへ進まない。
fn assert_split_is_fifo<const N: usize>() {
    let available: [i64; N] = std::array::from_fn(|_| i64::from(kani::any::<u32>()));
    let amount = i64::from(kani::any::<u32>());

    let takes = split_fifo(amount, available);

    assert_eq!(takes.len(), N);
    let mut unmet = amount;
    for (take, lot_minutes) in takes.iter().zip(available) {
        assert!(0 <= *take && *take <= lot_minutes);
        unmet -= take;
        assert!(unmet >= 0);
        // このロットに残りがあるなら、要求は既に満たされている。
        assert!(*take == lot_minutes || unmet == 0);
    }
    kani::cover!(unmet == 0 && takes.iter().all(|take| *take > 0));
    kani::cover!(unmet > 0);
}

#[kani::proof]
#[kani::unwind(3)]
fn two_lots_are_used_in_order() {
    assert_split_is_fifo::<2>();
}

#[kani::proof]
#[kani::unwind(4)]
fn three_lots_are_used_in_order() {
    assert_split_is_fifo::<3>();
}
