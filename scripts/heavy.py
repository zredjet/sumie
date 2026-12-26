#!/usr/bin/env python3
"""重い仕事（組み立て・テスト・照合・ファズ）の入り口。開発の機械（macOS）では、重い仕事を必ずここから流す（ADR-267）。

    scripts/heavy.py test <cargo test の引数>      変えた所の試験（-p がなければ sumie。release だけ）。実行は 60 秒まで
    scripts/heavy.py tool <sumie-tools の引数>     道具。実行は 60 秒まで（compare-sumie・bench は 5 分まで）
    scripts/heavy.py fuzz <対象> [libFuzzer の引数]  30 秒。空の使い捨てのフォルダと種で（落ちた入力のファイルを渡せば、それだけを流す）
    scripts/heavy.py lint                          scripts/clippy.sh
    scripts/heavy.py verify                        scripts/verify.sh（m0 に入れるときに 1 回だけ）
    scripts/heavy.py status                        機械の様子を見るだけ
    scripts/heavy.py day                           今日の仕事のまとめ

組み立てから始まると長くかかるので、Claude の Bash の道具からは裏（run_in_background）で流す。

2026-12 に、測りの道具が機械を起動しなくさせた。同じことを早く見つけるため、始める前・流している間・終わりに機械の様子を見る。
- 同時に 1 本だけ。ほかの仕事や、ここを通らない cargo が動いていれば待ち、10 分で諦める
- 止め札（local/chrome/STOP）があるか、「始めない」の線（LINES）を超えていれば始めない。流している間に超えたら止める。様子が読めないときも始めない
- 変化の記録のファイル（下の fsevents）を 1 回で大きく増やした仕事は、その場で止め、その日はもう流さない
- 組み立てと実行を分け、時間で止める。止めるのは自分で始めたものだけ。ここが強制終了されても・固まっても、見張り役が仕事を止める。
  組（プロセスのグループ）を抜けた子だけは止められないが、錠を持ったままなので、残っている間は次が始まらない
- いまいる作業場所のコードだけを流す（ほかの作業場所の heavy.py を呼ぶと断る）
- 前と後の様子を、本体のリポジトリの local/runs/log.jsonl に書く（作業場所から流しても同じ所）

線と上限は、引数でも環境変数でも変えられない。上げるのはユーザーの許しのあと。
終わりの状態：仕事のもの（信号で落ちたら 128＋番号）。ただし 121＝始めなかった・124＝時間切れ・125＝流している間に線を超えたので止めた。"""

import fcntl
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REFUSED, LATE, CROSSED = 121, 124, 125
BUILD = 30 * 60  # 組み立て・全チェックの上限（秒）。全チェックは、組み立てが済んでいれば 3 分ほど
RUN = {"test": 60, "tool": 60, "fuzz": 60}  # 実行の上限（秒）。ファズは 30 秒で自分で終わり、終わらなければ 60 秒で止める
LONG_TOOLS = {"compare-sumie": 300, "bench": 300}
WAIT, LOOK, GRACE = 10 * 60, 10, 1  # 順番を待つ・流している間に様子を見る間隔・終わってと頼んでから強制終了するまで（秒）
SPARE = 180  # ここが固まったとき、上限を何秒過ぎたら見張り役が止めるか
JOBS = "6"

GB = 1 << 30
# 名前：(見出し, 知らせる, 始めない, 書き方)。値がこれ以上なら当たる（空き容量だけは、これ以下）
LINES = {
    "clones": ("Chrome の写し（個）", 3, 5, "{:,.0f}"),
    "launches": ("今日の Chrome の起動（回）", 3, 4, "{:,.0f}"),
    "fsevents": ("変化の記録のファイル（個）", 60_000, 80_000, "{:,.0f}"),
    "cpu": ("fseventsd の CPU（%）", 50, 80, "{:.0f}"),  # ps の値は 1 分ほどの平均。流している間は、3 回続いたら止める
    "memory": ("fseventsd のメモリ（GB）", 0.5, 1, "{:.2f}"),
    "swap": ("スワップ（GB）", 4, 16, "{:.1f}"),
    "free": ("空き容量（GB）", 1000, 500, "{:,.0f}"),
}
GREW = (500, 2_000)  # 1 つの仕事で増えた記録のファイル：知らせる・その日は同じ仕事をしない


class Refuse(Exception):
    """始めない理由。"""


def say(text):
    print(f"heavy：{text}", file=sys.stderr, flush=True)


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, timeout=20, stdin=subprocess.DEVNULL).stdout


