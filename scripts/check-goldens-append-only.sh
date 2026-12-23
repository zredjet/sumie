#!/usr/bin/env bash
# 凍結した版のゴールデン（crates/sumie/goldens/render-v<N>.jsonl と、組版の shape-v<N>.jsonl）が、基準のコミットから変わっていないかを
# 確かめる（determinism.md §10・ADR-05・ADR-20・ADR-41 (7)・ADR-56 (3)）。
#   - 今の版（crates/sumie/src/lib.rs の RENDERER）とそれより新しい版のファイル：基準の中身が今の中身の頭とバイトで
#     同じ（追記だけ）
#   - 今の版より古いファイル：基準とまったく同じ（凍結した記録。追記もしない）
#   - 版は下げない（基準の版が今の版より大きければ誤り。履歴では版が下がるコミットを誤りにする。ADR-62 (1)）
#   - 基準にあったファイルが消えていない（名前を変えるのも消したのと同じ）
#   - 版 0（render-v0.jsonl・shape-v0.jsonl）は、今の版が 0 の間だけ見張らない（作り直してよい。ADR-20）。今の版が 1 以上になったら
#     古い版として凍結する（ADR-56 (3)）。estimate.jsonl は見張らない（ADR-33）
# 作業の木（コミットしていない変更を含む）を基準と比べる。ファイルの名前と行の形は tests/golden.rs が見る。
#
#   scripts/check-goldens-append-only.sh [--strict] [基準のコミット]
#       基準の既定は origin/main との分かれ目（なければ main との分かれ目、それもなければ最初のコミット）。
#       --strict は、基準が HEAD と同じ（比べる相手がない）ときに落とす（基準を明示して確かめたいときに使う。CI は
#       --history と、main の版のこのスクリプトでの比べで見る）
#   scripts/check-goldens-append-only.sh --history     履歴のすべてのコミットで、版のファイルが追記だけで、消して
#       いない（名前を変えていない）かを確かめる（基準に依らない。CI の取り消された回・失敗のあと・force push でも抜けない）。
#       合わせのコミットは、すべての親と比べる（どれか 1 つの親の追記で、ほかの親の行も全部残っていること）。
#       版 0 のファイルは、親と子の両方で今の版が 0 のコミットだけ外す。コミットしていない変更も HEAD と比べる
#   scripts/check-goldens-append-only.sh --self-test   この確かめ自身を、使い捨ての git で試す
set -euo pipefail

dir="crates/sumie/goldens"

# 今の版の数（RENDERER の "sumie-render/<N>"）。
version_of() {
  sed -n 's/^pub const RENDERER: &str = "sumie-render\/\([0-9][0-9]*\)";$/\1/p'
}

current_version() {
  version_of < crates/sumie/src/lib.rs
}

# コミット <c> の版の数。lib.rs がないか RENDERER を持たないコミット（版を決める前）は 0、RENDERER を持つのに決めた
# 形で読めないコミットは ERR（黙って 0 にしない。ADR-62 (1)）。
version_at() {
  local text v
  if ! text="$(git show "$1:crates/sumie/src/lib.rs" 2>/dev/null)"; then
    echo 0
    return
  fi
  v="$(version_of <<< "$text" || true)"
  if [[ -n "$v" ]]; then
    echo "$v"
  elif grep -q "RENDERER" <<< "$text"; then
    echo ERR
  else
    echo 0
  fi
}

# commits_of <道>：道に触れたすべてのコミットと、すべての合わせのコミット。道を渡しただけの `git rev-list` は、片方の親と同じ中身に
# なった合わせと、もう片方の親の側をたどらない（そこで消えた行を見逃す）。
commits_of() {
  { git rev-list --full-history HEAD -- "$1" && git rev-list --merges HEAD; } | sort -u
}

# parents_of <c>：親の並び（1 行に 1 つ。最初のコミットなら空）
parents_of() {
  git rev-list --parents -n 1 "$1" | tr ' ' '\n' | tail -n +2
}

