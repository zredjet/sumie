#!/usr/bin/env python3
"""scripts/heavy.py の試験。にせの機械の様子と、`sleep`・`echo` だけの軽い仕事で確かめる（cargo も本物の道具も流さない）。"""

import contextlib
import importlib.util
import io
import json
import os
import signal
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("heavy", os.path.join(HERE, "heavy.py"))
heavy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(heavy)
GOOD = {"clones": 1, "launches": 0, "fsevents": 47_000, "cpu": 1.0, "memory": 0.03, "swap": 0.0, "free": 3000}


class Fake(heavy.Machine):
    """にせの機械。seen は、見るたびに 1 つずつ使う様子（最後のものをくり返す）。"""

    def __init__(self, home, *seen, others=(), stop=False):
        self.root = self.main = home
        self.home = home + "/runs"
        self.log = self.home + "/log.jsonl"
        self.chrome = home
        self.seen = [{**GOOD, **s} if isinstance(s, dict) else s for s in seen or ({},)]
        self.busy = list(others)
        self.flag = stop

    def read(self):
        s = self.seen.pop(0) if len(self.seen) > 1 else self.seen[0]
        if isinstance(s, Exception):
            raise s
        return s

    def others(self):
        return self.busy.pop(0) if self.busy else []

    def stopped(self):
        return self.flag


count = bad = 0


def ok(name, good, more=""):
    global count, bad
    count += 1
    if not good:
        bad += 1
        print("違う：", name, more)


def do(machine, *commands, name="test", limit=20, log=True):
    """（終わりの状態, 出した文, 記録, 秒）。"""
    err, start = io.StringIO(), time.monotonic()
    with contextlib.redirect_stderr(err):
        code = heavy.work(machine, name, [(f"段{i + 1}", list(c), limit, ".") for i, c in enumerate(commands)])
    if not log:
        return code, err.getvalue(), None
    log = [json.loads(x) for x in open(machine.log)] if os.path.exists(machine.log) else []
    return code, err.getvalue(), log, time.monotonic() - start


def gone(pid):
    """組が 3 秒のうちに消えるか。"""
    for _ in range(60):
        if not subprocess.run(["/bin/ps", "-o", "pid=", "-p", str(pid)], capture_output=True, text=True).stdout.strip():
            return True
        time.sleep(0.05)
    return False


heavy.LOOK, heavy.GRACE = 0.2, 1
real_sleep = time.sleep
heavy.time = type("Time", (), {"sleep": staticmethod(lambda s: real_sleep(min(s, 0.3))), "monotonic": time.monotonic, "strftime": time.strftime, "time": time.time})


