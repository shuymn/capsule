#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
};

const INIT: &str = include_str!("../src/init.zsh");
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn spawn_zsh(script: &str, home: &std::path::Path) -> Result<Child> {
    Ok(Command::new("zsh")
        .args(["-f", "-c", script])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").ok_or("missing PATH")?)
        .env("HOME", home)
        .env("ZDOTDIR", home)
        .env("CAPSULE_TEST_BIN", env!("CARGO_BIN_EXE_capsule"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?)
}

fn run_zsh(script: &str) -> Result {
    let home = tempfile::tempdir()?;
    let result = Command::new("zsh")
        .args(["-f", "-c", script])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").ok_or("missing PATH")?)
        .env("HOME", home.path())
        .env("ZDOTDIR", home.path())
        .output()?;
    assert!(
        result.status.success(),
        "zsh failed ({}): {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

struct Frame {
    fields: Vec<String>,
    payload: Vec<u8>,
}

impl Frame {
    fn cwd(&self) -> &[u8] {
        self.payload.split(|b| *b == 0).next().expect("cwd")
    }

    fn exported(&self, key: &[u8]) -> Option<&[u8]> {
        let mut fields = self.payload.split(|b| *b == 0).skip(1);
        while let Some(name) = fields.next() {
            let value = fields.next()?;
            if name == key {
                return Some(value);
            }
        }
        None
    }
}

fn line(out: &mut impl BufRead) -> Result<String> {
    let mut line = String::new();
    assert!(out.read_line(&mut line)? > 0, "unexpected shell EOF");
    Ok(line.trim_end_matches('\n').to_owned())
}

fn request(out: &mut impl BufRead) -> Result<Frame> {
    let fields: Vec<_> = line(out)?.split('\t').map(String::from).collect();
    let mut payload = Vec::new();
    match fields[0].as_str() {
        "S" => {
            assert_eq!(fields.len(), 8);
            payload.resize(fields[7].parse()?, 0);
            out.read_exact(&mut payload)?;
        }
        "G" => assert_eq!(fields.len(), 7),
        _ => return Err("expected a generation".into()),
    }
    Ok(Frame { fields, payload })
}

fn functions() -> String {
    format!(
        "zle() {{ :; }}\n{}\nzmodload zsh/system\nzmodload zsh/zselect\n\
        typeset -gi ERRNO=0 _CAPSULE_GENERATION=2 _CAPSULE_FD_IN=0 _CAPSULE_FD_OUT=0\n\
        typeset -g _CAPSULE_RX='' _CAPSULE_TX='' _CAPSULE_PENDING='' _CAPSULE_FALLBACK=fallback _CAPSULE_PROMPT_SUBST=off _CAPSULE_RENDERED=unchanged\n\
        PROMPT=unchanged\n",
        INIT.replace("\n_capsule_init\n", "\n")
    )
}

#[test]
fn responses_must_match_exact_generation() -> Result {
    let script = format!(
        "{}\n\
        _capsule_frame $'R\\t1\\tstale\\tcharacter\\t1'\n\
        [[ $PROMPT == unchanged ]] || exit 11\n\
        _capsule_frame $'R\\t3\\tfuture\\tcharacter\\t1'\n\
        [[ $PROMPT == unchanged ]] || exit 12\n\
        _capsule_frame $'R\\t2\\tcurrent\\tcharacter\\t1'\n\
        [[ $PROMPT == $'current\\ncharacter ' ]]",
        functions()
    );
    run_zsh(&script)
}

#[test]
fn unchanged_display_skips_redraw_but_restores_fallback() -> Result {
    let script = format!(
        "{}\n\
        for _CAPSULE_PROMPT_SUBST in off on; do\n\
            PROMPT=$_CAPSULE_FALLBACK\n\
            _CAPSULE_CHANGED=0\n\
            _capsule_frame $'R\\t2\\tcurrent\\tcharacter\\t0'\n\
            (( _CAPSULE_CHANGED == 1 )) || exit 11\n\
            original=$PROMPT\n\
            _CAPSULE_CHANGED=0\n\
            _capsule_frame $'R\\t2\\tcurrent\\tcharacter\\t1'\n\
            (( _CAPSULE_CHANGED == 0 )) || exit 12\n\
            [[ $PROMPT == $original ]] || exit 13\n\
            PROMPT=$_CAPSULE_FALLBACK\n\
            _capsule_frame $'R\\t2\\tcurrent\\tcharacter\\t1'\n\
            (( _CAPSULE_CHANGED == 1 )) || exit 14\n\
            [[ $PROMPT == $original ]] || exit 15\n\
            _CAPSULE_CHANGED=0\n\
            _capsule_frame $'R\\t2\\tupdated\\tcharacter\\t1'\n\
            (( _CAPSULE_CHANGED == 1 )) || exit 16\n\
            [[ $_CAPSULE_RENDERED == $'updated\\ncharacter ' ]] || exit 17\n\
        done",
        functions()
    );
    run_zsh(&script)
}

#[test]
fn preserved_hooks_keep_options_order_and_continue_after_nonzero_returns() -> Result {
    let script = format!(
        "precmd_functions=(first missing_hook last)\n\
        first() {{ first_status=$?; setopt promptsubst; order+=first; return $hook_status; }}\n\
        last() {{ last_status=$?; order+=last; return 0; }}\n\
        {INIT}\n\
        _capsule_finalize_prompt() {{ finalized=1; }}\n{}",
        r#"
for hook_status in 0 7; do
    unsetopt promptsubst
    order='' finalized=0
    (exit 9)
    _capsule_run_precmd_hooks
    actual=$?
    [[ $actual == 0 && $finalized == 1 && ${options[promptsubst]} == on ]] || exit 10
    [[ $order == firstlast ]] || exit 11
    [[ $first_status == 9 && $last_status == 9 ]] || exit 12
done
"#
    );
    run_zsh(&script)
}

#[test]
fn retained_prompt_tracks_user_hook_option_changes_before_a_response() -> Result {
    let home = tempfile::tempdir()?;
    let script = format!(
        "zle() {{ :; }}\n\
        precmd_functions=(user_precmd)\n\
        user_precmd() {{ if [[ $next_subst == on ]]; then setopt promptsubst; else unsetopt promptsubst; fi; }}\n\
        {INIT}\nzmodload zsh/zselect\n{}",
        r#"
[[ ${precmd_functions[*]} == '_capsule_precmd _capsule_run_precmd_hooks' && ${_CAPSULE_PRECMD_HOOKS[*]} == user_precmd ]] || exit 9
exec {_CAPSULE_FD_OUT}<&0 {_CAPSULE_FD_IN}>/dev/null
command "$CAPSULE_TEST_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN || exit 10
unsetopt promptsubst
_CAPSULE_PROMPT_SUBST=off _CAPSULE_GENERATION=2
payload='$(touch "$HOME/dollar") `touch "$HOME/backtick"`'
expected=$payload$'\ncharacter '
_capsule_frame $'R\t2\t'"$payload"$'\tcharacter\t1'
[[ $PROMPT == "$expected" ]] || exit 11
_CAPSULE_CMD_START=''
_capsule_snapshot

next_subst=on
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 20; done
[[ ${options[promptsubst]} == on && $_CAPSULE_PROMPT_SUBST == on ]] || exit 12
expanded=$(print -P -r -- "$PROMPT")
[[ ! -e "$HOME/dollar" && ! -e "$HOME/backtick" ]] || exit 13
[[ $PROMPT == '${_CAPSULE_RENDERED}' && $expanded == "$expected" ]] || exit 14

next_subst=off
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 21; done
[[ ${options[promptsubst]} == off && $_CAPSULE_PROMPT_SUBST == off ]] || exit 15
expanded=$(print -P -r -- "$PROMPT")
[[ ! -e "$HOME/dollar" && ! -e "$HOME/backtick" ]] || exit 16
[[ $PROMPT == "$expected" && $expanded == "$expected" ]] || exit 17

for preserved in "$_CAPSULE_FALLBACK" 'custom'; do
    PROMPT=$preserved
    setopt promptsubst
    _capsule_finalize_prompt
    [[ $PROMPT == "$preserved" ]] || exit 22
    unsetopt promptsubst
    _capsule_finalize_prompt
    [[ $PROMPT == "$preserved" ]] || exit 23
done
PROMPT=$_CAPSULE_RENDERED
print -r -- "SAFE $_CAPSULE_GENERATION"

zselect -r $_CAPSULE_FD_OUT -t 300 || exit 18
_capsule_async_callback
[[ $PROMPT == $'updated\ncharacter ' ]] || exit 19
print -r -- COMPLETE
"#
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut input = child.stdin.take().ok_or("missing stdin")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?).lines();
    let safe = output.next().transpose()?.ok_or("missing safe marker")?;
    let generation = safe.strip_prefix("SAFE ").ok_or("unexpected safe marker")?;
    input.write_all(format!("R\t{generation}\tupdated\tcharacter\t1\n").as_bytes())?;
    assert_eq!(output.next().transpose()?.as_deref(), Some("COMPLETE"));
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn user_hooks_finish_before_snapshot_and_first_revalidation_retains_display() -> Result {
    let home = tempfile::tempdir()?;
    let cwd = home.path().join("other");
    std::fs::create_dir(&cwd)?;
    let script = format!(
        "zle() {{ :; }}\n\
        precmd_functions=(user_precmd)\n\
        user_precmd() {{\n\
            if [[ -n $next_cwd ]]; then cd -- \"$next_cwd\"; next_cwd=''; fi\n\
            export CAP_LATE=$PWD\n\
        }}\n\
        {INIT}\nzmodload zsh/zselect\n{}",
        r#"
cd -- "$HOME"
export CAP_LATE=before
_capsule_snapshot
exec {_CAPSULE_FD_OUT}<&0 {_CAPSULE_FD_IN}>&1
command "$CAPSULE_TEST_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN || exit 10
next_cwd=$HOME/other
_CAPSULE_CMD_START=$((EPOCHREALTIME-3))
(exit 7)
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 11; done
print -r -- READY
zselect -r $_CAPSULE_FD_OUT -t 300 || exit 13
_capsule_async_callback
[[ $PROMPT == $'settled\ncharacter ' ]] || exit 14

true
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 15; done
[[ $PROMPT == $'settled\ncharacter ' ]] || exit 16
print -r -- RETAINED
"#
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut input = child.stdin.take().ok_or("missing stdin")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?);
    let first = request(&mut output)?;
    assert_eq!(&first.fields[..4], ["S", "1", "1", "7"]);
    assert!(first.fields[4].parse::<u64>()? >= 3000);
    assert_eq!(first.cwd(), cwd.as_os_str().as_encoded_bytes());
    assert_eq!(first.exported(b"CAP_LATE"), Some(first.cwd()));
    assert_eq!(line(&mut output)?, "READY");
    input.write_all(b"R\t1\tsettled\tcharacter\t1\n")?;
    let next = request(&mut output)?;
    assert_eq!(&next.fields[..5], ["G", "2", "1", "0", ""]);
    assert_eq!(line(&mut output)?, "RETAINED");
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn prompt_without_command_reports_shell_status_and_no_duration() -> Result {
    let home = tempfile::tempdir()?;
    let cwd = home.path().join("other");
    std::fs::create_dir(&cwd)?;
    let script = format!(
        "zle() {{ :; }}\n\
        precmd_functions=(user_precmd)\n\
        user_precmd() {{ if [[ -n $next_cwd ]]; then cd -- \"$next_cwd\"; next_cwd=''; fi; }}\n\
        {INIT}\n{}",
        r#"
cd -- "$HOME"
exec {_CAPSULE_FD_OUT}<&0 {_CAPSULE_FD_IN}>&1
command "$CAPSULE_TEST_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN || exit 10
_capsule_preexec
_CAPSULE_CMD_START=$((EPOCHREALTIME-3))
(exit 7)
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 11; done
next_cwd=$HOME/other
(exit 130)
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 12; done
_capsule_preexec
_CAPSULE_CMD_START=$((EPOCHREALTIME-2))
(exit 5)
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 13; done
"#
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?);
    let command = request(&mut output)?;
    let empty = request(&mut output)?;
    let next = request(&mut output)?;
    assert_eq!(&command.fields[..4], ["S", "1", "1", "7"]);
    assert!(command.fields[4].parse::<u64>()? >= 3000);
    assert_eq!(&empty.fields[..5], ["S", "2", "2", "130", ""]);
    assert_eq!(empty.cwd(), cwd.as_os_str().as_encoded_bytes());
    assert_eq!(&next.fields[..4], ["G", "3", "2", "5"]);
    assert!(next.fields[4].parse::<u64>()? >= 2000);
    assert_ne!(next.fields[4], command.fields[4]);
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn custom_prompt_survives_snapshot_invalidation_and_ready_responses() -> Result {
    let home = tempfile::tempdir()?;
    std::fs::create_dir(home.path().join("other"))?;
    let script = format!(
        "zle() {{ :; }}\n\
        precmd_functions=(user_precmd)\n\
        user_precmd() {{ export CAP_LATE=$PWD; PROMPT=custom; }}\n\
        {INIT}\nzmodload zsh/zselect\n{}",
        r#"
exec {_CAPSULE_FD_OUT}<&0 {_CAPSULE_FD_IN}>&1
command "$CAPSULE_TEST_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN || exit 10
cd -- "$HOME/other"
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 11; done
[[ $PROMPT == custom ]] || exit 12
print -r -- PRESERVED

zselect -r $_CAPSULE_FD_OUT -t 300 || exit 13
cd -- "$HOME"
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 14; done
[[ $PROMPT == custom && $_CAPSULE_RENDERED == $'updated\ncharacter ' ]] || exit 15

_capsule_cleanup_fds
_capsule_start_coproc() { started=1; }
for hook in "${precmd_functions[@]}"; do "$hook" >/dev/null || exit 16; done
[[ $PROMPT == custom && $started == 1 && $_CAPSULE_GENERATION == 3 ]] || exit 17
print -r -- COMPLETE
"#
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut input = child.stdin.take().ok_or("missing stdin")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?);
    assert_eq!(request(&mut output)?.fields[1], "1");
    assert_eq!(line(&mut output)?, "PRESERVED");
    input.write_all(b"R\t2\tupdated\tcharacter\t1\n")?;
    assert_eq!(request(&mut output)?.fields[1], "2");
    assert_eq!(line(&mut output)?, "COMPLETE");
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn failed_redraw_write_selects_fallback_after_transport_cleanup() -> Result {
    let script = format!(
        "{}\n\
        zle() {{ [[ $1 == reset-prompt ]] && redraw=1; }}\n\
        _CAPSULE_SNAPSHOT=/tmp _CAPSULE_LAST_COLS='' _CAPSULE_LAST_KEYMAP=''\n\
        _CAPSULE_FD_IN=999\n\
        _capsule_redraw\n\
        [[ $PROMPT == fallback ]] || exit 11\n\
        (( !_CAPSULE_FD_IN && !_CAPSULE_FD_OUT )) || exit 12\n\
        (( redraw == 1 )) || exit 13",
        functions()
    );
    run_zsh(&script)
}

#[test]
fn oversized_snapshot_omits_the_request_and_selects_fallback() -> Result {
    let script = format!(
        "{}\n\
        _capsule_async_callback() {{ :; }}\n\
        requests=$HOME/requests\n\
        exec {{_CAPSULE_FD_IN}}>$requests {{_CAPSULE_FD_OUT}}</dev/null\n\
        _capsule_snapshot\n\
        _capsule_finalize_prompt\n\
        [[ -s $requests && $PROMPT == unchanged ]] || exit 11\n\
        : >$requests\n\
        unsetopt multibyte\n\
        export BIG=字\n\
        _capsule_snapshot || exit 15\n\
        pad=$((261000 - ${{#_CAPSULE_SNAPSHOT}}))\n\
        BIG+=${{(l:$pad::x:)}}\n\
        _capsule_snapshot && (( ${{#_CAPSULE_SNAPSHOT}} == 261000 )) || exit 16\n\
        BIG+=x\n\
        _capsule_finalize_prompt\n\
        [[ ! -s $requests && -z $_CAPSULE_SNAPSHOT ]] || exit 12\n\
        (( !_CAPSULE_FD_IN && !_CAPSULE_FD_OUT )) || exit 13\n\
        [[ $PROMPT == fallback ]] || exit 14",
        functions()
    );
    run_zsh(&script)
}

#[test]
fn backpressured_frame_completes_before_the_newest_pending_request() -> Result {
    let script = format!(
        "{}\n\
        syswrite() {{\n\
            local -a fd count; zparseopts -D o:=fd c:=count\n\
            local -i written=$(( limit < ${{#1}} ? limit : ${{#1}} ))\n\
            print -rn -- \"${{1[1,written]}}\" >>$sent\n\
            : ${{(P)count[2]::=$written}}\n\
        }}\n\
        sent=$HOME/sent limit=2 _CAPSULE_FD_IN=9\n\
        for _CAPSULE_GENERATION in 1 2 3; do\n\
            _CAPSULE_SNAPSHOT=snapshot$_CAPSULE_GENERATION\n\
            _capsule_send S\n\
            if (( _CAPSULE_GENERATION == 1 )); then\n\
                IFS= read -rd '' first <$sent; first+=$_CAPSULE_TX\n\
            fi\n\
        done\n\
        newest=$_CAPSULE_PENDING limit=1000000\n\
        _capsule_flush\n\
        IFS= read -rd '' actual <$sent\n\
        [[ $first == S$'\\t'1$'\\t'*$'\\n'snapshot1 && $newest == S$'\\t'3$'\\t'*$'\\n'snapshot3 ]] || exit 11\n\
        [[ $actual == \"$first$newest\" ]] || exit 12",
        functions()
    );
    run_zsh(&script)
}

#[test]
fn partial_response_returns_before_the_remaining_bytes_arrive() -> Result {
    let home = tempfile::tempdir()?;
    let script = format!(
        "{}\n\
        exec {{_CAPSULE_FD_OUT}}<&0\n\
        command \"$CAPSULE_TEST_BIN\" fd-config <&$_CAPSULE_FD_OUT >/dev/null || exit 10\n\
        zselect -r $_CAPSULE_FD_OUT -t 300 || exit 11\n\
        _capsule_async_callback\n\
        [[ $PROMPT == unchanged && $_CAPSULE_RX == $'R\\t2\\tcur' ]] || exit 12\n\
        print -r -- PARTIAL\n\
        zselect -r $_CAPSULE_FD_OUT -t 300 || exit 13\n\
        _capsule_async_callback\n\
        [[ $PROMPT == $'current\\ncharacter ' ]] || exit 14\n\
        print -r -- COMPLETE\n",
        functions()
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut input = child.stdin.take().ok_or("missing stdin")?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?).lines();
    input.write_all(b"R\t2\tcur")?;
    assert_eq!(output.next().transpose()?.as_deref(), Some("PARTIAL"));
    input.write_all(b"rent\tcharacter\t1\n")?;
    assert_eq!(output.next().transpose()?.as_deref(), Some("COMPLETE"));
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn exported_nul_truncates_and_keymap_normalizes_to_wire_tokens() -> Result {
    let home = tempfile::tempdir()?;
    let script = format!(
        "zle() {{ :; }}\n{INIT}\n{}",
        r#"
cd -- "$HOME"
unsetopt multibyte
export WITH_NUL=$'visible\0HIDDEN_KEY\0hidden_val'
export LEADING_NUL=$'\0ignored'
export RAW_BYTES=$'\xff\xfe'
KEYMAP=$'custom\tbad\n\xff'
COLUMNS=90
exec {_CAPSULE_FD_OUT}<&0 {_CAPSULE_FD_IN}>&1
command "$CAPSULE_TEST_BIN" fd-config <&$_CAPSULE_FD_OUT >&$_CAPSULE_FD_IN || exit 10
_capsule_finalize_prompt
KEYMAP=viins
_capsule_redraw
KEYMAP=vicmd
_capsule_redraw
"#
    );
    let mut child = spawn_zsh(&script, home.path())?;
    let mut output = BufReader::new(child.stdout.take().ok_or("missing stdout")?);
    let first = request(&mut output)?;
    assert_eq!(first.fields[0], "S");
    assert_eq!(first.fields[5], "90");
    assert_eq!(first.fields[6], "main");
    assert_eq!(first.payload.split(|&b| b == 0).count() % 2, 1);
    assert_eq!(first.exported(b"WITH_NUL"), Some(b"visible".as_slice()));
    assert_eq!(first.exported(b"LEADING_NUL"), Some(b"".as_slice()));
    assert_eq!(first.exported(b"RAW_BYTES"), Some(b"\xff\xfe".as_slice()));
    assert_eq!(first.exported(b"HIDDEN_KEY"), None);
    assert_eq!(line(&mut output)?, "L\t1\t90\tvicmd");
    let mut trailing = String::new();
    assert_eq!(output.read_line(&mut trailing)?, 0);
    assert!(child.wait()?.success());
    Ok(())
}