# version_order：lib.rs を変えたすべてのコミットで、版が読めて、どの親よりも下がっていないかを確かめる。
version_order() {
  local bad=0 c p vc vp commits
  commits="$(commits_of crates/sumie/src/lib.rs)" || return 2
  while IFS= read -r c; do
    [[ -z "$c" ]] && continue
    vc="$(version_at "$c")"
    if [[ "$vc" == ERR ]]; then
      echo "$(git rev-parse --short "$c") の RENDERER の行が読めない（決めた形で書く）" >&2
      bad=1
      continue
    fi
    while IFS= read -r p; do
      [[ -z "$p" ]] && continue
      vp="$(version_at "$p")"
      [[ "$vp" == ERR ]] && continue
      if (( vc < vp )); then
        echo "$(git rev-parse --short "$c") で版を下げた（$vp → $vc。版は下げない。ADR-62 (1)）" >&2
        bad=1
      fi
    done < <(parents_of "$c")
  done <<< "$commits"
  return "$bad"
}

# check <基準> <今の版>：0 は通る、1 は変えた、2 は確かめられない（基準がない・読めない）
check() {
  local base="$1" cur="$2"
  if ! git rev-parse --verify --quiet "${base}^{commit}" >/dev/null; then
    echo "基準のコミット $base がない（打ち間違いか、浅い clone）" >&2
    return 2
  fi
  local listing
  if ! listing="$(git ls-tree --name-only "$base" "$dir/")"; then
    echo "基準 $base のファイルの一覧を読めない" >&2
    return 2
  fi
  local bad=0 f name v old n bv
  bv="$(version_at "$base")"
  if [[ "$bv" == ERR ]]; then
    echo "基準 $base の RENDERER の行が読めない" >&2
    return 2
  fi
  if (( bv > cur )); then
    echo "基準 $base の版 $bv が今の版 $cur より大きい（版は下げない。ADR-62 (1)）" >&2
    return 1
  fi
  while IFS= read -r f; do
    [[ -z "$f" ]] && continue
    name="${f##*/}"
    case "$name" in
      estimate.jsonl) continue ;;
      render-v0.jsonl | shape-v0.jsonl) [[ "$cur" == 0 ]] && continue ;;
      render-v[0-9]*.jsonl | shape-v[0-9]*.jsonl) ;;
      *) continue ;;
    esac
    v="${name#*-v}"
    v="${v%.jsonl}"
    if [[ ! -f "$f" ]]; then
      echo "消えた：$f（凍結した版のゴールデンは消さない・名前を変えない）" >&2
      bad=1
      continue
    fi
    old="$(mktemp)"
    if ! git show "$base:$f" > "$old"; then
      echo "基準の $f を読めない" >&2
      rm -f "$old"
      return 2
    fi
    if (( v >= cur )); then
      n="$(wc -c < "$old" | tr -d ' ')"
      # 今の中身の頭 n バイトが基準の中身と同じか（macOS の cmp -n は短い方の終わりで失敗するので head で切る）
      if ! head -c "$n" "$f" | cmp -s - "$old"; then
        echo "書き換えた：$f（$base からの追記だけにする。既存の行を変えない・消さない）" >&2
        bad=1
      fi
    elif ! cmp -s "$old" "$f"; then
      echo "古い版を変えた：$f（今の版は $cur。古い版のファイルは記録として変えない）" >&2
      bad=1
    fi
    rm -f "$old"
  done <<< "$listing"
  return "$bad"
}

# keeps_lines <前> <後>：前の行が、後に全部、同じ順で残っているか（前は空でない）
keeps_lines() {
  awk 'BEGIN { n = 0; i = 0 } NR == FNR { a[n++] = $0; next } i < n && $0 "" == a[i] "" { i++ } END { exit (i < n) }' "$1" "$2"
}

