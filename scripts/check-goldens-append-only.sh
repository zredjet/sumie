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
# macOS の bash 3.2 は、UTF-8 のロケールだと、`$f（` の全角の字の頭を変数の名前に入れて止まる
export LC_ALL=C

dir="crates/sumie/goldens"

# 今の版の数（RENDERER の "sumie-render/<N>"）。RENDERER の出る行（行の注釈は除く）がちょうど 1 つで、決めた形のときだけ出す。ブロック注釈の中の
# 偽の行や、2 つ目の行で、版を読み違えない。読んだ版が本当の版かは、tests/golden_shape.rs が照らす
version_of() {
  awk '
    /RENDERER/ && !/^[ \t]*\/\// { n++; row = $0 }
    END {
      if (n == 1 && row ~ /^pub const RENDERER: &str = "sumie-render\/(0|[1-9][0-9]*)";$/) {
        gsub(/[^0-9]/, "", row)
        print row
      }
    }'
}

# versioned <ファイルの名前>：版のファイルか。0 は版のファイル、1 はほか、2 は版のファイルらしいのに決めた形でない（`shape-v08.jsonl` など）
versioned() {
  [[ "$1" =~ ^(render|shape)-v(0|[1-9][0-9]*)\.jsonl$ ]] && return 0
  [[ "$1" == render-v* || "$1" == shape-v* ]] && return 2
  return 1
}

# holds <c> <f>：コミット <c> にファイル <f> があるか。0 はある、1 はない、2 は読めない（物の欠けた clone。「ない」と読まない）
holds() {
  local row
  row="$(git ls-tree --name-only "$1" "$2")" || return 2
  [[ -n "$row" ]]
}

current_version() {
  version_of < crates/sumie/src/lib.rs
}

# コミット <c> の版の数。lib.rs がないか RENDERER を持たないコミット（版を決める前）は 0、RENDERER を持つのに決めた
# 形で読めないコミットは ERR（黙って 0 にしない。ADR-62 (1)）。
version_at() {
  local text v
  # lib.rs がないのと、あるのに読めない（物の欠けた clone）のを分ける
  if [[ -z "$(git ls-tree --name-only "$1" crates/sumie/src/lib.rs)" ]]; then
    echo 0
    return
  fi
  if ! text="$(git show "$1:crates/sumie/src/lib.rs" 2>/dev/null)"; then
    echo ERR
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

# names_version <c>：コミット <c> の lib.rs に RENDERER の字があるか
names_version() {
  local text
  text="$(git show "$1:crates/sumie/src/lib.rs" 2>/dev/null)" && grep -q "RENDERER" <<< "$text"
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
      # 定数を別のファイルへ移す（`pub use version::*;`）と、版 0 に見えてしまう
      if [[ "$vc" == 0 ]] && names_version "$p" && ! names_version "$c"; then
        echo "$(git rev-parse --short "$c") で RENDERER の行が lib.rs から消えた（決めた形で書く）" >&2
        bad=1
      fi
      if (( vc < vp )); then
        echo "$(git rev-parse --short "$c") で版を下げた（$vp → $vc。版は下げない。ADR-62 (1)）" >&2
        bad=1
      fi
    done < <(parents_of "$c")
  done <<< "$commits"
  return "$bad"
}

# starts_with <n> <今> <前>：今の頭の n バイトが、前（n バイト）と同じか（macOS の head は 0 バイトを断る）
starts_with() {
  [[ "$1" == 0 ]] || head -c "$1" "$2" | cmp -s - "$3"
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
  local bad=0 f name v old n bv got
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
    got=0
    versioned "$name" || got=$?
    if [[ "$got" == 2 ]]; then
      echo "版のファイルの名前の形でない：$f" >&2
      bad=1
    fi
    [[ "$got" == 0 ]] || continue
    v="${name#*-v}"
    v="${v%.jsonl}"
    [[ "$v" == 0 && "$cur" == 0 ]] && continue
    # 名前は、一覧の中の字のまま比べる（macOS のファイルの仕組みは、大文字と小文字を分けない）
    if [[ ! -f "$f" || -L "$f" || -L "$dir" ]] || ! grep -qxF "$name" <<< "$(ls "$dir")"; then
      echo "消えた：$f（凍結した版のゴールデンは消さない・名前を変えない・リンクにしない）" >&2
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
      if ! starts_with "$n" "$f" "$old"; then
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
#   - 今の版とそれより新しい版：どれか 1 つの親の追記で、ほかの親の行も全部残す（両方の枝が追記したあとの合わせ）。ほかの親の頭になっている親
#     （追記する前から出た枝）への追記は数えない（ほかの親の行の間に挟めてしまう）
#   - 古い版：今の版と同じ版の親と、まったく同じ。ほかの親の行も消さない（枝だけが古い版に追記していたら、どう合わせても
#     通らない。枝を rebase して、新しい版のファイルに足す。枝が版を上げたあとで、main が古い版に追記したときも同じ）
#   - 版 0 は、その親とこのコミットの両方で今の版が 0（凍結の前）なら見ない
# 親が 1 つなら、今の版は追記だけ、古い版は同じ、という決まりになる。
history_of() {
  local c="$1" vc="$2" f="$3" p q vp vn n m bad=0 got seen=0 kept=0 inner old new other short
  shift 3
  short="$(git rev-parse --short "$c")"
  vn="${f##*-v}"
  vn="${vn%.jsonl}"
  old="$(mktemp)"
  new="$(mktemp)"
  other="$(mktemp)"
  got=0
  holds "$c" "$f" || got=$?
  case "$got" in
    0) git show "$c:$f" > "$new" || bad=2 ;;
    1) rm -f "$new" ;;
    *) bad=2 ;;
  esac
  for p in "$@"; do
    [[ "$bad" == 0 ]] || break
    got=0
    holds "$p" "$f" || got=$?
    [[ "$got" == 1 ]] && continue
    [[ "$got" == 0 ]] || { bad=2; break; }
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
      if starts_with "$n" "$new" "$old"; then
        inner=0
        for q in "$@"; do
          git show "$q:$f" > "$other" 2>/dev/null || continue
          m="$(wc -c < "$other" | tr -d ' ')"
          if (( m > n )) && starts_with "$n" "$other" "$old"; then inner=1; fi
        done
        [[ "$inner" == 1 ]] || kept=1
      elif ! keeps_lines "$old" "$new"; then
        echo "$short で書き換えた：$f" >&2
        bad=1
      fi
    fi
  done
  rm -f "$old" "$new" "$other"
  if [[ "$bad" == 0 && "$seen" == 1 && "$kept" == 0 ]]; then
    echo "$short で書き換えた（どの親の追記でもない）：$f" >&2
    bad=1
  fi
  return "$bad"
}