def inside():
    for name, seen, code, word in (
        [
            ("ふつう", {}, 0, "段1の終わりの状態 0"),
            ("写し 3 個は知らせるだけ", {"clones": 3}, 0, "注意：Chrome の写し"),
            ("写し 5 個", {"clones": 5}, 121, "始めない：Chrome の写し"),
            ("起動 3 回は知らせるだけ", {"launches": 3}, 0, "注意：今日の Chrome の起動"),
            ("起動 4 回", {"launches": 4}, 121, "始めない：今日の"),
            ("記録のファイル 59,999", {"fsevents": 59_999}, 0, "状態 0"),
            ("記録のファイル 60,000", {"fsevents": 60_000}, 0, "注意：変化の記録"),
            ("記録のファイル 80,000", {"fsevents": 80_000}, 121, "始めない：変化の記録"),
            ("CPU", {"cpu": 80.0}, 121, "fseventsd の CPU"),
            ("メモリ", {"memory": 1.0}, 121, "fseventsd のメモリ"),
            ("スワップ", {"swap": 16.0}, 121, "スワップ"),
            ("空き 1,001 GB", {"free": 1001}, 0, "状態 0"),
            ("空き 1,000 GB", {"free": 1000}, 0, "注意：空き容量"),
            ("空き 500 GB", {"free": 500}, 121, "空き容量"),
            ("様子が読めない", OSError("だめ"), 121, "読めない"),
        ]
    ):
        with tempfile.TemporaryDirectory() as t:
            got, text, log, _ = do(Fake(t, seen), ["/usr/bin/touch", t + "/ran"])
            ok(name, got == code and word in text and os.path.exists(t + "/ran") == (code == 0), f"{got}・{text}")
            ok(name + "・記録", len(log) == (2 if code == 0 else 0), log)

    with tempfile.TemporaryDirectory() as t:
        got, text, _, _ = do(Fake(t, stop=True), ["/usr/bin/touch", t + "/ran"])
        ok("止め札", got == 121 and "止め札" in text and not os.path.exists(t + "/ran"), text)
    with tempfile.TemporaryDirectory() as t:
        got, text, log, _ = do(Fake(t), ["/bin/sh", "-c", "exit 7"], ["/usr/bin/touch", t + "/ran"])
        ok("組み立てが失敗したら実行しない", got == 7 and not os.path.exists(t + "/ran") and log[1]["how"] == "段1の終わりの状態 7", text)
    with tempfile.TemporaryDirectory() as t:
        got, text, log, _ = do(Fake(t), ["/bin/sh", "-c", "kill -9 $$"])
        ok("仕事が信号で落ちたら 128＋番号", got == 137, got)
    with tempfile.TemporaryDirectory() as t:
        got, _, log, _ = do(Fake(t), ["/bin/sh", "-c", f'echo "$CARGO_BUILD_JOBS" > "{t}/a"; /bin/ps -o nice= -p $$ >> "{t}/a"; read x || echo 閉じている >> "{t}/a"; echo "版$RUSTUP_TOOLCHAIN$RUSTUP_AUTO_INSTALL" >> "{t}/a"'])
        ok("並びの数・優先度・標準の入力・版", open(t + "/a").read().split() == ["6", "10", "閉じている", "版0"], open(t + "/a").read())

    # 時間切れ：TERM で終わるもの・聞かないもの・子を残すもの
    for name, script, low, high in [
        ("時間切れ", "echo $$ > {t}/pid; sleep 60", 0.5, 1.6),
        ("時間切れ・TERM を聞かない", "trap '' TERM; echo $$ > {t}/pid; while :; do sleep 0.1; done", 1.4, 3.0),
        ("時間切れ・子がいる", "sh -c 'echo $$ > {t}/pid; sleep 60' & wait", 0.5, 1.6),
    ]:
        with tempfile.TemporaryDirectory() as t:
            got, text, log, took = do(Fake(t), ["/bin/sh", "-c", script.replace("{t}", t)], limit=0.5)
            ok(name, got == 124 and low <= took <= high and gone(open(t + "/pid").read().strip()) and "終わらない" in log[1]["how"], f"{got}・{took:.1f} 秒・{text}")
    with tempfile.TemporaryDirectory() as t:
        got, text, log, took = do(Fake(t), ["/bin/sh", "-c", f"sleep 60 & echo $! > {t}/pid"])
        ok("先に終わった仕事が残した子を止める", got == 0 and gone(open(t + "/pid").read().strip()), text)

    # 流している間に線を超えた
    with tempfile.TemporaryDirectory() as t:
        got, text, log, took = do(Fake(t, {}, {}, {"clones": 9}), ["/bin/sh", "-c", f"echo $$ > {t}/pid; sleep 60"], ["/usr/bin/touch", t + "/ran"])
        ok("流している間に写しが増えた", got == 125 and took < 3 and gone(open(t + "/pid").read().strip()) and not os.path.exists(t + "/ran"), f"{got}・{text}")
    with tempfile.TemporaryDirectory() as t:
        got, text, log, took = do(Fake(t, {}, OSError("だめ")), ["/bin/sleep", "60"])
        ok("流している間に様子が読めなくなった", got == 125 and took < 4 and len(log) == 1 and "次に始めるときに" in text, f"{got}・{text}・{log}")
        got, text, log, _ = do(Fake(t, {"fsevents": 49_500}), ["/usr/bin/true"])
        ok("終わりの記録がない仕事の増えを、次の回が数える", got == 121 and "2,500 個増やした" in text and log[-1]["grew"] == 2500, f"{text}・{log}")
        ok("ほかの仕事は流せる（終わりの記録なし）", do(Fake(t), ["/usr/bin/true"], name="fuzz a")[0] == 0)
    for day in (heavy.today(), "2026-01-01"):
        with tempfile.TemporaryDirectory() as t:
            m = Fake(t, {"fsevents": 49_500})
            os.makedirs(m.home)
            m.write(what="start", name="test", seen=GOOD)
            s = json.loads(open(m.log).read())
            open(m.log, "w").write(json.dumps({**s, "at": s["at"] - 7200, "day": day}) + "\n")
            got, text, log, _ = do(m, ["/usr/bin/true"])
            ok("時間がたっていれば、知らせるだけで流す", got == 0 and "2,500 個増えた" in text and log[1]["late"], f"{text}・{log}")
    with tempfile.TemporaryDirectory() as t:
        open(t + "/runs", "w").close()
        try:
            got = do(Fake(t), ["/usr/bin/true"])[0]
        except FileExistsError as e:
            got = e
        ok("記録の置き場が作れない", got == 121, got)
    with tempfile.TemporaryDirectory() as t:
        m = Fake(t)
        m.others = lambda: 1 / 0
        ok("ほかの組み立てを見られない", do(m, ["/usr/bin/true"])[0] == 121)
    # 見張り役
    with tempfile.TemporaryDirectory() as t:
        real, heavy.subprocess = subprocess, type("S", (), {**vars(subprocess), "run": staticmethod(lambda *a, **k: subprocess.CompletedProcess(a, 128))})
        got, text, _, _ = do(Fake(t), ["/usr/bin/touch", t + "/ran"])
        heavy.subprocess = real
        ok("見張り役が立たなければ始めない", got == 121 and not os.path.exists(t + "/ran"), f"{got}・{text}")
    with tempfile.TemporaryDirectory() as t:
        got, text, log, _ = do(Fake(t, {}, OSError("1 度だけ"), {}), ["/bin/sleep", "1"])
        ok("1 度だけの読み損ねでは止めない", got == 0 and len(log) == 2, f"{got}・{text}")
    with tempfile.TemporaryDirectory() as t:
        got, text, log, took = do(Fake(t, {}, {"fsevents": 49_100}), ["/bin/sleep", "60"])
        ok("流している間に記録のファイルが 2,000 個増えたら止める", got == 125 and took < 3 and "2,100 個増えた" in log[1]["how"], f"{got}・{text}")
    with tempfile.TemporaryDirectory() as t:
        got, text, _, _ = do(Fake(t, {}, {"cpu": 90}, {"cpu": 90}, {}), ["/bin/sleep", "1.5"])
        ok("CPU は 2 回までなら止めない", got == 0, f"{got}・{text}")
        got, text, _, took = do(Fake(t, {}, {"cpu": 90}), ["/bin/sleep", "60"])
        ok("CPU が 3 回続いたら止める", got == 125 and took < 4 and "次の仕事は始めない" in text, f"{got}・{text}")

    # 記録のファイルを増やした仕事
    with tempfile.TemporaryDirectory() as t:
        got, text, log, _ = do(Fake(t, {}, {"fsevents": 47_500}), ["/usr/bin/true"])
        ok("500 個増えたら知らせる", got == 0 and log[1]["grew"] == 500 and "今日はもう流さない" not in text and "500 個増えた" in text, text)
        ok("500 個なら次も流せる", do(Fake(t), ["/usr/bin/true"])[0] == 0)
        do(Fake(t, {}, {"fsevents": 49_000}), ["/usr/bin/true"], name="tool a")
        got, text, _, _ = do(Fake(t), ["/usr/bin/true"], name="tool a")
        ok("2,000 個増やした仕事はその日は流さない", got == 121 and "今日はもう流さない" in text, text)
        ok("ほかの仕事は流せる", do(Fake(t), ["/usr/bin/true"], name="tool b")[0] == 0)
        s = open(t + "/runs/log.jsonl").read().replace(heavy.today(), "2026-01-01")
        open(t + "/runs/log.jsonl", "w").write(s)
        ok("次の日は流せる", do(Fake(t), ["/usr/bin/true"], name="tool a")[0] == 0)
    with tempfile.TemporaryDirectory() as t:
        os.makedirs(t + "/runs")
        for tail in ('{"day": "20', "\0\0\0", "3", '{"day": "%s", "time"' % heavy.today()):
            open(t + "/runs/log.jsonl", "a").write(tail)
            got, text, _ = do(Fake(t), ["/usr/bin/true"], log=False)
            ok(f"切れた行があっても流せる：{tail!r}", got == 0 and ("壊れている" in text) == (heavy.today() in tail), text)
        ok("切れた行のあとの記録は残る", len(Fake(t).records()) == 8)

    # 順番待ち
    with tempfile.TemporaryDirectory() as t:
        got, text, _, took = do(Fake(t, others=[["cargo"], ["cargo", "rustc"], [], ["rustc"]]), ["/usr/bin/true"])
        ok("ほかの cargo が 3 回続けて見えなくなるまで待つ", got == 0 and "cargo・rustc が動いている" in text and 1.0 < took < 3, f"{took:.1f}・{text}")
    with tempfile.TemporaryDirectory() as t:
        keep, heavy.WAIT = heavy.WAIT, 1
        got, text, _, took = do(Fake(t, others=[["cargo"]] * 99), ["/usr/bin/true"])
        ok("待っても終わらなければ始めない", got == 121 and took < 3, text)
        heavy.WAIT = keep