# history_of <c> <今の版> <ファイル> <親…>：コミット 1 つの、版のファイル 1 つを、すべての親と比べる。
#   - どの親にあったファイルも消さない
#   - 今の版とそれより新しい版：どれか 1 つの親の追記で、ほかの親の行も全部残す（両方の枝が追記したあとの合わせ）
#   - 古い版：今の版と同じ版の親と、まったく同じ。ほかの親の行も消さない（枝だけが古い版に追記していたら、どう合わせても
#     通らない。枝を rebase して、新しい版のファイルに足す）
#   - 版 0 は、その親とこのコミットの両方で今の版が 0（凍結の前）なら見ない
# 親が 1 つなら、今の版は追記だけ、古い版は同じ、という決まりになる。
history_of() {
  local c="$1" vc="$2" f="$3" p vp vn n bad=0 seen=0 kept=0 old new short
  shift 3
  short="$(git rev-parse --short "$c")"
  vn="${f##*-v}"
  vn="${vn%.jsonl}"
  old="$(mktemp)"
  new="$(mktemp)"
  if git cat-file -e "$c:$f" 2>/dev/null; then
    git show "$c:$f" > "$new" || bad=2
  else
    rm -f "$new"
  fi
  for p in "$@"; do
    [[ "$bad" == 0 ]] || break
    git cat-file -e "$p:$f" 2>/dev/null || continue
    vp="$(version_at "$p")"
    [[ "$vp" == ERR ]] && vp=0
    (( vn == 0 && vp == 0 && vc == 0 )) && continue
    seen=1
    if [[ ! -f "$new" ]]; then
      echo "$short で消した（名前を変えた）：$f" >&2
      bad=1
    elif ! git show "$p:$f" > "$old"; then
      bad=2
    elif cmp -s "$old" "$new"; then
      kept=1
    elif (( vn < vc )); then
      # 凍結の前の版 0 は、中身を問わない（ほかの親か、下の kept が見る）
      if (( vp == vc )) || { (( vn > 0 || vp > 0 )) && ! keeps_lines "$old" "$new"; }; then
        echo "$short で古い版を変えた（今の版 $vc）：$f" >&2
        bad=1
      fi
    else
      # 今の側もファイルに置いてから比べる（`git show` を `head` につなぐと、追記が大きいときに途中で切られて誤りになる）
      n="$(wc -c < "$old" | tr -d ' ')"
      if head -c "$n" "$new" | cmp -s - "$old"; then
        kept=1
      elif ! keeps_lines "$old" "$new"; then
        echo "$short で書き換えた：$f" >&2
        bad=1
      fi
    fi
  done
  rm -f "$old" "$new"
  if [[ "$bad" == 0 && "$seen" == 1 && "$kept" == 0 ]]; then
    echo "$short で書き換えた（どの親の追記でもない）：$f" >&2
    bad=1
  fi
  return "$bad"
}

# history：版のファイルに触れたすべてのコミットと、すべての合わせのコミットを、すべての親と比べる（[history_of]）。
history_check() {
  local bad=0 got=0 c p f vc parents commits
  version_order || got=$?
  [[ "$got" == 2 ]] && return 2
  [[ "$got" == 0 ]] || bad=1
  commits="$(commits_of "$dir/")" || return 2
  while IFS= read -r c; do
    [[ -z "$c" ]] && continue
    parents="$(parents_of "$c")"
    [[ -z "$parents" ]] && continue
    vc="$(version_at "$c")"
    [[ "$vc" == ERR ]] && vc=0 # 読めないことは version_order が誤りにする
    while IFS= read -r f; do
      case "${f##*/}" in
        render-v[0-9]*.jsonl | shape-v[0-9]*.jsonl) ;;
        *) continue ;;
      esac
      got=0
      # 親の並びは、空白で分ける（コミットの番号だけ）
      # shellcheck disable=SC2086
      history_of "$c" "$vc" "$f" $parents || got=$?
      [[ "$got" == 2 ]] && return 2
      [[ "$got" == 0 ]] || bad=1
    done < <(for p in $parents; do git diff --no-renames --name-only "$p" "$c" -- "$dir/"; done | sort -u)
  done <<< "$commits"
  return "$bad"
}

default_base() {
  git merge-base HEAD origin/main 2>/dev/null || git merge-base HEAD main 2>/dev/null || git rev-list --max-parents=0 HEAD | tail -1
}