def today():
    return time.strftime("%Y-%m-%d")


class Machine:
    """機械の様子と、記録の置き場。"""

    def __init__(self, root=ROOT):
        self.root = root
        common = output("/usr/bin/git", "-C", root, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
        self.main = os.path.dirname(common)  # 作業場所（worktree）からでも、本体のリポジトリ
        self.home = os.path.join(self.main, "local/runs")
        self.log = os.path.join(self.home, "log.jsonl")
        self.chrome = os.path.join(self.main, "local/chrome")

    def look(self):
        """機械の様子。1 度だけの読み損ねでは騒がない。"""
        try:
            return self.read()
        except Exception:
            time.sleep(2)
            return self.read()

    def read(self):
        temp = output("/usr/bin/getconf", "DARWIN_USER_TEMP_DIR").strip().rstrip("/")
        clones = os.path.join(os.path.dirname(temp), "X")
        count = 0
        for name in os.listdir(clones) if os.path.isdir(clones) else []:
            try:
                count += len(os.listdir(os.path.join(clones, name))) if name.endswith(".code_sign_clone") else 0
            except FileNotFoundError:
                pass  # 見ている間に消えた
        ledger = os.path.join(self.chrome, "ledger.jsonl")  # crates/sumie-tools/src/launch.rs が書く
        try:
            lines = open(ledger, encoding="utf-8").read().splitlines() if os.path.exists(ledger) else []
            starts = [j for j in map(json.loads, lines) if j["what"] == "start" and j["day"] == today()]
        except (ValueError, KeyError) as e:
            raise ValueError(f"Chrome の起動の記録 {ledger} が壊れている：{e}") from e
        ps = [w.split(None, 2) for w in output("/bin/ps", "-Axo", "rss=,%cpu=,comm=").splitlines()]
        rss, cpu = next((float(r), float(c)) for r, c, name in ps if name.endswith("/fseventsd"))
        disk = os.statvfs("/System/Volumes/Data")
        swap = re.search(r"used = ([\d.]+)M", output("/usr/sbin/sysctl", "-n", "vm.swapusage"))
        return {
            "clones": count,
            "launches": len(starts),
            "fsevents": os.stat("/System/Volumes/Data/.fseventsd").st_size // 32,  # フォルダの大きさは、中のファイル 1 つで 32 バイト
            "cpu": cpu,
            "memory": round(rss * 1024 / GB, 3),
            "swap": round(float(swap[1]) / 1024, 2),
            "free": disk.f_bavail * disk.f_frsize // GB,
        }

    def stopped(self):
        return os.path.lexists(os.path.join(self.chrome, "STOP"))

    def others(self):
        """ここを通らずに動いている組み立て。"""
        names = {os.path.basename(n.strip()) for n in output("/bin/ps", "-Axo", "comm=").splitlines()}
        return sorted(names & {"cargo", "rustc", "rustdoc", "clippy-driver", "cargo-fuzz", "sumie-tools"})

    def records(self):
        """記録の全部。機械が落ちたときに切れた行は飛ばす。"""
        out = []
        if os.path.exists(self.log):
            for i, line in enumerate(open(self.log, encoding="utf-8", errors="replace"), 1):
                try:
                    out.append(dict(json.loads(line)))
                except (ValueError, TypeError):
                    if today() in line:
                        say(f"注意：記録の {i} 行目が壊れているので飛ばした（{self.log}）")
        return out

    def write(self, **more):
        line = json.dumps({"day": today(), "time": time.strftime("%H:%M:%S"), "at": int(time.time()), **more}, ensure_ascii=False)
        with open(self.log, "ab+") as f:
            if f.seek(0, os.SEEK_END) and (f.seek(-1, os.SEEK_END), f.read(1))[1] != b"\n":
                f.write(b"\n")  # 前の行が途中で切れている
            f.write(line.encode() + b"\n")


def level(name, value):
    """0＝よい・1＝知らせる・2＝始めない。"""
    _, warn, stop, _ = LINES[name]
    sign = -1 if stop < warn else 1
    return (sign * value >= sign * warn) + (sign * value >= sign * stop)


def crossed(seen, least=2):
    return [f"{LINES[k][0]}が {LINES[k][3].format(v)}（線は {LINES[k][least]:,}）" for k, v in seen.items() if level(k, v) >= least]


def check(machine, name):
    """始めてよいか。よければ、いまの様子。"""
    if machine.stopped():
        raise Refuse(f"止め札がある（{machine.chrome}/STOP）。外すのはユーザーだけ")
    try:
        seen = machine.look()
        records = machine.records()
        if records and records[-1]["what"] == "start":  # 錠が取れたので、もう終わっている。終わりを書く前に強制終了された
            last = records[-1]
            grew = seen["fsevents"] - last["seen"]["fsevents"]
            late = time.time() - last["at"] > BUILD * 2  # 時間がたっていれば、ほかの増えが混ざるので、流さない理由にしない
            machine.write(what="end", name=last["name"], how="終わりの記録がない（強制終了など）", seconds=[], grew=grew, seen=seen, late=late)
            if grew >= GREW[0]:
                say(f"注意：前の「{last['name']}」は途中で消え、変化の記録のファイルはそのあと {grew:,} 個増えた。ユーザーに伝える")
            records = machine.records()
        heavy = [r for r in records if r["what"] == "end" and r["day"] == today() and r["name"] == name and r["grew"] >= GREW[1] and not r.get("late")]
    except Exception as e:
        raise Refuse(f"機械の様子か記録を読めない（{type(e).__name__}：{e}）") from e
    bad = crossed(seen)
    if bad:
        raise Refuse("・".join(bad) + "。原因が分かるまで、重い仕事をしない。ユーザーに伝える")
    if heavy:
        raise Refuse(f"今日の「{name}」は、変化の記録のファイルを 1 回で {heavy[-1]['grew']:,} 個増やした。今日はもう流さない。ユーザーに伝える")
    for w in crossed(seen, 1):
        say(f"注意：{w}")
    return seen


def wait(machine, lock, limit):
    """順番を待つ。"""
    start, told, quiet = time.monotonic(), None, 3
    while True:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            who = machine.others()
            quiet = 0 if who else quiet + 1
            if quiet >= 3:  # 待たされたあとは、続けて 3 回見えなくなるまで待つ（組み立ての切れ目に入らない）
                return
            why = f"ほかの {'・'.join(who)} が動いている" if who else told
        except BlockingIOError:
            why, quiet = f"ほかの重い仕事が動いている（{machine.log} の終わりの行。それが end なら、組を抜けた子が残っている：`lsof {machine.home}/lock`）", 0
        if why != told:
            say(f"{why}。終わるのを待つ（{limit // 60} 分まで）")
            told = why
        if time.monotonic() - start > limit:
            raise Refuse(f"{limit // 60} 分待っても、{told}")
        time.sleep(min(LOOK, 2))  # 試験では LOOK を短くする


def run(machine, command, limit, lock, cwd, before):
    """命令を 1 つ、時間を決めて流す。（終わりの状態, 止めた理由）。錠は子にも渡すので、ここが落ちても、子が残る間は次が始まらない。"""
    env = {**os.environ, "CARGO_BUILD_JOBS": JOBS, "RUSTUP_AUTO_INSTALL": "0"}  # 版がなければ誤りにする（勝手にダウンロードしない）
    env.pop("RUSTUP_TOOLCHAIN", None)  # 版は rust-toolchain.toml で決める（ファズは別の版）
    env.pop("SUMIE_VERIFY_FULL", None)  # 全部を流す形は CI が見る
    alive, mine = os.pipe()
    child, left = None, False
    try:
        # 見張り役が立つまで待ってから仕事を始める。その前にここが落ちたら、入力が閉じて始まらない
        gate = ["/bin/sh", "-c", 'read -r _ && exec /usr/bin/nice -n 10 "$@" </dev/null', "sh", *command]
        child = subprocess.Popen(gate, cwd=cwd, env=env, stdin=subprocess.PIPE, start_new_session=True, pass_fds=(lock,))
        # 見張り役：ここが強制終了されると（管が閉じる）・固まると（時間が来る）、仕事を組ごと、いなくなるまで止める。
        # 1 行届けば何もせずに終わる。子ごとの強制終了に巻き込まれないように、間の bash を先に終わらせて親から切り離す
        watch = 'exec 9<&0; { read -r -t "$1" _ <&9 && exit; while kill -9 -- "-$0"; do sleep 0.1; done; } >/dev/null 2>&1 &'
        guard = ["/bin/bash", "-c", watch, str(child.pid), str(int(limit) + SPARE)]
        if subprocess.run(guard, stdin=alive, start_new_session=True).returncode:
            return REFUSED, "見張り役を立てられない"
        child.stdin.write(b"\n")
        child.stdin.close()
        start = looked = time.monotonic()
        busy = 0
        while child.poll() is None:
            now = time.monotonic()
            if now - start > limit:
                return LATE, f"{limit} 秒で終わらない"
            if now - looked > LOOK:
                looked = now
                try:
                    seen = machine.look()
                except Exception as e:
                    return CROSSED, f"機械の様子を読めない（{type(e).__name__}：{e}）"
                busy = busy + 1 if level("cpu", seen["cpu"]) == 2 else 0
                bad = crossed({k: v for k, v in seen.items() if k != "cpu" or busy >= 3})
                if seen["fsevents"] - before["fsevents"] >= GREW[1]:
                    bad.append(f"変化の記録のファイルが {seen['fsevents'] - before['fsevents']:,} 個増えた")
                if machine.stopped():
                    bad.append("止め札が置かれた")
                if bad:
                    return CROSSED, "・".join(bad)
            time.sleep(0.1)
        return child.returncode if child.returncode >= 0 else 128 - child.returncode, None
    finally:  # Ctrl-C・TERM のときも通る
        if child:
            left = end(child)
        if not left:  # 残っていれば、見張り役に止め続けさせる
            os.write(mine, b"\n")
        os.close(alive)
        os.close(mine)


def end(child):
    """仕事を組ごと止める。先に終わっていても、残った子を止める。止めきれなければ真。"""

    def send(number):
        child.poll()
        try:
            os.killpg(child.pid, number)
            return True
        except (ProcessLookupError, PermissionError):  # macOS は、もういない組に PermissionError を返すことがある
            return False

    start, left = time.monotonic(), send(signal.SIGTERM)
    while left and time.monotonic() - start < GRACE + 10:
        time.sleep(0.05)
        left = send(signal.SIGKILL if time.monotonic() - start > GRACE else 0)
    if left:
        say(f"注意：止めきれない（組 {child.pid}）。残っている間は、次の仕事も始まらない")
    return left


def plan(kind, args, scratch):
    """（仕事の名前, [(見出し, 命令, 上限の秒, 作業のフォルダ)]）。"""
    if kind == "test":
        k = args.index("--") if "--" in args else len(args)
        head = [a for a in args[:k] if a not in ("--release", "-r", "--locked", "--no-run")]  # こちらで付ける
        only = "--no-run" in args[:k]
        args, k = head + args[k:], len(head)
        if not any(re.match(r"-p|--(package|workspace|manifest-path)\b", a) for a in args[:k]):
            args, k = ["-p", "sumie", *args], k + 2
        base = ["cargo", "test", "--locked", "--release"]
        steps = [("組み立て", [*base, "--no-run", *args[:k]], BUILD, "."), ("試験", [*base, *args], RUN[kind], ".")]
        return "test", steps[:1] if only else steps
    if kind == "tool" and args:
        base = ["--locked", "--release", "-q", "-p", "sumie-tools"]
        steps = [("組み立て", ["cargo", "build", *base], BUILD, ".")]
        return f"tool {args[0]}", steps + [(args[0], ["cargo", "run", *base, "--", *args], LONG_TOOLS.get(args[0], RUN[kind]), ".")]
    if kind == "fuzz" and args and re.fullmatch(r"\w+", args[0]):
        check = "cargo metadata --locked --format-version 1 >/dev/null"  # cargo fuzz には --locked がない
        steps = [("fuzz/Cargo.lock", ["/bin/sh", "-c", check], BUILD, "fuzz"), ("組み立て", ["cargo", "fuzz", "build", args[0]], BUILD, "fuzz")]
        if args[1:] and os.path.isfile(args[1]):
            return f"fuzz {args[0]}", steps + [("流し直し", ["cargo", "fuzz", "run", args[0], os.path.abspath(args[1])], RUN[kind], "fuzz")]
        flags = ["-max_total_time=30", "-rss_limit_mb=4096", "-timeout=20", "-fork=0", "-jobs=0"]  # 後に書いたものが勝つ
        command = ["cargo", "fuzz", "run", args[0], scratch, f"seeds/{args[0]}", "--", *args[1:], *flags]
        return f"fuzz {args[0]}", steps + [("ファズ", command, RUN[kind], "fuzz")]
    if kind == "lint" and not args:
        return kind, [("lint", ["scripts/clippy.sh"], BUILD, ".")]
    if kind == "verify" and not args:
        return kind, [("全チェック", ["scripts/verify.sh"], BUILD, ".")]
    raise SystemExit(__doc__)


def work(machine, name, steps):
    """仕事を 1 つ、前と後の様子を記録して流す。"""
    try:
        os.makedirs(machine.home, exist_ok=True)
        lock = open(os.path.join(machine.home, "lock"), "a", encoding="utf-8")
    except OSError as e:
        say(f"始めない：記録の置き場を作れない（{e}）")
        return REFUSED
    with lock:
        try:
            wait(machine, lock.fileno(), WAIT)
            before = check(machine, name)
            machine.write(what="start", name=name, seen=before)
        except Refuse as e:
            say(f"始めない：{e}")
            return REFUSED
        except Exception as e:
            say(f"始めない：{type(e).__name__}：{e}")
            return REFUSED
        code, how, spent = 1, "", []
        try:
            for title, command, limit, cwd in steps:
                say(f"{title}（{limit} 秒まで）：{' '.join(command)}")
                start, how = time.monotonic(), f"{title}の途中で止められた"
                try:
                    code, why = run(machine, command, limit, lock.fileno(), os.path.join(machine.root, cwd), before)
                finally:
                    spent.append(round(time.monotonic() - start))
                how = f"{title}を止めた：{why}" if why else f"{title}の終わりの状態 {code}"
                if code:
                    break
        finally:
            try:
                after = machine.look()
            except Exception as e:
                say(f"注意：終わりの様子を読めない（{type(e).__name__}：{e}）。次に始めるときに、始めの様子と比べて記録する")
                after = None
            else:
                grew = after["fsevents"] - before["fsevents"]
                machine.write(what="end", name=name, how=how, seconds=spent, grew=grew, seen=after)
        say(f"{how}（{'＋'.join(map(str, spent))} 秒）")
        if after:
            if grew >= GREW[0]:
                more = "この仕事は、今日はもう流さない" if grew >= GREW[1] else f"{GREW[1]:,} 個なら、その日はもう流さない"
                say(f"注意：変化の記録のファイルが {grew:,} 個増えた。{more}。ユーザーに伝える")
            for w in crossed(after):
                say(f"注意：{w}。次の仕事は始めない。ユーザーに伝える")
            for w in crossed({k: v for k, v in after.items() if level(k, v) == 1}, 1):
                say(f"注意：{w}")
        return code


def status(machine):
    seen = machine.look()
    for k, v in seen.items():
        title, warn, stop, form = LINES[k]
        print(f"{('よい　', '注意　', '超えた')[level(k, v)]} {title}：{form.format(v)}（知らせる {warn:,}・始めない {stop:,}）")
    print("止め札：" + ("ある。重い仕事は始めない" if machine.stopped() else "ない"))
    return REFUSED if crossed(seen) or machine.stopped() else 0


def day(machine):
    """1 日の終わりの報告に貼る形。"""
    records = [r for r in machine.records() if r["day"] == today()]
    ends = [r for r in records if r["what"] == "end"]
    seen = [r["seen"] for r in records]
    print(f"{today()}：重い仕事 {len(ends)} 本・合わせて {sum(sum(r['seconds']) for r in ends) / 60:.0f} 分")
    for r in ends:
        print(f"  {r['time']} {r['name']}：{r['how']}・{'＋'.join(map(str, r['seconds']))} 秒・記録のファイル {r['grew']:+,} 個")
    for k in LINES if seen else []:
        form = LINES[k][3]
        print(f"  {LINES[k][0]}：{form.format(seen[0][k])} → {form.format(seen[-1][k])}")
    return 0


def stop(number, _):
    """止められたときも、仕事を止めて記録を書いてから終わる。"""
    signal.signal(number, signal.SIG_IGN)
    sys.exit(128 + number)


def main(argv):
    if not argv:
        raise SystemExit(__doc__)
    if sys.platform != "darwin":
        raise SystemExit("heavy：この台本は開発の機械（macOS）だけのもの。CI では cargo をじかに流す")
    try:
        machine = Machine()
    except Exception as e:
        say(f"始めない：リポジトリを読めない（{type(e).__name__}：{e}）")
        return REFUSED
    if argv[0] in ("status", "day") and not argv[1:]:
        return {"status": status, "day": day}[argv[0]](machine)
    here = subprocess.run(["/usr/bin/git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip()
    if here and not os.path.samefile(here, ROOT):
        say(f"始めない：流すのは {ROOT} のコードだが、いまいるのは {here}。いまいる作業場所の scripts/heavy.py を使う")
        return REFUSED
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    with tempfile.TemporaryDirectory(prefix="sumie-fuzz-") as scratch:
        return work(machine, *plan(argv[0], argv[1:], scratch))


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except KeyboardInterrupt:
        sys.exit(130)
