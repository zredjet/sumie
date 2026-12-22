//! 呼び手のバイト列の共有（ADR-34 (2)・ADR-41 (6)）。フォントのバイト列は写さずに `Arc` の数だけ増やして持つ。中身の
//! 大きさは呼び手のもので、こちらでは数えない（数えるのは並びの置き場だけ）。

use std::sync::Arc;

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;

/// 共有したバイト列（呼び手が作る。中身を写さない：Kura は mmap をそのまま渡す）。
pub type SharedBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// 並びの 1 つの大きさ（64 ビットのターゲットの `Arc<dyn …>`。数える量がツールチェーンで変わらないように定数で持つ）。
const SHARE_BYTES: u64 = 16;

/// `Arc` を共有する（`Clone::clone` を mem の外で使わないための包み。ADR-41 (6)）。
#[expect(clippy::disallowed_methods, reason = "Arc の共有は数を増やすだけで確保しない")]
fn share<T: ?Sized>(a: &Arc<T>) -> Arc<T> {
    Arc::clone(a)
}

/// 数えた量（作り終えずに捨てたら `Budget` に返す。`MVec` の `Drop` と同じ約束）。
struct Counted<'b> {
    budget: &'b Budget<'b>,
    bytes: u64,
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

/// 共有したバイト列の並び（段の結果に残す。`Frozen` と同じく `Budget` から切り離してある）。
pub(crate) struct FrozenShares {
    v: Vec<SharedBytes>,
    /// 数えた量（頼んだ容量 × [`SHARE_BYTES`]）
    bytes: u64,
}

impl FrozenShares {
    /// `s` の 1 つずつから取り出したバイト列を共有して並べる（数えてからまとめて確保する。手間は `cost::append` の 1 回）。
    #[expect(
        clippy::disallowed_methods,
        reason = "mem の中の確保の口（数えてから try_reserve_exact で取り、その内で足す）"
    )]
    pub(crate) fn of<'b, S>(
        budget: &'b Budget<'b>,
        s: &[S],
        bytes_of: impl Fn(&S) -> &SharedBytes,
    ) -> Result<FrozenShares, Error> {
        const {
            if size_of::<SharedBytes>() as u64 > SHARE_BYTES {
                panic!("Arc<dyn …> が SHARE_BYTES より大きい（組むときに止める）");
            }
        }
        let bytes = (s.len() as u64).checked_mul(SHARE_BYTES).ok_or_else(|| budget.too_large())?;
        if bytes > 0 {
            budget.spend(cost::ALLOC_STEP)?;
        }
        budget.charge(bytes)?;
        // ここから先の誤りは、数えた量を返して止まる（`v` の共有も Drop で返る）
        let mut counted = Counted { budget, bytes };
        let mut v = Vec::new();
        if v.try_reserve_exact(s.len()).is_err() {
            return Err(budget.out_of_memory(bytes));
        }
        for x in s {
            budget.spend(cost::OP_STEP.saturating_add(cost::copy(SHARE_BYTES)))?;
            v.push(share(bytes_of(x)));
        }
        // 作り終えたら切り離す（段の勘定には最後まで残る。段の結果の量は `bytes` が持つ）
        counted.bytes = 0;
        Ok(FrozenShares { v, bytes })
    }

    pub(crate) fn len(&self) -> usize {
        self.v.len()
    }

    /// `i` 番目のバイト列。
    pub(crate) fn get(&self, i: usize) -> Option<&[u8]> {
        self.v.get(i).map(|a| (**a).as_ref())
    }

    /// 持ち続ける量（並びの置き場だけ。バイト列そのものは呼び手のもの）。
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}