# 種類（render・shape）ごとに、同じ確かめを全部する
self_test_of() {
  local kind="$1" t out
  t="$(mktemp -d)"
  # 終わりまで回ったかは、出した言葉で見る（macOS の bash 3.2 は、決めていない変数で止まっても 0 を返すことがある）。`|| true` の中では
  # `set -e` が効かず、用意の失敗を見逃すので、外で切って中で入れる
  set +e
  out="$(
    set -e
    trap 'rm -rf "$t"' EXIT
    cd "$t"
    # 利用者の大域の設定（署名・フック）を受け継がない
    export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
    git init -q
    git config user.email t@example.invalid
    git config user.name t
    git config commit.gpgsign false
    mkdir -p "$dir" crates/sumie/src
    printf 'pub const RENDERER: &str = "sumie-render/0";\n' > crates/sumie/src/lib.rs
    printf '{"name":"a"}\n' > "$dir/$kind-v2.jsonl"
    printf '{"name":"o"}\n' > "$dir/$kind-v1.jsonl"
    printf '{"name":"x"}\n' > "$dir/$kind-v0.jsonl"
    git add . && git commit -qm base
    base="$(git rev-parse HEAD)"
    expect() {
      local want="$1" got=0
      shift
      check "$@" 2>/dev/null || got=$?
      if [[ "$got" != "$want" ]]; then
        echo "self-test（$kind）：$* の結果が $got（期待 $want）" >&2
        exit 1
      fi
    }
    # 追記はよい
    printf '{"name":"b"}\n' >> "$dir/$kind-v2.jsonl"
    expect 0 "$base" 2
    # 今の版の書き換え・末尾を切る
    printf '{"name":"A"}\n' > "$dir/$kind-v2.jsonl"
    expect 1 "$base" 2
    printf '{"name":' > "$dir/$kind-v2.jsonl"
    expect 1 "$base" 2
    git checkout -q -- "$dir/$kind-v2.jsonl"
    # 古い版への追記もだめ
    printf '{"name":"p"}\n' >> "$dir/$kind-v1.jsonl"
    expect 1 "$base" 2
    git checkout -q -- "$dir/$kind-v1.jsonl"
    # 消す・名前を変えるのはだめ
    git mv "$dir/$kind-v2.jsonl" "$dir/$kind-v3.jsonl"
    expect 1 "$base" 2
    git mv "$dir/$kind-v3.jsonl" "$dir/$kind-v2.jsonl"
    rm "$dir/$kind-v1.jsonl"
    expect 1 "$base" 2
    git checkout -q -- "$dir/$kind-v1.jsonl"
    # 基準がない
    expect 2 no-such-rev 2
    expect 0 "$base" 2
    # 今の版が 0 なら版 0 を書き換えてよく、1 以上なら版 0 も凍結（ADR-56 (3)）
    printf '{"name":"y"}\n' > "$dir/$kind-v0.jsonl"
    expect 0 "$base" 0
    expect 1 "$base" 1
    git checkout -q -- "$dir/$kind-v0.jsonl"
    # 履歴：追記のコミットは通り、書き換えのコミットと消すコミットを拾う
    printf '{"name":"b"}\n' >> "$dir/$kind-v2.jsonl"
    git commit -qam append
    history_check 2>/dev/null || { echo "self-test（$kind）：履歴の追記を誤って断った" >&2; exit 1; }
    # 大きな追記（管のたまりを越える大きさ）
    head -c 1000000 /dev/zero | tr '\0' x >> "$dir/$kind-v2.jsonl"
    git commit -qam big-append
    history_check 2>/dev/null || { echo "self-test（$kind）：履歴の大きな追記を誤って断った" >&2; exit 1; }
    git reset -q --hard HEAD~1
    # 合わせ：枝の側の古い中身を取って、足した行が消えるのを拾う（main の側で合わせても、枝の側で合わせても）
    local f="$dir/$kind-v2.jsonl" main side first
    main="$(git rev-parse HEAD)"
    git checkout -q --detach HEAD~1
    git commit -q --allow-empty -m side
    side="$(git rev-parse HEAD)"
    for first in "$main $side" "$side $main"; do
      git checkout -q --detach "${first% *}"
      git merge -q --no-ff --no-commit "${first#* }" >/dev/null 2>&1 || true
      git show "$side:$f" > "$f"
      git add "$f" && git commit -q --allow-empty -m merge-drop
      if history_check 2>/dev/null; then echo "self-test（$kind）：合わせで消えた行を見逃した" >&2; exit 1; fi
      # 行を残した合わせは通る
      git show "$main:$f" > "$f"
      git add "$f" && git commit -q --amend --allow-empty -m merge-keep
      history_check 2>/dev/null || { echo "self-test（$kind）：行を残した合わせを誤って断った" >&2; exit 1; }
    done
    # 両方の枝が追記したあとの合わせは、どちらの行が先でも通り、片方の行が欠けるか、間に挟めば断る
    git checkout -q --detach "$side"
    printf '{"name":"c"}\n' >> "$f"
    git commit -qam side-append
    side="$(git rev-parse HEAD)"
    local lines want
    for lines in "a b c:0" "a c b:0" "a b:1" "a c:1" "b a c:1" "a b x c:0" "a x b c:1"; do
      want="${lines#*:}"
      git checkout -q --detach "$side"
      git merge -q --no-ff --no-commit "$main" >/dev/null 2>&1 || true
      for first in ${lines%:*}; do printf '{"name":"%s"}\n' "$first"; done > "$f"
      git add "$f" && git commit -q --allow-empty -m merge-both
      local got=0
      history_check 2>/dev/null || got=$?
      if [[ "$got" != "$want" ]]; then echo "self-test（$kind）：両方の追記の合わせ（$lines）の結果が $got" >&2; exit 1; fi
    done
    git checkout -q --detach "$main"
    printf '{"name":"Z"}\n' > "$dir/$kind-v2.jsonl"
    git commit -qam rewrite
    if history_check 2>/dev/null; then echo "self-test（$kind）：履歴の書き換えを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    git rm -q "$dir/$kind-v1.jsonl"
    git commit -qm delete
    if history_check 2>/dev/null; then echo "self-test（$kind）：履歴の消すコミットを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    # 履歴：版 0 の間の版 0 の書き換えは通り、版を 1 に上げたあと（と上げるコミット）の書き換えを拾う
    printf '{"name":"w"}\n' > "$dir/$kind-v0.jsonl"
    git commit -qam v0-rewrite
    history_check 2>/dev/null || { echo "self-test（$kind）：版 0 の間の版 0 の書き換えを誤って断った" >&2; exit 1; }
    printf 'pub const RENDERER: &str = "sumie-render/1";\n' > crates/sumie/src/lib.rs
    printf '{"name":"v"}\n' > "$dir/$kind-v0.jsonl"
    git commit -qam bump-and-rewrite
    if history_check 2>/dev/null; then echo "self-test（$kind）：版を上げるコミットの版 0 の書き換えを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    printf 'pub const RENDERER: &str = "sumie-render/1";\n' > crates/sumie/src/lib.rs
    git commit -qam bump
    history_check 2>/dev/null || { echo "self-test（$kind）：版を上げるだけのコミットを誤って断った" >&2; exit 1; }
    printf '{"name":"u"}\n' > "$dir/$kind-v0.jsonl"
    git commit -qam frozen-rewrite
    if history_check 2>/dev/null; then echo "self-test（$kind）：凍結した版 0 の書き換えを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    # 履歴：版を上げたあとの、古い版への追記（版 0 も版 1 以上も）を拾う
    printf '{"name":"t"}\n' >> "$dir/$kind-v0.jsonl"
    git commit -qam frozen-append-v0
    if history_check 2>/dev/null; then echo "self-test（$kind）：凍結した版 0 への追記を見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    printf 'pub const RENDERER: &str = "sumie-render/2";\n' > crates/sumie/src/lib.rs
    git commit -qam bump2
    history_check 2>/dev/null || { echo "self-test（$kind）：版 2 に上げるだけのコミットを誤って断った" >&2; exit 1; }
    printf '{"name":"s"}\n' >> "$dir/$kind-v1.jsonl"
    git commit -qam old-append-v1
    if history_check 2>/dev/null; then echo "self-test（$kind）：古い版 1 への追記を見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    printf '{"name":"r"}\n' >> "$dir/$kind-v2.jsonl"
    git commit -qam current-append-v2
    history_check 2>/dev/null || { echo "self-test（$kind）：今の版 2 への追記を誤って断った" >&2; exit 1; }
    # 版を下げる・RENDERER の行が読めない・基準の版が今より大きい（ADR-62 (1)）
    printf 'pub const RENDERER: &str = "sumie-render/1";\n' > crates/sumie/src/lib.rs
    git commit -qam downgrade
    if history_check 2>/dev/null; then echo "self-test（$kind）：版を下げるコミットを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    # 合わせ：版 2 に上げる前から出た枝の側の lib.rs を取って、版が下がるのを拾う。凍結の前の版 0 を書き換えた枝は、凍結した側を取れば通る
    main="$(git rev-parse HEAD)"
    git checkout -q --detach "$(git log --format=%H --grep='^v0-rewrite$' -n 1)"
    printf '{"name":"q"}\n' > "$dir/$kind-v0.jsonl"
    git commit -qam v0-side
    side="$(git rev-parse HEAD)"
    git checkout -q --detach "$main"
    git merge -q --no-ff --no-commit "$side" >/dev/null 2>&1 || true
    git checkout -q "$main" -- "$dir/$kind-v0.jsonl" crates/sumie/src/lib.rs
    git add . && git commit -q --allow-empty -m merge-v0-keep
    history_check 2>/dev/null || { echo "self-test（$kind）：凍結した版 0 を残した合わせを誤って断った" >&2; exit 1; }
    git checkout -q "$side" -- "$dir/$kind-v0.jsonl"
    git add . && git commit -q --amend -m merge-v0-drop
    if history_check 2>/dev/null; then echo "self-test（$kind）：合わせでの凍結した版 0 の書き換えを見逃した" >&2; exit 1; fi
    git checkout -q "$main" -- "$dir/$kind-v0.jsonl"
    git checkout -q "$side" -- crates/sumie/src/lib.rs
    git add . && git commit -q --amend -m merge-downgrade
    if history_check 2>/dev/null; then echo "self-test（$kind）：合わせで版が下がるのを見逃した" >&2; exit 1; fi
    git checkout -q --detach "$main"
    printf 'pub const RENDERER: &str = "sumie-render/2"; // 注釈\n' > crates/sumie/src/lib.rs
    git commit -qam unreadable
    if history_check 2>/dev/null; then echo "self-test（$kind）：読めない RENDERER の行を見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    expect 1 HEAD 1
    echo "済"
  )"
  set -e
  if [[ "${out##*$'\n'}" != "済" ]]; then
    echo "self-test（$kind）：途中で止まった" >&2
    exit 1
  fi
}