# history：版のファイルに触れたすべてのコミットと、すべての合わせのコミットを、すべての親と比べる（[history_of]）。
history_check() {
  local bad=0 got=0 c p f vc parents commits files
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
    files="$(for p in $parents; do git diff --no-renames --name-only "$p" "$c" -- "$dir/" || exit 2; done | sort -u)" || return 2
    while IFS= read -r f; do
      [[ -z "$f" ]] && continue
      got=0
      versioned "${f##*/}" || got=$?
      if [[ "$got" == 2 ]]; then
        echo "$(git rev-parse --short "$c") に、版のファイルの名前の形でないもの：$f" >&2
        bad=1
      fi
      [[ "$got" == 0 ]] || continue
      # 親の並びは、空白で分ける（コミットの番号だけ）
      # shellcheck disable=SC2086
      history_of "$c" "$vc" "$f" $parents || got=$?
      [[ "$got" == 2 ]] && return 2
      [[ "$got" == 0 ]] || bad=1
    done <<< "$files"
  done <<< "$commits"
  return "$bad"
}

default_base() {
  git merge-base HEAD origin/main 2>/dev/null || git merge-base HEAD main 2>/dev/null || git rev-list --max-parents=0 HEAD | tail -1
}

# 種類（render・shape）ごとに、同じ確かめを全部する
self_test_of() {
  local kind="$1" t out name text
  t="$(mktemp -d)"
  # 終わりまで回ったかは、出した言葉で見る（macOS の bash 3.2 は、決めていない変数で止まっても 0 を返すことがある）。`|| true` の中では
  # `set -e` が効かず、用意の失敗を見逃すので、外で切って中で入れる
  set +e
  out="$(
    set -e
    trap 'rm -rf "$t"' EXIT
    cd "$t"
    # 利用者の大域の設定（署名・フック）と、フックの中から呼ばれたときの GIT_DIR など（本物の置き場を書き換えてしまう）を受け継がない
    # shellcheck disable=SC2046
    unset $(git rev-parse --local-env-vars)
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
    # 中身の同じリンクに替えるのも、大文字と小文字だけの名前替えもだめ
    mv "$dir/$kind-v1.jsonl" "$t/moved" && ln -s "$t/moved" "$dir/$kind-v1.jsonl"
    expect 1 "$base" 2
    rm "$dir/$kind-v1.jsonl" && mv "$t/moved" "$dir/$kind-V1.jsonl"
    expect 1 "$base" 2
    rm "$dir/$kind-V1.jsonl"
    git checkout -q -- "$dir/$kind-v1.jsonl"
    # 基準がない
    expect 2 no-such-rev 2
    expect 0 "$base" 2
    # 今の版が 0 なら版 0 を書き換えてよく、1 以上なら版 0 も凍結（ADR-56 (3)）
    printf '{"name":"y"}\n' > "$dir/$kind-v0.jsonl"
    expect 0 "$base" 0
    expect 1 "$base" 1
    git checkout -q -- "$dir/$kind-v0.jsonl"
    # 版のファイルの名前の形でないもの（数の頭の 0、算術の式）は、基準つきでも履歴でも誤り。空のファイルへの追記はよい
    for name in "$kind-v08.jsonl" "$kind-v1+BASH_VERSINFO[\$(touch ran)0].jsonl"; do
      printf '{"name":"a"}\n' > "$dir/$name"
      git add . && git commit -qm bad-name
      expect 1 HEAD 2
      if history_check 2>/dev/null; then echo "self-test（$kind）：名前の形でないファイルを見逃した" >&2; exit 1; fi
      [[ ! -e ran ]] || { echo "self-test（$kind）：ファイルの名前の中の命令が動いた" >&2; exit 1; }
      git reset -q --hard HEAD~1
    done
    : > "$dir/$kind-v3.jsonl"
    git add . && git commit -qm empty
    printf '{"name":"a"}\n' > "$dir/$kind-v3.jsonl"
    expect 0 HEAD 2
    git commit -qam empty-append
    history_check 2>/dev/null || { echo "self-test（$kind）：空のファイルへの追記を誤って断った" >&2; exit 1; }
    git reset -q --hard HEAD~2
    # 履歴：名前を変えるコミット（git の名前替えの見つけ方に隠れない）と、版 0 のまま RENDERER の行が読めなくなるコミットを拾う
    git mv "$dir/$kind-v2.jsonl" "$dir/$kind-v3.jsonl"
    git commit -qm rename
    if history_check 2>/dev/null; then echo "self-test（$kind）：名前を変えるコミットを見逃した" >&2; exit 1; fi
    git reset -q --hard HEAD~1
    for text in '/*\npub const RENDERER: &str = "sumie-render/0";\n*/\npub const RENDERER : &str = "sumie-render/1";\n' \
      '/*\npub const RENDERER: &str = "sumie-render/0";\n*/\npub const RENDERER: &str = "sumie-render/0";\n' \
      '/*\npub const RENDERER: &str = "sumie-render/0";\n*/\npub const RENDERER: &str = "sumie-render/1"; // 注釈\n' \
      'pub const RENDERER: &str = "sumie-render/01";\n' 'pub use version::RENDERER;\n' 'pub use version::*;\n'; do
      # shellcheck disable=SC2059
      printf "$text" > crates/sumie/src/lib.rs
      [[ -z "$(current_version)" ]] || { echo "self-test（$kind）：決めた形でない RENDERER を読んだ" >&2; exit 1; }
      git commit -qam unreadable-v0
      if history_check 2>/dev/null; then echo "self-test（$kind）：版 0 のまま読めない RENDERER の行を見逃した" >&2; exit 1; fi
      git reset -q --hard HEAD~1
    done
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
    # 枝が追記の前から出ただけなら、main の行の後ろへの追記だけが通る（間に挟めない）
    local lines want got
    for lines in "a b x:0" "a x b:1" "x a b:1"; do
      want="${lines#*:}"
      git checkout -q --detach "$main"
      git merge -q --no-ff --no-commit "$side" >/dev/null 2>&1 || true
      for first in ${lines%:*}; do printf '{"name":"%s"}\n' "$first"; done > "$f"
      git add "$f" && git commit -q --allow-empty -m merge-insert
      got=0
      history_check 2>/dev/null || got=$?
      if [[ "$got" != "$want" ]]; then echo "self-test（$kind）：追記の前からの枝の合わせ（$lines）の結果が $got" >&2; exit 1; fi
    done
    # 両方の枝が追記したあとの合わせは、どちらの行が先でも通り、片方の行が欠けるか、間に挟めば断る
    git checkout -q --detach "$side"
    printf '{"name":"c"}\n' >> "$f"
    git commit -qam side-append
    side="$(git rev-parse HEAD)"
    for lines in "a b c:0" "a c b:0" "a b:1" "a c:1" "b a c:1" "a b x c:0" "a x b c:1"; do
      want="${lines#*:}"
      git checkout -q --detach "$side"
      git merge -q --no-ff --no-commit "$main" >/dev/null 2>&1 || true
      for first in ${lines%:*}; do printf '{"name":"%s"}\n' "$first"; done > "$f"
      git add "$f" && git commit -q --allow-empty -m merge-both
      got=0
      history_check 2>/dev/null || got=$?
      if [[ "$got" != "$want" ]]; then echo "self-test（$kind）：両方の追記の合わせ（$lines）の結果が $got" >&2; exit 1; fi
    done
    git checkout -q --detach "$main"
    printf '{"name":"Z"}\n' > "$dir/$kind-v2.jsonl"
    git commit -qam rewrite
    if history_check 2>/dev/null; then echo "self-test（$kind）：履歴の書き換えを見逃した" >&2; exit 1; fi
    # 親の中身の物が欠けていたら、「親にはない」と読まずに 2 で断る
    local lost
    lost="$(git rev-parse "HEAD~1:$f")"
    lost=".git/objects/${lost:0:2}/${lost:2}"
    mv "$lost" "$lost.away"
    got=0
    history_check 2>/dev/null || got=$?
    mv "$lost.away" "$lost"
    if [[ "$got" != 2 ]]; then echo "self-test（$kind）：親の物が欠けた履歴の結果が $got" >&2; exit 1; fi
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
    # 合わせ：枝だけが古い版 1 に追記していたら、枝の行を残しても（今の版の親と違う）、捨てても（枝の行が消える）断る
    git checkout -q --detach "$(git log --format=%H --grep='^bump$' -n 1 "$main")"
    printf '{"name":"p"}\n' >> "$dir/$kind-v1.jsonl"
    git commit -qam v1-side
    side="$(git rev-parse HEAD)"
    history_check 2>/dev/null || { echo "self-test（$kind）：版 1 の枝での版 1 への追記を誤って断った" >&2; exit 1; }
    for first in "$side" "$main"; do
      git checkout -q --detach "$main"
      git merge -q --no-ff --no-commit "$side" >/dev/null 2>&1 || true
      git checkout -q "$first" -- "$dir/$kind-v1.jsonl"
      git checkout -q "$main" -- crates/sumie/src/lib.rs "$dir/$kind-v2.jsonl"
      git add . && git commit -q --allow-empty -m merge-v1
      if history_check 2>/dev/null; then echo "self-test（$kind）：枝だけが古い版に追記した合わせを見逃した" >&2; exit 1; fi
    done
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

# 知らない引数は、飛ばさずに断る
self_test_args() {
  local args got
  for args in "HEAD --strict" "--history HEAD" "--self-test render"; do
    got=0
    # shellcheck disable=SC2086
    "$BASH" "$self" $args >/dev/null 2>&1 || got=$?
    [[ "$got" == 2 ]] || { echo "self-test：引数 $args の結果が $got（期待 2）" >&2; exit 1; }
  done
}

self_test() {
  self_test_args
  self_test_of render
  self_test_of shape
  echo "ゴールデンの追記の確かめ：自己試験が通った"
}

# 余った引数を黙って飛ばさない（`HEAD --strict` の --strict が効いたように見える）
no_more() {
  [[ "$#" == 0 ]] || { echo "分からない引数：$*" >&2; exit 2; }
}

root="$(cd "$(dirname "$0")/.." && pwd)"
self="$root/scripts/${0##*/}"
cd "$root"
if [[ "${1:-}" == "--self-test" ]]; then
  no_more "${@:2}"
  self_test
  exit 0
fi
if [[ "$(git rev-parse --is-shallow-repository)" == "true" ]]; then
  echo "浅い clone では履歴と基準を比べられない（CI は fetch-depth: 0 にする）" >&2
  exit 2
fi
if [[ "${1:-}" == "--history" ]]; then
  no_more "${@:2}"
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
no_more "${@:2}"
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
