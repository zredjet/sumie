//! Chrome の起動の歯止め。Chrome を起こす口はここの [`Guard::launch`] だけ。
//!
//! 2026-12 に、測りの道具が Chrome を 1 文書ごとに起こして強制終了し、macOS に Chrome の写し（`code_sign_clone`）が約 47,000 個
//! たまって、機械が起動しなくなった。起こす前と後に次を見て、迷ったら起こさない：
//!
//! - 1 日（日本時間）の起動は [`DAILY_LIMIT`] 回まで。起こす **前** に記録するので、失敗・時間切れ・道具が落ちたときも 1 回と数える
//! - 同時に 1 つ
//! - 写しが、ふだんの Chrome の分も合わせて [`MAX_CLONES`] 個以上あれば起こさない
//! - 起こす前になかった写しが残ったら「止め札」（[`STOP`]）を置く（ふだんの Chrome の写しは除く）
//! - 止め札があれば起こさない。外すのは人だけ（道具は外さない・写しも消さない）
//! - 記録が読めない・書けない・日付が合わないときは起こさない
//!
//! 上限と置き場は、引数でも環境変数でも変えられない。

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::json::{Json, quote};

/// 1 日に起こしてよい回数。検証用の Chrome が写しを残さないことを確かめるまでは 0。上げるのはユーザーの許しのあと（3 が限り）。
pub const DAILY_LIMIT: usize = 0;
const _: () = assert!(DAILY_LIMIT < 4);

/// 写しがこの数以上あれば起こさない（ふだんは、開いている Chrome の 1 個だけ）。
const MAX_CLONES: usize = 5;

/// ふだんの Chrome の写しのフォルダ（小文字にしたもの）。
const EVERYDAY: &str = "com.google.chrome.code_sign_clone/";

/// 本体のリポジトリの `local/chrome` の中の名前：起動の記録・1 つずつにする錠・止め札。
const LEDGER: &str = "ledger.jsonl";
const LOCK: &str = "launch.lock";
const STOP: &str = "STOP";

/// Chrome を起こす sh の台本。標準の入力は「道具が生きている印」で、閉じたら（道具が落ちた・止められたときも）、Chrome が自分で
/// 終わるのを `$1` × 0.1 秒だけ待ち、だめなら「終わって」と TERM で頼み、その半分だけ待って、子ごと強制終了する。見張りは 2 人で、
/// 時間を数える方が途中で死んでも（機械が詰まって `sleep` を起こせないときなど）、管が閉じるので、もう 1 人が強制終了する。台本は自分の組で動くので、道具の組への信号（Ctrl-C・端末が
/// 閉じた・`timeout`）は、見張りが立つ前でも台本に届かない。止めるのは組ごと（`-$$`。前に `--` を置くと dash で効かない）。macOS
/// では、組を止める瞬間に起こしかけの子を取りこぼすことがあるので、見張りは Chrome を起こし終えてから起こす（見張りを起こせ
/// なければ、`trap` が組を止める）。Chrome の子は取りこぼしても、親がいなくなると自分で終わる。
/// `$0` は DOM の口の管（`to`・`from`）のあるフォルダで、空なら管をつながない。`$2` からは Chrome とその引数。
const SCRIPT: &str = r#"exec 9<&0 </dev/null
g=$1; shift
trap 'kill -9 "-$$"' EXIT
if [ -n "$0" ]; then "$@" 9<&- 3<"$0/to" 4>"$0/from" & else "$@" 9<&- & fi
c=$!
{ read -r _ <&9; n=0
while [ "$n" -lt $((g+g/2)) ]; do echo || exit; [ "$n" -eq "$g" ] && kill -TERM "$c"; sleep 0.1; n=$((n+1)); done
} 2>/dev/null | { while read -r _; do :; done; kill -9 "-$$"; } >/dev/null 2>&1 &
w=$!
trap - EXIT
exec 9<&-
wait "$c"; s=$?
kill -9 "$w" 2>/dev/null
exit "$s""#;

/// 1 つずつ起こす：macOS の std は管を作ったあとで「子に渡さない」印を付けるので、同時に起こすと、標準の入力の管の書き口が
/// ほかの子に渡り、閉じても Chrome が止まらない。
static ONE: Mutex<()> = Mutex::new(());

/// Chrome とその引数。起こせるのは [`Guard::launch`] だけ。
pub struct Program {
    exe: PathBuf,
    pipes: PathBuf,
    args: Vec<std::ffi::OsString>,
}

impl Program {
    /// `pipes` は DOM の口の管のあるフォルダ。
    pub fn new(exe: &Path, pipes: Option<&Path>) -> Program {
        Program { exe: exe.into(), pipes: pipes.unwrap_or(Path::new("")).into(), args: Vec::new() }
    }

    pub fn arg(&mut self, a: impl Into<std::ffi::OsString>) -> &mut Program {
        self.args.push(a.into());
        self
    }

    pub fn args<A: Into<std::ffi::OsString>>(&mut self, a: impl IntoIterator<Item = A>) -> &mut Program {
        self.args.extend(a.into_iter().map(Into::into));
        self
    }
}

/// 記録と写しの置き場。
enum Places {
    /// 本体のリポジトリの `local/chrome` と、macOS のユーザーごとの一時の所
    Real,
    #[cfg(test)]
    At { home: PathBuf, clones: PathBuf },
}

impl Places {
    fn find(&self) -> Result<(PathBuf, PathBuf), String> {
        match self {
            Places::Real => Ok((crate::oracle::chrome_home()?, clone_dir()?)),
            #[cfg(test)]
            Places::At { home, clones } => Ok((home.clone(), clones.clone())),
        }
    }
}

/// macOS が Chrome の写しを置く所（`/var/folders/…/X`）。`TMPDIR` は替えられるので見ない。
fn clone_dir() -> Result<PathBuf, String> {
    let o = Command::new("/usr/bin/getconf").arg("DARWIN_USER_TEMP_DIR").output();
    let o = o.map_err(|e| format!("Chrome の写しの置き場が分からないので起こさない：{e}"))?;
    let temp = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    match temp.parent() {
        Some(top) if o.status.success() && temp.is_absolute() && temp.is_dir() => Ok(top.join("X")),
        _ => Err("Chrome の写しの置き場が分からないので起こさない".into()),
    }
}