self_test() {
  self_test_of render
  self_test_of shape
  echo "ゴールデンの追記の確かめ：自己試験が通った"
}

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
if [[ "${1:-}" == "--self-test" ]]; then
  self_test
  exit 0
fi
if [[ "$(git rev-parse --is-shallow-repository)" == "true" ]]; then
  echo "浅い clone では履歴と基準を比べられない（CI は fetch-depth: 0 にする）" >&2
  exit 2
fi
if [[ "${1:-}" == "--history" ]]; then
  status=0
  history_check || status=$?
  # コミットしていない変更は HEAD と比べる
  if [[ "$status" == 0 ]]; then
    check HEAD "$(current_version)" || status=$?
  fi
  [[ "$status" == 0 ]] && echo "ゴールデンは履歴のすべてのコミットで追記だけ（コミットしていない変更も）"
  exit "$status"
fi
strict=""
if [[ "${1:-}" == "--strict" ]]; then
  strict=1
  shift
fi
base="${1:-$(default_base)}"
cur="$(current_version)"
if [[ -z "$cur" ]]; then
  echo "crates/sumie/src/lib.rs の RENDERER から今の版を読めない" >&2
  exit 2
fi
if [[ -n "$strict" ]] && [[ "$(git rev-parse --verify --quiet "${base}^{commit}" || true)" == "$(git rev-parse HEAD)" ]]; then
  echo "基準 $base が HEAD と同じで、比べる相手がない（--strict）" >&2
  exit 2
fi
if [[ "$(git rev-parse --verify --quiet "${base}^{commit}" || true)" == "$(git rev-parse HEAD)" ]]; then
  echo "注意：基準が HEAD と同じなので、コミットしていない変更だけを見た（コミットした書き換えは --history で見る）" >&2
fi
status=0
check "$base" "$cur" || status=$?
if [[ "$status" == 0 ]]; then
  echo "ゴールデンは $base（$(git rev-parse --short "$base")）から追記だけ（今の版 $cur）"
fi
exit "$status"