# 別のプロセスから：2 本同時・途中で止められる・強制終了される
os.environ["RUSTUP_TOOLCHAIN"] = "1.0.0"  # 外から来た版は使わない
DRIVER = f"""
import importlib.util, signal, sys
sys.dont_write_bytecode = True
s = importlib.util.spec_from_file_location("t", {os.path.abspath(__file__)!r}); t = importlib.util.module_from_spec(s); s.loader.exec_module(t)
for n in (signal.SIGTERM, signal.SIGHUP): signal.signal(n, t.heavy.stop)
t.heavy.WAIT, t.heavy.SPARE = 20, 1
sys.exit(t.heavy.work(t.Fake(sys.argv[1]), "test", [("前", ["/usr/bin/true"], 5, "."), ("段", ["/bin/sh", "-c", sys.argv[2]], float(sys.argv[3]), ".")]))
"""


def start(t, script, limit=30):
    return subprocess.Popen([sys.executable, "-c", DRIVER, t, script, str(limit)], stderr=subprocess.PIPE, text=True)


def wait_file(path):
    for _ in range(200):
        if os.path.exists(path) and open(path).read().strip():
            return open(path).read().strip()
        time.sleep(0.05)
    raise SystemExit(f"{path} ができない")


def separate():
    with tempfile.TemporaryDirectory() as t:
        script = f"echo in >> {t}/a; sleep 0.7; echo out >> {t}/a"
        both = [start(t, script), start(t, script)]
        codes = [p.wait(30) for p in both]
        ok("2 本は重ならない", codes == [0, 0] and open(t + "/a").read().split() == ["in", "out"] * 2, f"{codes}・{open(t + '/a').read()!r}")
        for p in both:
            p.stderr.close()
    for name, number in [("TERM", signal.SIGTERM), ("HUP", signal.SIGHUP), ("INT", signal.SIGINT), ("KILL", signal.SIGKILL)]:
        with tempfile.TemporaryDirectory() as t:
            p = start(t, f"echo $$ > {t}/pid; sleep 60")
            pid = wait_file(t + "/pid")
            p.send_signal(number)
            code = p.wait(20)
            p.stderr.close()
            log = [json.loads(x) for x in open(t + "/runs/log.jsonl")]
            ok(f"{name} で止められたら仕事も止まる", code != 0 and gone(pid), code)
            ok(f"{name}・記録", len(log) == (1 if name == "KILL" else 2) and (name == "KILL" or log[1]["how"] == "段の途中で止められた"), log)
            ok(f"{name} のあと、次が流せる", do(Fake(t), ["/usr/bin/true"])[0] == 0)


    # 台本が固まっても、見張り役が時間で止める
    with tempfile.TemporaryDirectory() as t:
        p = start(t, f"echo $$ > {t}/pid; sleep 60", limit=1)
        pid = wait_file(t + "/pid")
        p.send_signal(signal.SIGSTOP)
        time.sleep(3)
        stat = subprocess.run(["/bin/ps", "-o", "stat=", "-p", pid], capture_output=True, text=True).stdout
        ok("固まったら、見張り役が止める", not stat.strip() or "Z" in stat, stat)
        p.send_signal(signal.SIGCONT)
        ok("固まったあと", p.wait(20) in (124, 137), p.returncode)
        p.stderr.close()
    # 子ごと強制終了される（Claude の Bash の道具の止め方）。TERM を聞かず、子を次々に起こす仕事でも残らない
    for name, script in [("TERM を聞かない", "trap '' TERM; while :; do sleep 0.2; done"), ("子を次々に起こす", "while :; do (sleep 0.05 &) ; done")]:
        with tempfile.TemporaryDirectory() as t:
            p = start(t, f"echo $$ > {t}/pid; {script}")
            pid = int(wait_file(t + "/pid"))
            for q in tree(p.pid):
                with contextlib.suppress(ProcessLookupError):
                    os.kill(q, signal.SIGKILL)
            p.wait(20)
            p.stderr.close()
            time.sleep(1)
            left = [x for x in subprocess.run(["/bin/ps", "-Axo", "pgid=,pid=,stat="], capture_output=True, text=True).stdout.splitlines() if x.split()[0] == str(pid) and "Z" not in x]
            ok(f"子ごと強制終了・{name}", not left, left)
            ok(f"子ごと強制終了・{name}・次が流せる", do(Fake(t), ["/usr/bin/true"])[0] == 0)