/// `dir` の `*.code_sign_clone` の中の写しの名前（順に並べる）。ふだんの Chrome と検証用の両方を数える。
fn clones(dir: &Path) -> Result<Vec<String>, String> {
    let read = |d: &Path| match std::fs::read_dir(d) {
        Ok(r) => r.map(|e| e.map(|e| e.path())).collect::<Result<Vec<_>, _>>(),
        // まだ 1 度も作られていないか、見ている間に消えた
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    };
    let err = |e: std::io::Error| format!("Chrome の写しを数えられない：{}：{e}", dir.display());
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut out = Vec::new();
    for app in read(dir).map_err(err)? {
        let app_name = name(&app);
        if app_name.ends_with(".code_sign_clone") {
            out.extend(read(&app).map_err(err)?.iter().map(|p| format!("{app_name}/{}", name(p))));
        }
    }
    out.sort();
    Ok(out)
}

/// 起動の歯止め。
pub struct Guard {
    places: Places,
    limit: usize,
    /// 1970 年からの秒
    now: fn() -> i64,
    /// 標準の入力を閉じてから、「終わって」と頼むまで（強制終了は、その 1.5 倍）
    grace: Duration,
    /// Chrome が終わってから、写しが消えるのを待つ時間
    settle: Duration,
    /// ほかの起動が終わるのを待つ時間
    wait: Duration,
    /// 1 度断ったら、その道具の中では見直さない（1 枚ごとに待つと終わらない）
    refused: Mutex<Option<String>>,
}

