#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

use rustix::event::{PollFd, PollFlags, poll};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_capsule");
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Session {
    home: PathBuf,
    _temp: TempDir,
    child: Child,
    rx: BufReader<ChildStdout>,
}

impl Session {
    fn new(config: &str) -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().canonicalize()?;
        fs::create_dir_all(home.join("config/capsule"))?;
        fs::create_dir(home.join("bin"))?;
        let mut child = Command::new(BIN)
            .arg("worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let rx = BufReader::new(child.stdout.take().ok_or("missing worker output")?);
        let s = Self {
            home,
            child,
            rx,
            _temp: temp,
        };
        s.write("config/capsule/config.toml", config)?;
        Ok(s)
    }

    fn write(&self, name: &str, content: &str) -> Result {
        fs::write(self.home.join(name), content)?;
        Ok(())
    }

    fn tool(&self, name: &str, body: &str) -> Result {
        let path = self.home.join("bin").join(name);
        let script = format!("#!/bin/sh\nif [ \"$1\" = setup ]; then exit 0; fi\n{body}\n");
        // A concurrent fork can inherit an open writer and cause ETXTBSY on Linux.
        let installed = Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-fixture"])
            .arg(&path)
            .arg(script)
            .status()?;
        assert!(installed.success());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        assert!(Command::new(path).arg("setup").status()?.success());
        Ok(())
    }

    fn send(&mut self, frame: &str) -> Result {
        self.child
            .stdin
            .as_mut()
            .ok_or("missing worker input")?
            .write_all(frame.as_bytes())?;
        Ok(())
    }

    fn snapshot(&mut self, g: u64, extra: &[(&str, &str)]) -> Result {
        let mut s = format!(
            "{0}\0HOME\0{0}\0XDG_CONFIG_HOME\0{0}/config\0PATH\0{0}/bin:/usr/bin:/bin:{1}",
            self.home.display(),
            std::env::var("PATH")?
        );
        for (k, v) in extra {
            s.push_str(&format!("\0{k}\0{v}"))
        }
        self.send(&format!("S\t{g}\t{g}\t0\t\t240\tmain\t{}\n{s}", s.len()))
    }

    fn again(&mut self, g: u64) -> Result {
        self.send(&format!("G\t{g}\t1\t1\t2300\t240\tmain\n"))
    }