def tree(top):
    """top と、その子孫の番号。"""
    rows = [x.split() for x in subprocess.run(["/bin/ps", "-Axo", "pid=,ppid="], capture_output=True, text=True).stdout.splitlines()]
    out = [top]
    for p in out:
        out += [int(a) for a, b in rows if int(b) == p]
    return out


def whole():
    """にせのリポジトリと作業場所で、台本を丸ごと流す。中身は echo だけの lint。機械の様子は本物（読むだけ）。"""
    git = ["/usr/bin/git", "-c", "user.name=t", "-c", "user.email=t@example.invalid"]
    with tempfile.TemporaryDirectory() as t:
        a, w = t + "/a", t + "/w"
        os.makedirs(a + "/scripts")
        with open(os.path.join(HERE, "heavy.py")) as f, open(a + "/scripts/heavy.py", "w") as g:
            g.write(f.read().replace("sorted(names & {", "sorted(set() & {"))  # ほかのセッションの組み立てを待たない
        with open(a + "/scripts/clippy.sh", "w") as f:
            f.write('#!/bin/sh\necho "$PWD"\n')
        for f in ("heavy.py", "clippy.sh"):
            os.chmod(a + "/scripts/" + f, 0o755)
        for c in (["init", "-q", a], ["-C", a, "add", "-A"], ["-C", a, "commit", "-qm", "x"], ["-C", a, "worktree", "add", "-q", w]):
            subprocess.run(git + c, check=True, capture_output=True)

        def call(at, cwd, *args):
            p = subprocess.run([sys.executable, at + "/scripts/heavy.py", *args], cwd=cwd, capture_output=True, text=True)
            return p.returncode, p.stdout, p.stderr

        got = call(a, a, "lint")
        ok("丸ごと・本体", got[0] == 0 and got[1].strip() == os.path.realpath(a) and "終わりの状態 0" in got[2], got)
        got = call(w, w, "lint")
        ok("丸ごと・作業場所", got[0] == 0 and got[1].strip() == os.path.realpath(w), got)
        ok("記録は本体に 1 つ", len(open(a + "/local/runs/log.jsonl").readlines()) == 4 and not os.path.exists(w + "/local"))
        got = call(a, w, "lint")
        ok("ほかの作業場所の台本は断る", got[0] == 121 and "いまいるのは" in got[2], got)
        ok("リポジトリの外からは流せる", call(a, t, "lint")[0] == 0)
        got = call(a, a, "day")
        ok("day", got[0] == 0 and "重い仕事 3 本" in got[1] and "変化の記録" in got[1], got)
        got = call(a, a, "status")
        ok("status", got[0] in (0, 121) and got[1].count("\n") == 8, got)
        os.makedirs(a + "/local/chrome")
        open(a + "/local/chrome/STOP", "w").close()
        ok("止め札・丸ごと", call(a, a, "lint")[0] == 121 and call(a, a, "status")[0] == 121)
        ok("使い方の誤り・丸ごと", call(a, a)[0] == 1 and call(a, a, "status", "x")[0] == 1)