impl Guard {
    pub fn real() -> Guard {
        Guard {
            places: Places::Real,
            limit: DAILY_LIMIT,
            now: || match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => i64::try_from(d.as_secs()).unwrap_or(0),
                Err(_) => 0,
            },
            grace: Duration::from_secs(10),
            settle: Duration::from_secs(10),
            wait: Duration::from_secs(10 * 60),
            refused: Mutex::new(None),
        }
    }

    /// 試験用：`dir` の `home` に記録し、`dir` の `X` の写しを数える。時刻は止めておく（流している間に日付が変わると、回数が
    /// 戻る）。待ちは短いが、0.5 秒では、試験を並べたときに、にせの Chrome が起き切る前に止まる。
    #[cfg(test)]
    pub fn test(dir: &Path, limit: usize) -> Guard {
        let places = Places::At { home: dir.join("home"), clones: dir.join("X") };
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let (grace, settle) = (Duration::from_secs(3), Duration::from_millis(300));
        // 日本時間の 2026-12-25 10:06:39
        Guard { places, limit, now: || 1_798_160_799, grace, settle, wait: Duration::from_secs(20), ..Guard::real() }
    }

    /// 歯止めを全部見て、記録してから起こす。
    pub fn launch(&self, program: &Program, stdio: fn() -> Stdio) -> Result<Running, String> {
        // 待つ間は持たない：同じ道具の別の働き手も、断りをすぐに受け取る
        let refused = || self.refused.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(why) = refused().clone() {
            return Err(why);
        }
        let entry = self.enter(&program.exe).inspect_err(|why| *refused() = Some(why.clone()))?;
        let ticks = self.grace.as_millis().div_ceil(100).to_string();
        let mut c = Command::new("/bin/sh");
        c.args(["-c", SCRIPT]).arg(&program.pipes).arg(ticks).arg(&program.exe).args(&program.args);
        c.stdin(Stdio::piped()).stdout(stdio()).stderr(stdio());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let child = c.spawn();
        drop(one);
        match child {
            Ok(child) => {
                let noted = entry.write("group", &format!(",\"group\":{}", child.id()));
                // 書けなければ、ここで捨てて止める
                let run = Running { child, entry: Some(entry), grace: self.grace };
                noted.map(|()| run)
            }
            Err(e) => {
                entry.end("起こせなかった");
                Err(format!("Chrome を起動できない：{e}"))
            }
        }
    }

    /// あと `times` 回起こせるかを見る（起こさず、回数にも数えない）。前の結果を消すか書き換える道具と、何回も起こす道具は、
    /// 始める前に呼ぶ：途中で断られると、その日の回数を使って何も残らない。
    pub fn check(&self, times: usize) -> Result<(), String> {
        self.ready(times).map(|_| ())
    }

    fn find(&self) -> Result<(PathBuf, PathBuf), String> {
        if self.limit == 0 {
            return Err("Chrome の起動は止めてある（1 日 0 回。上げるのはユーザーの許しのあと：crates/sumie-tools/src/launch.rs）".into());
        }
        self.places.find()
    }

    /// 止め札・記録・今日の回数・たまった写しを見る。
    fn look(&self, home: &Path, clone_dir: &Path, times: usize) -> Result<Seen, String> {
        let stop = home.join(STOP);
        if !matches!(std::fs::symlink_metadata(&stop), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return Err(format!("止め札があるので Chrome を起こさない（外すのはユーザーだけ）：{}", stop.display()));
        }
        let (day, _) = day_and_time((self.now)());
        let ledger = Ledger::read(&home.join(LEDGER))?;
        if let Some(last) = ledger.last_day.as_ref().filter(|last| **last > day) {
            return Err(format!("Chrome の起動の記録の日付（{last}）が今日（{day}）より先なので起こさない"));
        }
        let today = ledger.starts.iter().filter(|d| **d == day).count();
        if today + times > self.limit {
            return Err(format!(
                "Chrome の起動は 1 日 {} 回まで（要るのは {times} 回、今日は {today} 回起こした。日本時間の 0 時に戻る）",
                self.limit
            ));
        }
        let clones = clones(clone_dir)?;
        if clones.len() >= MAX_CLONES {
            return Err(format!("Chrome の写しが {} 個ある（{MAX_CLONES} 個以上なら起こさない）", clones.len()));
        }
        Ok(Seen { day, open: ledger.open, clones })
    }

    /// 錠を取って歯止めを見る。前の道具が途中で止まっていれば、その後始末も見届ける。
    fn ready(&self, times: usize) -> Result<Entry, String> {
        let (home, clone_dir) = self.find()?;
        // だめだと分かっているときは、ほかの起動が終わるのを待たない
        self.look(&home, &clone_dir, times)?;
        let lock = self.lock(&home)?;
        let Seen { day, open, clones: before } = self.look(&home, &clone_dir, times)?;
        let mut entry = Entry { _lock: lock, home, clone_dir, before, day, now: self.now, settle: self.settle };
        if let Some(open) = open {
            // 前の道具が途中で止まった：Chrome が片づいてから、写しが残っていないかを見る
            self.wait_for(&open)?;
            (entry.day, entry.before) = (open.day, open.before);
            entry.finish("道具が途中で止まった")?;
            let seen = self.look(&entry.home, &entry.clone_dir, times)?;
            (entry.day, entry.before) = (seen.day, seen.clones);
        }
        Ok(entry)
    }

    /// 歯止めを見て、起動の記録を 1 行足す。返したものを捨てるまで、ほかの起動は待つ。
    fn enter(&self, exe: &Path) -> Result<Entry, String> {
        let entry = self.ready(1)?;
        let more = format!(
            ",\"tool\":{},\"pid\":{},\"exe\":{},\"clones\":{}",
            // どの道具から起こしたか
            quote(&std::env::args().nth(1).unwrap_or_default()),
            std::process::id(),
            quote(&exe.file_name().unwrap_or_default().to_string_lossy()),
            list(&entry.before)
        );
        entry.write("start", &more)?;
        Ok(entry)
    }

    /// 途中で止まった道具の Chrome が片づくのを待つ。片づけるのは、いっしょに起こした台本。
    fn wait_for(&self, open: &Open) -> Result<(), String> {
        let start = Instant::now();
        loop {
            // 組の番号を書く前に止まったときは分からないので、いっぱいまで待つ
            let alive = open.group.map(|g| alive(g, &open.exe)).transpose()?;
            if alive == Some(false) {
                return Ok(());
            }
            if start.elapsed() > self.grace * 3 {
                return match open.group {
                    Some(g) => Err(format!("前の道具が起こした Chrome（組 {g}）がまだ動いているので起こさない")),
                    None => Ok(()),
                };
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// 錠を取る（同時に 1 つ）。
    fn lock(&self, home: &Path) -> Result<std::fs::File, String> {
        let path = home.join(LOCK);
        let err = |e: std::io::Error| format!("Chrome の起動の錠：{}：{e}", path.display());
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(err)?;
        let (start, mut told) = (Instant::now(), false);
        loop {
            match f.try_lock() {
                Ok(()) => return Ok(f),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(err(e)),
            }
            if start.elapsed() > self.wait {
                return Err(format!("ほかの Chrome が {} 秒終わらないので起こさない", self.wait.as_secs()));
            }
            if !told && start.elapsed().as_secs() >= 5 {
                told = true;
                eprintln!("ほかの Chrome が終わるのを待っている（{} 秒まで）", self.wait.as_secs());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// 組 `group` で `exe` がまだ動いているか。番号は使い回される（機械を起こし直したあとなど）ので、名前も見る。
fn alive(group: u32, exe: &str) -> Result<bool, String> {
    let o = Command::new("ps").args(["-A", "-ww", "-o", "pgid=", "-o", "args="]).output();
    let o = o.map_err(|e| format!("前の Chrome が動いているか分からないので起こさない：{e}"))?;
    if !o.status.success() {
        return Err("前の Chrome が動いているか分からないので起こさない".into());
    }
    let group = group.to_string();
    let hit = |l: &str| l.trim_ascii_start().split_once(' ').is_some_and(|(g, args)| g == group && args.contains(exe));
    Ok(String::from_utf8_lossy(&o.stdout).lines().any(hit))
}

/// 起こす前に見たもの。
struct Seen {
    day: String,
    /// 終わりの記録がない最後の起動
    open: Option<Open>,
    clones: Vec<String>,
}

/// 終わりの記録がない起動。
struct Open {
    day: String,
    /// 起こす前の写し
    before: Vec<String>,
    /// 実行ファイルの名前と、台本の組の番号
    exe: String,
    group: Option<u32>,
}

/// 起動の記録を読んだもの。
#[derive(Default)]
struct Ledger {
    /// 起こした日（1 回に 1 つ）
    starts: Vec<String>,
    last_day: Option<String>,
    open: Option<Open>,
}

impl Ledger {
    fn read(path: &Path) -> Result<Ledger, String> {
        let bad = |why: String| format!("Chrome の起動の記録を読めないので起こさない：{}：{why}", path.display());
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Ledger::default()),
            Err(e) => return Err(bad(e.to_string())),
        };
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(bad("最後の行が途中で切れている".into()));
        }
        let mut out = Ledger::default();
        for (i, line) in text.lines().enumerate() {
            let bad = |why: &str| bad(format!("{} 行目：{why}", i + 1));
            let j = Json::parse(line).map_err(|e| bad(&e))?;
            let day = j.get("day").and_then(Json::str).filter(|d| d.len() == 10).ok_or_else(|| bad("日付がない"))?;
            out.last_day = out.last_day.max(Some(day.to_string()));
            match j.get("what").and_then(Json::str) {
                Some("start") => {
                    let before = j.get("clones").ok_or_else(|| bad("写しの欄がない"))?.arr();
                    let before = before.iter().filter_map(Json::str).map(str::to_string).collect();
                    let exe = j.get("exe").and_then(Json::str).ok_or_else(|| bad("名前がない"))?.to_string();
                    out.starts.push(day.to_string());
                    out.open = Some(Open { day: day.to_string(), before, exe, group: None });
                }
                Some("group") => {
                    let group = j.get("group").and_then(Json::num).ok_or_else(|| bad("組の番号がない"))?;
                    if let Some(open) = &mut out.open {
                        open.group = Some(group as u32);
                    }
                }
                Some("end") => out.open = None,
                _ => return Err(bad("知らない行")),
            }
        }
        Ok(out)
    }
}

/// 写しの名前を JSON の並びにする。
fn list(clones: &[String]) -> String {
    let names: Vec<String> = clones.iter().map(|c| quote(c)).collect();
    format!("[{}]", names.join(","))
}

/// 起動 1 回の記録。錠を持つ。
struct Entry {
    _lock: std::fs::File,
    home: PathBuf,
    clone_dir: PathBuf,
    /// 起こす前にあった写し
    before: Vec<String>,
    day: String,
    now: fn() -> i64,
    settle: Duration,
}

impl Entry {
    /// 止め札を置く（もうあれば、そのまま）。
    fn stop(&self, why: &str, clones: &[String]) -> Result<(), String> {
        let path = self.home.join(STOP);
        let (day, time) = day_and_time((self.now)());
        eprintln!("【止め札】{why}：{}", path.display());
        let text = format!(
            "{day} {time} {why}\n{}\n（同じときに開いた、ほかのアプリの写しのこともある。どちらかは人が見る）\n",
            clones.join("\n")
        );
        let written = std::fs::OpenOptions::new().create_new(true).write(true).open(&path);
        match written.and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all())) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                Err(format!("止め札を置けない：{}：{e}", path.display()))
            }
            _ => Ok(()),
        }
    }

    /// 記録を 1 行足す。
    fn write(&self, what: &str, more: &str) -> Result<(), String> {
        let path = self.home.join(LEDGER);
        let (day, time) = day_and_time((self.now)());
        let line = format!("{{\"day\":\"{day}\",\"time\":\"{time}\",\"what\":\"{what}\"{more}}}\n");
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
        file.and_then(|mut f| f.write_all(line.as_bytes()).and_then(|()| f.sync_all()))
            .map_err(|e| format!("Chrome の起動の記録を書けない：{}：{e}", path.display()))
    }

    /// 起動の終わり：起こす前になかった写しが残っていれば止め札を置き、終わりを記録する。ふだんの Chrome も起こすたびに新しい
    /// 写しを作るので、その写しでは止めない（記録はし、[`MAX_CLONES`] でも数える）。ほかの名前は、知らないものでも止める。
    fn finish(&self, how: &str) -> Result<(), String> {
        let start = Instant::now();
        let (new, left) = loop {
            let mut new = clones(&self.clone_dir)?;
            new.retain(|c| !self.before.contains(c));
            let mut left = new.clone();
            left.retain(|c| !c.to_ascii_lowercase().starts_with(EVERYDAY));
            if left.is_empty() || start.elapsed() > self.settle {
                break (new, left);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        if !left.is_empty() {
            // 先に札を置く：置けなければ終わりを書かず、次の起動がもう 1 度見る
            self.stop(&format!("Chrome の写しが {} 個残った（{} の起動。{how}）", left.len(), self.day), &left)?;
        }
        self.write("end", &format!(",\"how\":{},\"clones\":{}", quote(how), list(&new)))
    }

    /// [`Entry::finish`]。書けないときは知らせるだけ（終わりの記録がないので、次の起動がもう 1 度見る）。
    fn end(self, how: &str) {
        if let Err(e) = self.finish(how) {
            eprintln!("【Chrome の歯止め】{e}");
        }
    }
}

/// 動いている Chrome。捨てると、標準の入力を閉じて終わりを見届け、写しが残っていないかを見る。
pub struct Running {
    child: Child,
    entry: Option<Entry>,
    grace: Duration,
}

impl Running {
    /// 終わったか。
    pub fn ended(&mut self) -> Result<bool, String> {
        Ok(self.child.try_wait().map_err(|e| e.to_string())?.is_some())
    }

    /// 自分で終わるのを `limit` まで待つ。返すのは終わったか。
    pub fn wait(&mut self, limit: Duration) -> Result<bool, String> {
        let start = Instant::now();
        while !self.ended()? {
            if start.elapsed() > limit {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(true)
    }

    /// 終わりまで走らせ、出力を集める（起こすときの出力は `Stdio::piped`）。
    pub fn output(mut self, limit: Duration) -> Result<Output, String> {
        let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
            std::thread::spawn(move || {
                let mut b = Vec::new();
                pipe.map_or(Ok(0), |mut p| p.read_to_end(&mut b)).map(|_| b)
            })
        };
        let out = read(self.child.stdout.take().map(|p| Box::new(p) as _));
        let err = read(self.child.stderr.take().map(|p| Box::new(p) as _));
        let in_time = self.wait(limit)?;
        let status = self.close()?;
        let get = |t: std::thread::JoinHandle<std::io::Result<Vec<u8>>>| match t.join() {
            Ok(Ok(b)) => Ok(b),
            _ => Err("Chrome の出力を読めない".to_string()),
        };
        let (stdout, stderr) = (get(out)?, get(err)?);
        if !in_time {
            return Err(format!("Chrome が {} 秒で終わらない", limit.as_secs()));
        }
        Ok(Output { status, stdout, stderr })
    }

    /// 標準の入力を閉じて、終わりを見届ける。
    fn close(&mut self) -> Result<ExitStatus, String> {
        // 閉じると、台本が少し待ってから Chrome を止める
        drop(self.child.stdin.take());
        let start = Instant::now();
        if !self.wait(self.grace * 3)? {
            // 台本が止めないとき（ふつうは起きない）
            let _ = Command::new("/bin/sh").args(["-c", "kill -9 \"-$0\"", &self.child.id().to_string()]).status();
            if !self.wait(Duration::from_secs(5))? {
                // 終わりを書かずに錠を外す：次の起動が、まだ動いているのを見て断る
                self.entry = None;
                return Err(format!("Chrome（組 {}）が止まらない", self.child.id()));
            }
        }
        let status = self.child.wait().map_err(|e| e.to_string())?;
        if let Some(entry) = self.entry.take() {
            use std::os::unix::process::ExitStatusExt as _;
            let how = if status.signal() == Some(9) { "強制終了した".to_string() } else { status.to_string() };
            let asked = if start.elapsed() < self.grace { "" } else { "。終わってと頼んだ" };
            entry.end(&format!("{how}（閉じてから {:.1} 秒{asked}）", start.elapsed().as_secs_f64()));
        }
        Ok(status)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// 1970 年からの秒を、日本時間の日付と時刻にする（`2026-12-25`・`17:03:12`）。
fn day_and_time(unix: i64) -> (String, String) {
    let t = unix + 9 * 3600;
    let (days, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    // 0000-03-01 から数える（400 年 = 146,097 日）
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    (format!("{y:04}-{m:02}-{d:02}"), format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60))
}

/// にせの Chrome（小さい sh の台本）。本物と同じように、起こされると写しを作り、ふつうに終わると消す。
#[cfg(test)]
pub mod fake {
    use std::path::{Path, PathBuf};

    /// 試験のフォルダ（終わると消す）。
    pub struct Dir(pub PathBuf);

    impl Dir {
        pub fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("sumie-launch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        pub fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.0.join(name)).unwrap_or_default()
        }

        /// 起こされるまで待つ（新しい台本の 1 度目は、試験を並べると数秒かかることがある）。
        pub fn wait_for_start(&self) {
            self.wait_for("start");
        }

        /// 記録に `word` が出るまで待つ。
        pub fn wait_for(&self, word: &str) {
            let start = std::time::Instant::now();
            while !self.read("log").contains(word) {
                assert!(start.elapsed().as_secs() < 30, "にせの Chrome が起きない：{word}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }

        /// 起こされた回数。
        pub fn starts(&self) -> usize {
            self.read("log").lines().filter(|l| l.starts_with("start")).count()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `body` をしてから終わる、にせの Chrome を作る。`body` の中で `exit` すると写しが残る。`$DIR` は試験のフォルダ。
    pub fn chrome(dir: &Path, body: &str) -> PathBuf {
        let exe = dir.join("fake-chrome");
        let text = format!(
            "#!/bin/sh\nDIR='{}'\nme=\"$DIR/X/com.google.chrome.for.testing.code_sign_clone/code_sign_clone.$$\"\n\
             mkdir -p \"$me\"\necho \"start $$\" >> \"$DIR/log\"\n{body}\nrm -r \"$me\"\necho \"end $$\" >> \"$DIR/log\"\n",
            dir.display()
        );
        // 書くのは別のプロセス：自分で書くと、書き口が同時に起こしたほかの子に一瞬渡り、Linux では「使用中」で起こせない
        // ことがある。上書きせずに置き換える：前のにせの Chrome が動いていると、sh は書き換えた続きを読む
        let write = "printf %s \"$1\" > \"$0.new\" && chmod 755 \"$0.new\" && mv -f \"$0.new\" \"$0\"";
        let made = std::process::Command::new("/bin/sh").args(["-c", write]).arg(&exe).arg(text).status();
        assert!(made.unwrap().success());
        exe
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Dir, chrome};
    use super::*;

    /// 日本時間の 2026-12-25 23:59:59 と、その 1 秒後
    fn last_second() -> i64 {
        1_798_210_799
    }
    fn next_day() -> i64 {
        1_798_210_800
    }

    /// 1 回起こして、終わりを見届ける。
    fn once(guard: &Guard, exe: &Path) -> Result<Output, String> {
        guard.launch(&Program::new(exe, None), Stdio::piped)?.output(Duration::from_secs(20))
    }

    #[test]
    fn days_change_at_midnight_in_japan() {
        let d = |t| day_and_time(t);
        assert_eq!(d(last_second()), ("2026-12-25".into(), "23:59:59".into()));
        assert_eq!(d(next_day()), ("2026-12-26".into(), "00:00:00".into()));
        assert_eq!(d(0), ("1970-01-01".into(), "09:00:00".into()));
        // うるう日と年の終わり（UTC の 2028-02-28 15:00 と 2027-12-31 14:59:59）
        assert_eq!(d(1_835_362_800).0, "2028-02-29");
        assert_eq!(d(1_830_265_199).0, "2027-12-31");
    }

    #[test]
    fn stops_at_the_daily_limit_and_counts_failures() {
        let dir = Dir::new("limit");
        let at = |now| Guard { now, ..Guard::test(&dir.0, 3) };
        // 失敗も 1 回と数える（写しは消してから失敗する）
        let exe = chrome(&dir.0, "rm -r \"$me\"; exit 3");
        assert_eq!(once(&at(last_second), &exe).unwrap().status.code(), Some(3));
        let exe = chrome(&dir.0, "echo \"$1 $2\"");
        // 道具を呼ぶたびに数え直しても、同じ道具の中で続けても、合わせて 3 回まで
        let guard = at(last_second);
        let mut p = Program::new(&exe, None);
        p.arg("a b").arg("$0");
        let o = guard.launch(&p, Stdio::piped).unwrap().output(Duration::from_secs(20)).unwrap();
        assert_eq!((o.stdout.as_slice(), o.status.code()), (&b"a b $0\n"[..], Some(0)));
        once(&guard, &exe).unwrap();
        for g in [&guard, &at(last_second), &at(last_second)] {
            let e = once(g, &exe).unwrap_err();
            assert!(e.contains("1 日 3 回まで"), "{e}");
        }
        assert_eq!(dir.starts(), 3);
        // 日付が変わると、また 3 回
        for _ in 0..3 {
            once(&at(next_day), &exe).unwrap();
        }
        assert!(once(&at(next_day), &exe).is_err());
        assert_eq!(dir.starts(), 6);
    }

    #[test]
    fn counts_a_program_that_cannot_start() {
        let dir = Dir::new("missing");
        let exe = dir.0.join("no-such-chrome");
        assert!(!once(&Guard::test(&dir.0, 1), &exe).unwrap().status.success());
        assert!(once(&Guard::test(&dir.0, 1), &exe).unwrap_err().contains("1 日 1 回まで"));
    }

    #[test]
    fn looking_does_not_start_or_record() {
        let dir = Dir::new("look");
        let exe = chrome(&dir.0, ":");
        let guard = Guard::test(&dir.0, 1);
        for _ in 0..3 {
            guard.check(1).unwrap();
        }
        assert_eq!((dir.starts(), dir.0.join("home/ledger.jsonl").exists()), (0, false));
        once(&guard, &exe).unwrap();
        assert!(guard.check(1).unwrap_err().contains("1 日 1 回まで"));
        // 要る回数に足りなければ、1 回も使う前に断る
        assert!(Guard::test(&dir.0, 4).check(4).unwrap_err().contains("要るのは 4 回、今日は 1 回"));
        Guard::test(&dir.0, 4).check(3).unwrap();
        assert!(Guard::test(&dir.0, 0).check(1).unwrap_err().contains("止めてある"));
        std::fs::write(dir.0.join("home/STOP"), "").unwrap();
        assert!(Guard::test(&dir.0, 9).check(1).unwrap_err().contains("止め札"));
        // 本物の歯止めも、上限が 0 の間は、置き場を見る前に断る
        assert_eq!(Guard::real().limit, DAILY_LIMIT);
        if DAILY_LIMIT == 0 {
            assert!(Guard::real().check(1).unwrap_err().contains("止めてある"));
        }
    }

    #[test]
    fn a_known_refusal_does_not_wait_for_others() {
        let dir = Dir::new("no-wait");
        let exe = chrome(&dir.0, "echo ready; exec sleep 60");
        let guard = Guard::test(&dir.0, 1);
        let _run = guard.launch(&Program::new(&exe, None), Stdio::null).unwrap();
        let start = Instant::now();
        assert!(once(&Guard::test(&dir.0, 1), &exe).unwrap_err().contains("1 日 1 回まで"));
        assert!(start.elapsed() < guard.wait / 2, "錠を待った：{:?}", start.elapsed());
    }

    #[test]
    fn does_not_start_when_the_clock_went_back() {
        let dir = Dir::new("clock");
        let exe = chrome(&dir.0, ":");
        let at = |now| Guard { now, ..Guard::test(&dir.0, 3) };
        once(&at(next_day), &exe).unwrap();
        // 前の日の分は 1 回も使っていないが、記録の日付が今日より先
        assert!(once(&at(last_second), &exe).unwrap_err().contains("より先なので"));
        once(&at(next_day), &exe).unwrap();
        assert_eq!(dir.starts(), 2);
    }

    #[test]
    fn zero_means_never() {
        let dir = Dir::new("zero");
        let exe = chrome(&dir.0, ":");
        assert!(once(&Guard::test(&dir.0, 0), &exe).unwrap_err().contains("止めてある"));
        assert_eq!((dir.starts(), dir.0.join("home/ledger.jsonl").exists()), (0, false));
    }

    #[test]
    fn runs_one_at_a_time() {
        let dir = Dir::new("one");
        let exe = chrome(&dir.0, "sleep 0.2");
        // 別々の道具のつもりで、歯止めを別々に作る
        let done: Vec<bool> = std::thread::scope(|s| {
            let t: Vec<_> = (0..8).map(|_| s.spawn(|| once(&Guard::test(&dir.0, 3), &exe).is_ok())).collect();
            t.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(done.iter().filter(|ok| **ok).count(), 3);
        // 始まりと終わりが重ならない
        let log = dir.read("log");
        let kinds: Vec<&str> = log.lines().filter_map(|l| l.split(' ').next()).collect();
        assert_eq!(kinds, ["start", "end", "start", "end", "start", "end"]);
    }

    #[test]
    fn a_clone_left_behind_stops_everything() {
        let dir = Dir::new("left");
        let exe = chrome(&dir.0, "exit 0");
        // 100 回頼んでも、起こすのは 1 回だけ
        let ok = (0..100).filter(|_| once(&Guard::test(&dir.0, 200), &exe).is_ok()).count();
        assert_eq!((ok, dir.starts()), (1, 1));
        let stop = dir.read("home/STOP");
        assert!(stop.contains("1 個残った") && stop.contains("code_sign_clone."), "{stop}");
        let good = chrome(&dir.0, ":");
        assert!(once(&Guard::test(&dir.0, 200), &good).unwrap_err().contains("止め札"));
        // 人が札を外せば、また起こせる（残った 1 個は「前からあったもの」になる）
        std::fs::remove_file(dir.0.join("home/STOP")).unwrap();
        once(&Guard::test(&dir.0, 200), &good).unwrap();
        assert!(!dir.0.join("home/STOP").exists());
    }

    #[test]
    fn does_not_start_when_clones_have_piled_up() {
        let dir = Dir::new("piled");
        let exe = chrome(&dir.0, ":");
        // ふだんの Chrome の写しも、検証用の写しも数える
        for i in 0..MAX_CLONES {
            let app = ["com.google.Chrome", "com.google.chrome.for.testing"][i % 2];
            std::fs::create_dir_all(dir.0.join(format!("X/{app}.code_sign_clone/code_sign_clone.{i}"))).unwrap();
        }
        assert!(once(&Guard::test(&dir.0, 3), &exe).unwrap_err().contains("5 個ある"));
        // 札は置かない（減れば、また起こせる）
        assert_eq!((dir.starts(), dir.0.join("home/STOP").exists()), (0, false));
        std::fs::remove_dir_all(dir.0.join("X/com.google.Chrome.code_sign_clone/code_sign_clone.0")).unwrap();
        once(&Guard::test(&dir.0, 3), &exe).unwrap();
    }

    #[test]
    fn a_new_clone_of_the_everyday_chrome_is_not_ours() {
        let dir = Dir::new("everyday");
        // 起こしている間に、ふだんの Chrome を開き直した
        let exe = chrome(&dir.0, "mkdir -p \"$DIR/X/com.google.Chrome.code_sign_clone/code_sign_clone.$$\"");
        for _ in 0..2 {
            once(&Guard::test(&dir.0, 3), &exe).unwrap();
        }
        assert!(!dir.0.join("home/STOP").exists());
        assert_eq!(dir.read("home/ledger.jsonl").matches("com.google.Chrome.code_sign_clone").count(), 3, "記録はする");
        // 知らない名前の写しでは止める
        let other = chrome(&dir.0, "mkdir -p \"$DIR/X/org.example.code_sign_clone/code_sign_clone.$$\"");
        once(&Guard::test(&dir.0, 3), &other).unwrap();
        assert!(dir.read("home/STOP").contains("org.example"));
    }

    #[test]
    fn does_not_start_when_the_ledger_is_unreadable() {
        let dir = Dir::new("ledger");
        let exe = chrome(&dir.0, ":");
        let ledger = dir.0.join("home/ledger.jsonl");
        let day = "{\"day\":\"2026-12-25\",\"exe\":\"x\",\"what\":";
        for bad in [
            "x\n".to_string(),
            "\n".into(),
            "{\"what\":\"end\"}\n".into(),
            format!("{day}\"other\"}}\n"),
            format!("{day}\"start\"}}\n"),
            format!("{day}\"group\"}}\n"),
            // 書いている途中で落ちた行
            format!("{day}\"end\"}}"),
        ] {
            let guard = Guard::test(&dir.0, 3);
            std::fs::write(&ledger, &bad).unwrap();
            assert!(once(&guard, &exe).unwrap_err().contains("読めない"), "{bad}");
            assert_eq!(std::fs::read_to_string(&ledger).unwrap(), bad, "記録を書き換えた");
        }
        // 書けない
        std::fs::write(&ledger, "").unwrap();
        std::fs::set_permissions(&ledger, std::os::unix::fs::PermissionsExt::from_mode(0o444)).unwrap();
        // 根の権限で走る所では書けてしまうので、書けないときだけ見る
        if std::fs::OpenOptions::new().append(true).open(&ledger).is_err() {
            assert!(once(&Guard::test(&dir.0, 3), &exe).unwrap_err().contains("書けない"));
            assert_eq!(dir.starts(), 0);
        }
        // 置き場がない
        let guard = Guard::test(&dir.0, 3);
        std::fs::remove_dir_all(dir.0.join("home")).unwrap();
        assert!(once(&guard, &exe).is_err());
        assert_eq!(dir.starts(), 0);
    }

    /// `pid` が終わるまで待つ。
    fn gone(pid: &str) -> bool {
        let start = Instant::now();
        while Command::new("/bin/sh").args(["-c", "kill -0 \"$0\" 2>/dev/null", pid]).status().unwrap().success() {
            if start.elapsed().as_secs() >= 20 {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    #[test]
    fn a_program_that_does_not_end_is_killed_with_its_children() {
        let dir = Dir::new("kill");
        let guard = Guard::test(&dir.0, 3);
        let exe = chrome(
            &dir.0,
            "trap '' TERM; ps -o pgid= -p $$ > \"$DIR/group\"; sleep 60 & echo $! > \"$DIR/child\"; echo ready; wait",
        );
        let mut run = guard.launch(&Program::new(&exe, None), Stdio::piped).unwrap();
        let group = run.child.id().to_string();
        let mut out = std::io::BufReader::new(run.child.stdout.take().unwrap());
        std::io::BufRead::read_line(&mut out, &mut String::new()).unwrap();
        assert!(!run.wait(Duration::from_millis(100)).unwrap());
        let start = Instant::now();
        drop(run);
        // 少し待ってから止める
        assert!(start.elapsed() >= guard.grace, "待たずに止めた：{:?}", start.elapsed());
        assert!(start.elapsed().as_secs() < 30, "止まらない");
        // 道具とは別の組で動く：道具の組への信号が、見張りの立つ前の台本に届かない
        assert_eq!(dir.read("group").trim(), group);
        assert!(gone(&first_pid(&dir)) && gone(dir.read("child").trim()), "起こしたものが残っている");
        assert!(dir.read("home/ledger.jsonl").contains("強制終了した"));
        assert!(dir.0.join("home/STOP").exists(), "強制終了で残った写しを見落とした");
    }

    #[test]
    fn asks_a_program_to_end_before_killing_it() {
        let dir = Dir::new("term");
        // 頼まれたら、写しを消して終わる
        let body = "trap 'rm -r \"$me\"; echo asked >> \"$DIR/log\"; exit 0' TERM; echo ready >> \"$DIR/log\"\n\
                    while :; do sleep 0.1; done";
        let exe = chrome(&dir.0, body);
        let run = Guard::test(&dir.0, 3).launch(&Program::new(&exe, None), Stdio::null).unwrap();
        dir.wait_for("ready");
        drop(run);
        let (log, ledger) = (dir.read("log"), dir.read("home/ledger.jsonl"));
        assert!(log.contains("asked") && !ledger.contains("強制終了"), "{log}{ledger}");
        assert!(!dir.0.join("home/STOP").exists());
    }

    #[test]
    fn a_program_is_killed_even_if_the_watcher_dies() {
        let dir = Dir::new("watcher");
        let exe = chrome(&dir.0, "trap '' TERM; echo ready >> \"$DIR/log\"; exec sleep 60");
        // 見張りが時間を数えられずに終わる
        let broken = SCRIPT.replace("sleep 0.1", "exit");
        assert_ne!(broken, SCRIPT);
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &broken, "", "30"]).arg(&exe).stdin(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = c.spawn().unwrap();
        drop(one);
        dir.wait_for("ready");
        let start = Instant::now();
        // `Child::wait` は標準の入力を閉じる
        let status = child.wait().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(9));
        assert!(start.elapsed().as_secs() < 20 && gone(&first_pid(&dir)));
    }

    #[test]
    fn a_script_that_does_not_stop_is_killed() {
        let dir = Dir::new("stuck");
        // 標準の入力が閉じても終わらない、台本の役
        let exe = chrome(&dir.0, "trap '' TERM; echo ready >> \"$DIR/log\"; exec sleep 60");
        let mut c = Command::new(&exe);
        c.stdin(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let entry = Guard::test(&dir.0, 3).enter(&exe).unwrap();
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let child = c.spawn().unwrap();
        drop(one);
        dir.wait_for("ready");
        drop(Running { child, entry: Some(entry), grace: Duration::from_millis(100) });
        assert!(gone(&first_pid(&dir)));
        assert!(dir.read("home/ledger.jsonl").contains("強制終了した") && dir.0.join("home/STOP").exists());
    }

    #[test]
    fn output_stops_at_the_time_limit() {
        let dir = Dir::new("late");
        let exe = chrome(&dir.0, "exec sleep 60");
        let run = Guard::test(&dir.0, 3).launch(&Program::new(&exe, None), Stdio::piped).unwrap();
        assert!(run.output(Duration::from_millis(100)).unwrap_err().contains("終わらない"));
    }

    /// 途中で止められる道具の役（[`cleans_up_after_a_tool_that_was_stopped`] が、別のプロセスとして起こす）。
    #[test]
    #[ignore]
    fn tool_to_be_stopped() {
        let Some(dir) = std::env::var_os("SUMIE_TEST_LAUNCH_DIR").map(PathBuf::from) else { return };
        let _run = Guard::test(&dir, 3).launch(&Program::new(&dir.join("fake-chrome"), None), Stdio::null).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    /// 道具を `signal` で止める。
    fn stop_a_tool(dir: &Dir, signal: &str) {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "launch::tests::tool_to_be_stopped", "--ignored"]).env("SUMIE_TEST_LAUNCH_DIR", &dir.0);
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // 端末からの信号のように、道具の組の全体に送る
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut tool = c.spawn().unwrap();
        drop(one);
        dir.wait_for_start();
        let kill =
            Command::new("/bin/sh").args(["-c", "kill \"-$0\" \"-$1\"", signal, &tool.id().to_string()]).status();
        assert!(kill.unwrap().success());
        // 裏で走る試験では INT と HUP が無視されることがある：そのときは KILL で止める
        std::thread::sleep(Duration::from_millis(300));
        let _ = tool.kill();
        tool.wait().unwrap();
    }

    /// にせの Chrome の番号（記録の 1 行目）。
    fn first_pid(dir: &Dir) -> String {
        dir.read("log").lines().next().unwrap().replace("start ", "")
    }

    #[test]
    fn waits_until_the_chrome_of_a_stopped_tool_is_gone() {
        let dir = Dir::new("overlap");
        // 写しを作らず、頼んでも終わらない Chrome：写しでは見分けられない
        chrome(&dir.0, "rm -r \"$me\"; trap '' TERM; echo ready >> \"$DIR/log\"; sleep 60");
        stop_a_tool(&dir, "KILL");
        let old = first_pid(&dir);
        let exe = chrome(&dir.0, &format!("if kill -0 {old} 2>/dev/null; then echo overlap >> \"$DIR/log\"; fi"));
        // 待ちの上限は長くする（遅い機械では、片づくまでに数秒よけいにかかる）
        once(&Guard { grace: Duration::from_secs(10), ..Guard::test(&dir.0, 3) }, &exe).unwrap();
        assert!(!dir.read("log").contains("overlap"), "前の Chrome が動いている間に起こした");
        assert_eq!(dir.starts(), 2);
    }

    #[test]
    fn does_not_start_while_the_chrome_of_another_tool_is_running() {
        let (dir, copy) = (Dir::new("still"), Dir::new("still-copy"));
        let exe = chrome(&dir.0, "exec sleep 60");
        let _run = Guard::test(&dir.0, 3).launch(&Program::new(&exe, None), Stdio::null).unwrap();
        // 記録だけを別の置き場に写すと、錠を持っていた道具だけが止まったときと同じに見える
        let guard = Guard { grace: Duration::from_millis(100), ..Guard::test(&copy.0, 3) };
        std::fs::copy(dir.0.join("home/ledger.jsonl"), copy.0.join("home/ledger.jsonl")).unwrap();
        assert!(guard.check(1).unwrap_err().contains("まだ動いている"));
        assert!(once(&guard, &exe).unwrap_err().contains("まだ動いている"));
        assert!(!copy.read("home/ledger.jsonl").contains("\"end\""));
    }

    #[test]
    fn a_reused_group_number_does_not_block() {
        let dir = Dir::new("reused");
        let guard = Guard::test(&dir.0, 3);
        // 組 1 はいつもある（機械のはじめのプロセス）
        let day = "{\"day\":\"2026-12-25\",\"exe\":\"fake-chrome\",\"clones\":[],\"group\":1,\"what\":";
        std::fs::write(dir.0.join("home/ledger.jsonl"), format!("{day}\"start\"}}\n{day}\"group\"}}\n")).unwrap();
        once(&guard, &chrome(&dir.0, ":")).unwrap();
        assert!(dir.read("home/ledger.jsonl").contains("道具が途中で止まった"));
    }

    #[test]
    fn cleans_up_after_a_tool_that_was_stopped() {
        std::thread::scope(|s| {
            for signal in ["INT", "TERM", "HUP", "KILL"] {
                s.spawn(move || {
                    let dir = Dir::new(&format!("signal-{signal}"));
                    chrome(&dir.0, "exec sleep 60");
                    stop_a_tool(&dir, signal);
                    assert!(gone(&first_pid(&dir)), "{signal}：起こしたものが残っている");
                    // 強制終了で残った写しを、次の道具が起こす前に見つける
                    let exe = chrome(&dir.0, ":");
                    assert!(once(&Guard::test(&dir.0, 3), &exe).unwrap_err().contains("止め札"), "{signal}");
                    assert_eq!((dir.starts(), dir.0.join("home/STOP").exists()), (1, true), "{signal}");
                });
            }
            s.spawn(|| {
                // 待っている間に自分で終われば、写しは残らず、次も起こせる。止められた 1 回も数える
                let dir = Dir::new("signal-graceful");
                chrome(&dir.0, "sleep 1");
                stop_a_tool(&dir, "KILL");
                let exe = chrome(&dir.0, ":");
                once(&Guard::test(&dir.0, 2), &exe).unwrap();
                assert!(once(&Guard::test(&dir.0, 2), &exe).unwrap_err().contains("今日は 2 回"));
                assert!(dir.read("home/ledger.jsonl").contains("道具が途中で止まった"));
            });
        });
    }

    /// 歯止めを通らない起動を書けないように、ソースを見る。
    #[test]
    fn chrome_is_started_only_through_the_guard() {
        // この試験の中の文字列に当たらないように、分けて書く
        let (app, open) = (concat!("/Applications/", "Google Chrome"), concat!("open -a ", "\"Google"));
        let headless = concat!("--", "headless");
        let may_have_headless = ["chrome_dom.rs", "css_sweep.rs", "oracle.rs"];
        // 実行ファイルを文字で書かずに起こすもの（調べものの道具・Python・この道具自身）。ほかのファイルでは、Chrome の道を渡せる
        let may_start_others = ["bench.rs", "corpus.rs", "gen_fonts.rs", "gen_unicode.rs", "launch.rs"];
        let start = concat!("Command::", "new(");
        let root = crate::corpus::workspace_root();
        let mut dirs: Vec<PathBuf> = ["crates", "scripts", "fuzz", ".github"].iter().map(|d| root.join(d)).collect();
        let mut seen = 0;
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap()) {
                let (p, kind) = (e.path(), e.file_type().unwrap());
                let name = e.file_name().to_string_lossy().into_owned();
                if kind.is_dir() {
                    // git に入れないもの（組み立ての跡と、ファズのためた入力）は見ない
                    if !["target", "corpus", "artifacts", "coverage"].contains(&name.as_str()) {
                        dirs.push(p);
                    }
                    continue;
                }
                if !kind.is_file() || std::fs::metadata(&p).unwrap().len() > 4 << 20 {
                    continue;
                }
                let bytes = std::fs::read(&p).unwrap();
                let text = String::from_utf8_lossy(&bytes);
                seen += 1;
                assert!(!text.contains(app) && !text.contains(open), "ふだんの Chrome の道がある：{}", p.display());
                let code = text.lines().any(|l| l.contains(headless) && !l.trim_start().starts_with("//"));
                assert!(
                    !code || may_have_headless.contains(&name.as_str()),
                    "起動の口の外で起こしている：{}",
                    p.display()
                );
                if p.starts_with(root.join("crates/sumie-tools/src")) && !may_start_others.contains(&name.as_str()) {
                    let odd = text.split(start).skip(1).any(|rest| !rest.starts_with('"'));
                    assert!(!odd, "何を起こすか分からない起動がある：{}", p.display());
                }
            }
        }
        assert!(seen > 100, "見たファイルが少なすぎる：{seen}");
        // 照合の関門は、撮影済みの絵だけを使う（ADR-267 (2)）
        let src = root.join("crates/sumie-tools/src");
        let gate = std::fs::read_dir(src.join("compare_sumie")).unwrap().map(|e| e.unwrap().path());
        let gate = gate.filter(|f| f.extension().is_some_and(|e| e == "rs"));
        for f in gate.chain([src.join("compare_sumie.rs")]) {
            let text = std::fs::read_to_string(&f).unwrap();
            for l in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for word in ["Chrome::", "&Chrome", "shoot(", "chrome_dom", "compare::run", "launch::Guard"] {
                    assert!(!l.contains(word), "関門が Chrome に触れる：{}：{l}", f.display());
                }
            }
        }
        // 口を持つファイルも、起こすのは `Guard::launch` から
        for f in may_have_headless {
            let text = std::fs::read_to_string(root.join("crates/sumie-tools/src").join(f)).unwrap();
            assert!(text.contains("guard.launch(") && text.contains(".program("), "{f}");
        }
    }
}