    fn frame(&mut self, g: u64, complete: bool) -> Result<String> {
        loop {
            if self.rx.buffer().is_empty() {
                let mut fds = [PollFd::new(self.rx.get_ref(), PollFlags::IN)];
                assert_ne!(
                    poll(&mut fds, Some(&Duration::from_secs(4).try_into()?))?,
                    0,
                    "timeout on generation {g}"
                );
            }
            let mut line = String::new();
            assert!(self.rx.read_line(&mut line)? > 0, "worker EOF");
            if line == "K\n" {
                continue;
            }
            assert!(line.starts_with(&format!("R\t{g}\t")), "{line:?}");
            assert!(
                line.ends_with(if complete { "\t1\n" } else { "\t0\n" }),
                "{line:?}"
            );
            return Ok(line.trim_end_matches('\n').to_owned());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.child.stdin.take();
        std::io::copy(&mut self.rx, &mut std::io::sink()).expect("drain worker output");
        self.child.wait().expect("reap worker");
    }
}

#[test]
fn hostile_display_survives_wire_and_real_zsh_with_exact_width() -> Result {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    let mut s = Session::new(
        r#"
schema_version=2
directory.disabled=true
character.disabled=true
[[module]]
name="literal"
values.value=[{env="TEXT"}]
"#,
    )?;
    let prefix = r"$(touch marker) `touch marker` %F{red} $HOME \ \n ";
    let hostile = format!("{prefix}\x1b[31m\t\r\n\u{202e}\u{61c}\u{200f} 🦀 日本 e\u{301}");
    let expected =
        format!("{prefix}\\u{{1b}}[31m\\t\\r\\n\\u{{202e}}\\u{{61c}}\\u{{200f}} 🦀 日本 e\u{301}");
    let width: usize = expected.graphemes(true).map(UnicodeWidthStr::width).sum();
    s.snapshot(1, &[("TEXT", &hostile)])?;
    let first = s.frame(1, true)?;
    assert!(first.contains(r"%1<<\\$%<<"));
    s.send(&format!("L\t1\t{width}\tmain\n"))?;
    assert_eq!(first, s.frame(1, true)?);
    let zsh = Command::new("zsh")
        .args([
            "-fc",
            r#"
wide=日
for LC_ALL in C.UTF-8 en_US.UTF-8; do (( ${(m)#wide} == 2 )) && break; done
zmodload zsh/zle
eval "$("$CAP" init zsh)" || exit 1
setopt extendedglob
_CAPSULE_GENERATION=1
for mode in off on; do
    if [[ $mode == on ]]; then setopt promptsubst; else unsetopt promptsubst; fi
    _CAPSULE_PROMPT_SUBST=${options[promptsubst]}
    _capsule_frame "$FRAME"
    if [[ $mode == on ]]; then [[ $PROMPT == '${_CAPSULE_RENDERED}' ]] || exit 2; fi
    for prompt in "$PROMPT" "$_CAPSULE_RENDERED"; do
        print -v expanded -Pr -- "$prompt"
        shown=${expanded//$'\e'\[[0-9;]#m}
        first=${shown%%$'\n'*}
        print -rn -- "$shown"$'\0'${(m)#first}$'\0'
    done
done
"#,
        ])
        .current_dir(&s.home)
        .env("CAP", BIN)
        .env("FRAME", first)
        .output()?;
    assert!(
        zsh.status.success(),
        "{:?}",
        String::from_utf8_lossy(&zsh.stderr)
    );
    assert!(!s.home.join("marker").exists());
    assert_eq!(
        String::from_utf8(zsh.stdout)?,
        format!("{expected}\n \0{width}\0").repeat(4)
    );
    s.snapshot(2, &[("TEXT", "👩🏽‍💻語xyz")])?;
    assert!(s.frame(2, true)?.contains("👩🏽‍💻語xyz"));
    s.send("L\t2\t3\tmain\n")?;
    assert!(s.frame(2, true)?.contains("👩🏽‍💻…"));
    Ok(())
}

#[test]
fn preset_detects_node_and_arbitrates_context() -> Result {
    let preset = include_str!("../../../examples/config.toml");
    let mut s = Session::new(preset)?;
    s.write("package.json", "{}")?;
    s.write(".nvmrc", "  22  \n")?;
    s.tool("node", "printf 'v22.9.1\\n'")?;
    s.snapshot(
        1,
        &[
            ("IN_NIX_SHELL", "pure"),
            ("AWS_PROFILE", "team"),
            ("AWS_REGION", ""),
            ("AWS_DEFAULT_REGION", "no"),
        ],
    )?;
    let initial = s.frame(1, false)?;
    assert!(initial.contains("team ()") && !initial.contains("nix (pure)"));
    assert!(s.frame(1, true)?.contains("v22.9.1 (requested 22)"));
    fs::remove_file(s.home.join("package.json"))?;
    s.snapshot(2, &[("IN_NIX_SHELL", "pure")])?;
    assert!(s.frame(2, true)?.contains("nix (pure)"));
    Ok(())
}

#[test]
fn fallback_distinguishes_absent_from_empty_and_deduplicates_argv() -> Result {
    let mut s = Session::new(
        r#"
schema_version=2
directory.disabled=true
color_map.cyan=96
connectors.style.dimmed=true
time={disabled=false,format='HH:MM'}
character.vicmd={glyph='V',style={fg='yellow'}}
[[module]]
name='test'
when.env=['missing','EMPTY']
when.files=['absent','version']
connector='using'
icon='>'
style={fg='cyan',bold=false}
format='{{{[}{a}|{b}|{c}|{d}|{e}{]}[ {f}[/{g}]]'
[module.values]
a=[{env='EMPTY'},{command=['bad']}]
b=[{env='MISSING'},{file='version'}]
c=[{env='X',regex='()x'},{command=['bad']}]
d=[{env='X',regex='(z)?x'},{command=['fail']},{command=['good']}]
e=[{command=['good'],regex='ok(\d+)'}]
f=[{env='X'}]
g=[{env='MISSING'}]
[[module]]
name='tied'
arbitration={group='pick',priority=5}
values.value=[{command=['good']}]
[[module]]
name='later'
arbitration={group='pick',priority=5}
slot='line2'
format='loser'
values={}
[[module]]
name='skip'
when.files=['nope']
values.value=[{command=['bad']}]
"#,
    )?;
    s.tool("bad", "touch unexpected")?;
    s.tool("fail", "exit 7")?;
    s.tool("good", "printf x >> calls; printf 'ok42\\n'")?;
    s.write("version", " file  \n")?;
    s.snapshot(1, &[("EMPTY", ""), ("X", "x")])?;
    assert!(!s.frame(1, false)?.contains("ok42"));
    let line = s.frame(1, true)?;
    assert!(line.contains("\x1b[96m%}{[|file||ok42|42] x"), "{line:?}");
    assert!(line.contains("\x1b[2m%}using") && !line.contains("loser"));
    assert_eq!(fs::read(s.home.join("calls"))?, b"x");
    assert!(!s.home.join("unexpected").exists());
    s.send("L\t1\t150\tvicmd\n")?;
    assert!(s.frame(1, true)?.contains("\x1b[33m%}V"));
    Ok(())
}

#[test]
fn retained_display_is_invalidated_by_head_state_and_snapshot() -> Result {
    let mut s = Session::new(
        r#"
schema_version=2
git.icon=""
[[module]]
name="tool"
values.value=[{command=["tool"]}]
[[module]]
name="context"
values.value=[{env="CONTEXT"}]
"#,
    )?;
    s.tool("tool", "printf x >> count; cat version")?;
    s.tool("git", "printf '1 .M N... a\\n? new\\n'")?;
    s.write(".git", "gitdir: private\n")?;
    fs::create_dir(s.home.join("private"))?;
    s.write("private/HEAD", "ref: refs/heads/master\n")?;
    s.write("version", "first-version")?;
    s.snapshot(1, &[("CONTEXT", "first-context")])?;
    let a = s.frame(1, false)?;
    assert!(a.contains("master") && a.contains("first-context") && !a.contains("[!?]"));
    let a = s.frame(1, true)?;
    assert!(a.contains("first-version") && a.contains("[!?]"));
    s.write("version", "second-version")?;
    s.again(2)?;
    let b = s.frame(2, false)?;
    assert!(
        b.contains("first-version")
            && b.contains("[!?]")
            && b.contains("2s")
            && b.contains("\x1b[31m%}❯")
    );
    assert!(s.frame(2, true)?.contains("second-version"));
    s.send("L\t2\t100\tvicmd\n")?;
    assert!(s.frame(2, true)?.contains("❮"));
    assert_eq!(fs::read(s.home.join("count"))?, b"xx");

    s.write("private/HEAD", "ref: refs/heads/switched\n")?;
    s.again(3)?;
    let c = s.frame(3, false)?;
    assert!(
        c.contains("switched")
            && !c.contains("[!?]")
            && !c.contains("-version")
            && c.contains("first-context"),
        "{c:?}"
    );
    s.frame(3, true)?;
    fs::create_dir(s.home.join("private/rebase-merge"))?;
    s.write("private/rebase-merge/msgnum", "3")?;
    s.write("private/rebase-merge/end", "5")?;
    s.again(4)?;
    let d = s.frame(4, false)?;
    assert!(d.contains("(REBASING 3/5)") && !d.contains("[!?]"));
    s.frame(4, true)?;
    s.write("private/HEAD", &"a".repeat(64))?;
    s.again(5)?;
    let detached = s.frame(5, false)?;
    assert!(
        detached.contains("HEAD ")
            && detached.contains("(aaaaaaa)")
            && !detached.contains("switched")
    );
    s.frame(5, true)?;
    s.snapshot(6, &[("CONTEXT", "updated-context")])?;
    let e = s.frame(6, false)?;
    assert!(e.contains("updated-context") && !e.contains("[!?]") && !e.contains("second-version"));
    s.frame(6, true)?;
    Ok(())
}

#[test]
fn invalid_reload_warns_once_and_retains_plan_until_valid_change() -> Result {
    use std::io::Read;
    let config = "schema_version=2\n[[module]]\nname='a'\nformat='old={value}'\nvalues.value=[{command=['echo','tool']}]\n";
    let mut s = Session::new(config)?;
    s.snapshot(1, &[])?;
    s.frame(1, false)?;
    assert!(s.frame(1, true)?.contains("old=tool"));
    for (i, invalid) in [
        "invalid = [",
        "schema_version=1",
        "schema_version=2\ngit.unknown=true",
        "schema_version=2\ncolor_map.red=88",
    ]
    .into_iter()
    .enumerate()
    {
        s.write("config/capsule/config.toml", invalid)?;
        for g in [2 + i as u64 * 2, 3 + i as u64 * 2] {
            s.again(g)?;
            assert!(s.frame(g, false)?.contains("old=tool"));
            assert!(s.frame(g, true)?.contains("old=tool"));
        }
    }
    s.write(
        "config/capsule/config.toml",
        &config.replace("old", "renewed"),
    )?;
    s.again(10)?;
    assert!(!s.frame(10, false)?.contains("old=tool"));
    assert!(s.frame(10, true)?.contains("renewed=tool"));
    s.child.stdin.take();
    assert!(s.child.wait()?.success());
    let mut warnings = String::new();
    s.child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut warnings)?;
    assert_eq!(warnings.lines().count(), 4, "{warnings:?}");
    Ok(())
}

fn until(mut ready: impl FnMut() -> bool) -> Result {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "process did not reach the required state"
        );
        poll(&mut [], Some(&Duration::from_millis(5).try_into()?))?;
    }
    Ok(())
}

#[test]
fn cleanup_reaches_descendants_even_when_the_leader_has_exited() -> Result {
    use rustix::process::{Pid, Signal, kill_process, test_kill_process};
    let config = r#"
schema_version=2
[[module]]
name='job'
when.env=['MODE']
values.value=[{command=['/bin/sh','-c','''
sleep 30 &
printf "%s" "$!" > descendant
case "$MODE" in
    exit) printf done ;;
    overflow) head -c 65537 /dev/zero; wait ;;
    *) wait ;;
esac
''']},{env='FALLBACK'}]
"#;
    for mode in [
        "exit", "timeout", "overflow", "cancel", "eof", "term", "hup",
    ] {
        let mut s = Session::new(config)?;
        s.snapshot(1, &[("MODE", mode), ("FALLBACK", "missing")])?;
        s.frame(1, false)?;
        let path = s.home.join("descendant");
        until(|| fs::read_to_string(&path).is_ok_and(|text| !text.is_empty()))?;
        let pid = fs::read_to_string(path)?;
        let descendant = Pid::from_raw(pid.parse()?).ok_or("missing child pid")?;
        match mode {
            "exit" => assert!(s.frame(1, true)?.contains("done")),
            "timeout" | "overflow" => assert!(s.frame(1, true)?.contains("missing")),
            "cancel" => {
                s.snapshot(2, &[])?;
                s.frame(2, true)?;
            }
            _ => {
                if mode == "eof" {
                    s.child.stdin.take();
                } else {
                    kill_process(
                        Pid::from_raw(s.child.id() as i32).unwrap(),
                        if mode == "term" {
                            Signal::TERM
                        } else {
                            Signal::HUP
                        },
                    )?;
                }
                until(|| s.child.try_wait().unwrap().is_some())?;
                assert!(s.child.wait()?.success());
            }
        }
        until(|| {
            test_kill_process(descendant) == Err(rustix::io::Errno::SRCH)
                || (cfg!(target_os = "linux")
                    && fs::read_to_string(format!("/proc/{pid}/stat"))
                        .is_ok_and(|s| s.contains(") Z ")))
        })?;
    }
    Ok(())
}

#[test]
fn command_limit_and_generation_deadline_bound_pending_work() -> Result {
    let mut config = String::from(
        "schema_version=2\n[[module]]\nname='jobs'\nformat='commands[ {v0}]'\n[module.values]\n",
    );
    for i in 0..16 {
        config.push_str(&format!("v{i}=[{{command=['/bin/sh','-c','echo {i} >> starts; sleep 10']}},{{command=['/bin/sh','-c','echo retry{i} >> starts; sleep 10']}}]\n"));
    }
    let mut s = Session::new(&config)?;
    let start = Instant::now();
    s.snapshot(1, &[])?;
    s.frame(1, false)?;
    let count = || {
        fs::read_to_string(s.home.join("starts"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    until(|| count() >= 4)?;
    assert_eq!(count(), 4);
    assert!(s.frame(1, true)?.contains("commands"));
    assert!(
        start.elapsed() >= Duration::from_millis(1900) && start.elapsed() < Duration::from_secs(3)
    );
    let n = fs::read_to_string(s.home.join("starts"))?.lines().count();
    assert!((12..=16).contains(&n), "{n}");
    Ok(())
}

#[test]
fn partial_snapshot_requires_credit_and_redraw_never_reacquires() -> Result {
    let mut s = Session::new(
        r#"
schema_version=2
[[module]]
name="bytes"
values.value=[{command=["/bin/sh","-c",'printf x >> calls; printf "%s" "$RAW"']}]
"#,
    )?;
    let payload = format!(
        "{0}\0HOME\0{0}\0XDG_CONFIG_HOME\0{0}/config\0PAD\0{1}\0RAW\0literal\nline\r\t\\tail",
        s.home.display(),
        "a".repeat(100000)
    );
    s.send(&format!(
        "S\t1\t1\t0\t\t120\tmain\t{}\n{}",
        payload.len(),
        &payload[..4096]
    ))?;
    let mut credit = String::new();
    s.rx.read_line(&mut credit)?;
    assert_eq!(credit, "K\n");
    s.send(&format!("{}L\t1\t120\tvicmd\n", &payload[4096..]))?;
    s.frame(1, false)?;
    let l = s.frame(1, false)?;
    assert!(l.contains("❮"));
    let done = s.frame(1, true)?;
    assert!(done.contains("literal") && done.contains("tail") && done.contains("❮"));
    s.send("L\t0\t30\tmain\nL\t1\t40\tmain\n")?;
    assert!(s.frame(1, true)?.contains("❯"));
    assert_eq!(fs::read(s.home.join("calls"))?, b"x");
    Ok(())
}

#[test]
fn real_zsh_sends_differential_frames_and_counts_bytes() -> Result {
    let s = Session::new("schema_version=2")?;
    let out = Command::new("zsh")
        .args([
            "-fc",
            r#"
zmodload zsh/zle
eval "$("$CAP" init zsh)" || exit 1
exec {_CAPSULE_FD_IN}>frames
export TRICK=$'字\\\t\r\n' EMPTY=""
COLUMNS=89
_capsule_finalize_prompt
_capsule_finalize_prompt
COLUMNS=53
_capsule_redraw
export TRICK=modified
_capsule_finalize_prompt
_capsule_cleanup_fds
"#,
        ])
        .current_dir(&s.home)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &s.home)
        .env("CAP", BIN)
        .output()?;
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(s.home.join("frames"))?;
    let mut rest = bytes.as_slice();
    for expected in [
        "S\t1\t1\t0\t\t89\tmain",
        "G\t2\t1\t0\t\t89\tmain",
        "L\t2\t53\tmain",
        "S\t3\t2\t0\t\t53\tmain",
    ] {
        let end = rest.iter().position(|&b| b == b'\n').unwrap();
        let header = std::str::from_utf8(&rest[..end])?;
        rest = &rest[end + 1..];
        if expected.starts_with('S') {
            let (head, n) = header.rsplit_once('\t').unwrap();
            assert_eq!(head, expected);
            let (payload, more) = rest.split_at(n.parse()?);
            let mut fields = payload.split(|b| *b == 0);
            assert_eq!(fields.next(), Some(s.home.as_os_str().as_encoded_bytes()));
            let mut values = std::collections::HashMap::new();
            while let Some(key) = fields.next() {
                values.insert(key, fields.next().unwrap());
            }
            assert_eq!(values[b"EMPTY".as_slice()], b"");
            let trick = if head.starts_with("S\t1") {
                "字\\\t\r\n"
            } else {
                "modified"
            };
            assert_eq!(values[b"TRICK".as_slice()], trick.as_bytes());
            rest = more;
        } else {
            assert_eq!(header, expected)
        }
    }
    assert!(rest.is_empty());
    Ok(())
}

#[test]
fn oversized_or_truncated_frames_stop_the_worker() -> Result {
    for data in [
        "S\t1\t1\t0\t\t80\tmain\t262145\n".to_owned(),
        "x".repeat(524_289),
        "S\t1\t1\t0\t\t80\tmain\t100\nshort".to_owned(),
    ] {
        let mut s = Session::new("schema_version=2")?;
        s.send(&data)?;
        if data.contains("100\n") {
            s.child.stdin.take();
        }
        until(|| s.child.try_wait().unwrap().is_some())?;
        assert!(!s.child.wait()?.success());
    }
    Ok(())
}

#[test]
fn stalled_output_pauses_input_and_resumes_queued_redraws_in_order() -> Result {
    let mut s = Session::new(
        r#"
schema_version = 2
directory.disabled = true
[[module]]
name = "large"
values.value = [{env = "TEXT"}]
[[module]]
name = "probe"
when.env = ["PROBE"]
values.value = [{command = ["/bin/sh", "-c", "printf ok > started; printf ready"]}]
"#,
    )?;
    s.snapshot(1, &[("TEXT", &"\\".repeat(2048))])?;
    s.frame(1, true)?;
    s.send(&"L\t1\t3000\tmain\n".repeat(64))?;
    s.snapshot(2, &[("PROBE", "yes")])?;
    assert!(s.frame(1, true)?.len() > 20_000);
    poll(&mut [], Some(&Duration::from_millis(150).try_into()?))?;
    assert!(!s.home.join("started").exists());
    for _ in 1..64 {
        assert!(s.frame(1, true)?.len() > 20_000);
    }
    s.frame(2, false)?;
    assert!(s.frame(2, true)?.contains("ready"));
    assert_eq!(fs::read(s.home.join("started"))?, b"ok");
    Ok(())
}

#[test]
fn fresh_invalid_config_uses_defaults_and_removal_restores_them() -> Result {
    use std::io::Read;
    let mut s = Session::new("schema_version=1")?;
    s.snapshot(1, &[])?;
    assert!(s.frame(1, true)?.contains("❯"));
    let config = "config/capsule/config.toml";
    s.write(config, "schema_version=2\ncharacter.glyph='VALID'")?;
    s.again(2)?;
    assert!(s.frame(2, true)?.contains("VALID"));
    for (g, data) in [(3, vec![0xff]), (4, vec![b' '; 65_537])] {
        fs::write(s.home.join(config), data)?;
        s.again(g)?;
        assert!(s.frame(g, true)?.contains("VALID"));
    }
    fs::remove_file(s.home.join(config))?;
    s.again(5)?;
    assert!(s.frame(5, true)?.contains("❯"));
    s.child.stdin.take();
    assert!(s.child.wait()?.success());
    let mut error = String::new();
    s.child.stderr.take().unwrap().read_to_string(&mut error)?;
    assert!(
        error.contains("schema_version") && error.contains("UTF-8") && error.contains("65536"),
        "{error}"
    );
    Ok(())
}

#[test]
fn failed_argv_is_shared_within_one_generation_and_retried_on_the_next() -> Result {
    let mut s = Session::new(
        r#"
schema_version=2
git.disabled=true
[[module]]
name='first'
values.value=[{command=['fail','$(touch marker)']},{file='version'}]
[[module]]
name='second'
values.value=[{command=['fail','$(touch marker)']},{env='FALLBACK'}]
"#,
    )?;
    fs::create_dir(s.home.join(".git"))?;
    s.write(".git/HEAD", "ref: refs/heads/hidden\n")?;
    s.tool("git", "touch unexpected")?;
    s.tool("fail", "printf '%s' \"$1\" >> calls; exit 1")?;
    s.write("version", "file-value")?;
    s.snapshot(1, &[("FALLBACK", "alternate")])?;
    for g in 1..=2 {
        if g == 2 {
            s.send("G\t3\t99\t0\t\t120\tmain\nL\t3\t40\tvicmd\n")?;
            s.again(2)?;
        }
        s.frame(g, false)?;
        let done = s.frame(g, true)?;
        assert!(
            done.contains("file-value") && done.contains("alternate") && !done.contains("hidden")
        );
        assert_eq!(
            fs::read_to_string(s.home.join("calls"))?,
            "$(touch marker)".repeat(g as usize)
        );
    }
    assert!(!s.home.join("marker").exists() && !s.home.join("unexpected").exists());
    Ok(())
}

#[test]
fn relative_and_empty_path_entries_never_select_cwd_executables() -> Result {
    let mut s = Session::new("schema_version=2")?;
    fs::create_dir(s.home.join(".git"))?;
    fs::create_dir(s.home.join("rel"))?;
    fs::create_dir(s.home.join("opt"))?;
    s.write(".git/HEAD", "ref: refs/heads/main\n")?;
    for dir in [&s.home, &s.home.join("rel")] {
        for name in ["git", "tool", "cwd-only"] {
            let p = dir.join(name);
            fs::write(&p, "#!/bin/sh\ntouch unexpected\n")?;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?;
        }
    }
    s.tool(
        "git",
        "printf '# branch.head main\n1 .M N... 100644 100644 100644 0 0 file\n'",
    )?;
    s.tool("tool", "printf trusted-tool")?;
    s.tool("abs-tool", "printf abs-tool")?;
    let abs = s.home.join("opt/abs-tool");
    fs::rename(s.home.join("bin/abs-tool"), &abs)?;
    s.write(
        "config/capsule/config.toml",
        &format!(
            "schema_version=2\n\
             [[module]]\nname='bare'\nvalues.value=[{{command=['tool']}}]\n\
             [[module]]\nname='abs'\nvalues.value=[{{command=['{}']}}]\n\
             [[module]]\nname='missing'\nvalues.value=[{{command=['cwd-only']}},{{env='FALLBACK'}}]\n",
            abs.display()
        ),
    )?;
    let send_path = |s: &mut Session, g: u64, path: &str| -> Result {
        let payload = format!(
            "{0}\0HOME\0{0}\0XDG_CONFIG_HOME\0{0}/config\0FALLBACK\0safe-fallback\0PATH\0{path}",
            s.home.display()
        );
        s.send(&format!(
            "S\t{g}\t{g}\t0\t\t240\tmain\t{}\n{payload}",
            payload.len()
        ))
    };
    let path = format!("::.:rel:{}/bin:/usr/bin:/bin:", s.home.display());
    send_path(&mut s, 1, &path)?;
    let pending = s.frame(1, false)?;
    assert!(pending.contains("main") && pending.contains("safe-fallback"));
    let done = s.frame(1, true)?;
    for expected in ["main", "[!]", "trusted-tool", "abs-tool", "safe-fallback"] {
        assert!(done.contains(expected), "{done}");
    }
    send_path(&mut s, 2, "")?;
    assert!(s.frame(2, false)?.contains("safe-fallback"));
    let empty_path = s.frame(2, true)?;
    assert!(
        empty_path.contains("main")
            && empty_path.contains("abs-tool")
            && empty_path.contains("safe-fallback")
            && !empty_path.contains("[!]")
            && !empty_path.contains("trusted-tool"),
        "{empty_path}"
    );
    assert!(!s.home.join("unexpected").exists());
    Ok(())
}

#[test]
fn module_files_reject_symlinks_while_config_follows_them() -> Result {
    use std::os::unix::fs::symlink;
    let mut s = Session::new("schema_version=2")?;
    let cfg = s.home.join("config/capsule/config.toml");
    fs::remove_file(&cfg)?;
    fs::create_dir(s.home.join("dotfiles"))?;
    let real_cfg = s.home.join("dotfiles/capsule.toml");
    fs::write(
        &real_cfg,
        r#"
schema_version=2
character.glyph="SYMLINK_CFG"
[[module]]
name="node"
when.files=["package.json"]
values.value=[{file=".node-version"},{file="sub/version"},{file=".nvmrc"}]
[[module]]
name="cond"
when.files=["linked-marker"]
format="LEAK_COND"
values={}
"#,
    )?;
    symlink(&real_cfg, &cfg)?;
    fs::create_dir(s.home.join("outside"))?;
    s.write("outside/secret", "SECRET_TOKEN\n")?;
    s.write("outside/version", "OUTSIDE_SECRET\n")?;
    symlink(s.home.join("outside/secret"), s.home.join("package.json"))?;
    symlink(s.home.join("outside/secret"), s.home.join(".node-version"))?;
    symlink(s.home.join("outside"), s.home.join("sub"))?;
    symlink(s.home.join("outside/secret"), s.home.join("linked-marker"))?;
    s.write(".nvmrc", "22.11.0\n")?;

    s.snapshot(1, &[])?;
    let first = s.frame(1, true)?;
    assert!(
        first.contains("SYMLINK_CFG")
            && !first.contains("22.11.0")
            && !first.contains("SECRET")
            && !first.contains("LEAK_COND"),
        "{first}"
    );

    fs::remove_file(s.home.join("package.json"))?;
    s.write("package.json", "{}")?;
    s.again(2)?;
    let second = s.frame(2, true)?;
    assert!(
        second.contains("SYMLINK_CFG")
            && second.contains("22.11.0")
            && !second.contains("SECRET")
            && !second.contains("LEAK_COND"),
        "{second}"
    );
    Ok(())
}
