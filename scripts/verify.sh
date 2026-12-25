#!/usr/bin/env bash
# 手元の全チェック（CLAUDE.md の「全チェック」）。m0 に入れるときに 1 回だけ流す。
# 組み立てる量を減らすため、手元は release だけにする（ADR-267 (3)）。debug・target-cpu=native・Linux・ファズの種の流し直しは
# CI（.github/workflows/ci.yml）が見る。手元だけの段は、書体の爆弾の大きい版と、sumie-tools・testkit の試験の release。
# x86_64 の macOS（約束の外）は、どちらでもふだんは流さない。
#
#   scripts/verify.sh                         ふだんの形
#   SUMIE_VERIFY_FULL=1 scripts/verify.sh     手元で全部を流す形（debug・native・x86_64・ファズを足す。ふだんは使わない）。
#                                             飛ばした段があれば最後に並べ、終わりの状態を 3 にする
#   SUMIE_GOLDEN_BASE=<rev> scripts/verify.sh ゴールデンの追記の確かめの基準（既定は origin/main との分かれ目。履歴の全体も見る）
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
full="${SUMIE_VERIFY_FULL:-}"
skipped=()

step() { printf '\n== %s\n' "$1"; }

step "整形"
cargo fmt --all -- --check
cargo fmt --manifest-path scripts/lint-probe/Cargo.toml -- --check
cargo fmt --manifest-path fuzz/Cargo.toml -- --check

step "clippy（引けない口も拾う）"
scripts/clippy.sh

step "禁じる口の一覧（std の文書から作り直したものと同じか）"
cargo run --locked -q --release -p sumie-tools -- gen-disallowed --check

step "禁じる口の試し"
cargo run --locked -q --release -p sumie-tools -- check-lint-probe

step "試験（release）"
cargo test --locked --workspace --release
# 書体の爆弾の大きい版（ふだんの試験では飛ばす。CI では流れないので、ここで必ず流す）
large="$(cargo test --locked -p sumie --release --test attacks_text -- --ignored)" || { printf '%s\n' "$large"; exit 1; }
printf '%s\n' "$large"
# 当たる試験がなくても cargo は成功で終わる
grep -q '^test result: ok\. [1-9]' <<<"$large" || { echo "書体の爆弾の大きい版の試験がない"; exit 1; }

step "ゴールデンは追記だけ"
scripts/check-goldens-append-only.sh --self-test
scripts/check-goldens-append-only.sh --history
scripts/check-goldens-append-only.sh ${SUMIE_GOLDEN_BASE:+"$SUMIE_GOLDEN_BASE"}

step "本番の依存"
scripts/check-deps.sh

if [[ "$full" == 1 ]]; then
  step "試験（debug）"
  cargo test --locked --workspace

  step "試験（release・target-cpu=native。値がビルドの設定に依らない。determinism.md §1.2）"
  RUSTFLAGS="-C target-cpu=native" CARGO_TARGET_DIR="$root/target/native" cargo test --locked -p sumie --release

  if [[ "$(uname -s)" != "Darwin" ]]; then
    : # x86_64-apple-darwin は macOS だけの確かめ（Linux では対象外で、飛ばした段に数えない）
  elif ! rustup target list --installed 2>/dev/null | grep -qx "x86_64-apple-darwin"; then
    skipped+=("x86_64-apple-darwin（ターゲットがない：rustup target add x86_64-apple-darwin）")
  elif ! arch -x86_64 /usr/bin/true 2>/dev/null; then
    skipped+=("x86_64-apple-darwin（Rosetta 2 がない）")
  else
    step "試験（x86_64-apple-darwin。Rosetta 2。約束の外の安い確かめ）"
    cargo test --locked -p sumie --target x86_64-apple-darwin
  fi

  if cargo fuzz --version >/dev/null 2>&1; then
    step "ファズの組み立てと種の流し直し（fuzz/rust-toolchain.toml の nightly）"
    scripts/fuzz-seeds.sh
  else
    skipped+=("ファズ（cargo-fuzz がない）")
  fi
fi

if [[ ${#skipped[@]} -gt 0 ]]; then
  printf '\n全チェックの残りは通った。飛ばした段：\n'
  printf '  - %s\n' "${skipped[@]}"
  exit 3
fi
printf '\n手元の全チェックが通った%s\n' "$([[ "$full" == 1 ]] || echo '（残りは CI が見る）')"