# 仕事の組み立て方
def steps(kind, *args):
    name, out = heavy.plan(kind, list(args), "/tmp/空")
    return name, [(" ".join(c), limit, cwd) for _, c, limit, cwd in out]


def plans():
    real, heavy.output = heavy.output, lambda *_: "/usr/libexec/x\n/a b/bin/cargo\nrustc\n/x/target/release/sumie-tools\ncargo-other\n"
    ok("ほかの組み立てを見つける", heavy.Machine.others(None) == ["cargo", "rustc", "sumie-tools"], heavy.Machine.others(None))
    heavy.output = real
    T = "cargo test --locked --release"
    ok("test", steps("test", "path::") == ("test", [(f"{T} --no-run -p sumie path::", 1800, "."), (f"{T} -p sumie path::", 60, ".")]), steps("test", "path::"))
    got = steps("test", "--release", "-p", "sumie-tools", "gate", "--", "--ignored", "-r")
    ok("test・-- のあと", got[1] == [(f"{T} --no-run -p sumie-tools gate", 1800, "."), (f"{T} -p sumie-tools gate -- --ignored -r", 60, ".")], got)
    ok("test・組み立てだけ", steps("test", "--no-run", "--locked")[1] == [(f"{T} --no-run -p sumie", 1800, ".")], steps("test", "--no-run"))
    got = steps("test", "--test", "golden")[1]
    ok("test・引数だけ", got[1][0] == f"{T} -p sumie --test golden", got)
    got = steps("tool", "compare-sumie", "--out", "x")
    ok("tool・照合", got[0] == "tool compare-sumie" and got[1][1] == ("cargo run --locked --release -q -p sumie-tools -- compare-sumie --out x", 300, "."), got)
    ok("tool・ほか", steps("tool", "values")[1][1][1] == 60)
    LOCKED = ("/bin/sh -c cargo metadata --locked --format-version 1 >/dev/null", 1800, "fuzz")
    got = steps("fuzz", "path", __file__)
    ok("fuzz・落ちた入力", got[1][2] == (f"cargo fuzz run path {os.path.abspath(__file__)}", 60, "fuzz"), got)
    got = steps("fuzz", "path", "-dict=dict/svg.dict")
    ok("fuzz", got == ("fuzz path", [LOCKED, ("cargo fuzz build path", 1800, "fuzz"), ("cargo fuzz run path /tmp/空 seeds/path -- -dict=dict/svg.dict -max_total_time=30 -rss_limit_mb=4096 -timeout=20 -fork=0 -jobs=0", 60, "fuzz")]), got)
    ok("lint・verify", steps("lint")[1][0][0] == "scripts/clippy.sh" and steps("verify")[1][0] == ("scripts/verify.sh", 1800, "."))
    for wrong in (["fuzz"], ["fuzz", "../x"], ["tool"], ["lint", "x"], ["verify", "x"], ["なに"]):
        try:
            steps(*wrong)
            ok(f"使い方の誤り：{wrong}", False)
        except SystemExit:
            ok("使い方の誤り", True)


if __name__ == "__main__":
    inside()
    separate()
    whole()
    plans()
    print(f"{count} 件・違い {bad}")
    sys.exit(1 if bad else 0)
