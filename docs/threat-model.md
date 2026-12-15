# Runtime boundaries

## Negative Space

- **Same-UID trust domain.** The parent interactive zsh, its private pipe, the selected `capsule` binary, and `config.toml` sit inside the same trust boundary (`config.toml` is an explicit command runner on par with `.zshrc`). Do not add IPC authentication, cross-session state, command sandboxing, or synthetic AST depth/count quotas on `config.toml`.
- **No hung-filesystem isolation.** Local metadata and regular-file reads execute synchronously on the worker thread. Uninterruptible kernel I/O (D-state NFS/FUSE mounts) can stall the worker past a generation deadline while zsh itself remains responsive until its own syscalls touch that mount; do not introduce filesystem worker threads or watchdog daemons for it.
- **Untrusted `cwd` isolation.** Simply `cd`-ing into a cloned repository must never let `cwd` supply configuration, executables, or out-of-tree file targets to Capsule itself:
  - Resolve `config.toml` only from absolute `XDG_CONFIG_HOME` or `HOME` paths (following symlinks there so Nix and dotfile managers work).
  - Reject relative slash-containing `command[0]` entries and ignore empty or relative `PATH` segments when resolving executables.
  - Reject symlinks (including symlinked intermediate directories) in module `file` and `when.files`, and open `file` candidates with `O_NONBLOCK | O_NOFOLLOW` so committed symlinks cannot disclose outside files (e.g., `~/.npmrc`) or trigger `/dev/*` device-open side effects before `fstat`.
  - Once launched, `git` and configured commands inherit `cwd` and the full exported environment; child programs remain responsible for their own behavior inside `cwd`.

## Why G1 literal quoting uses `%1<<...%<<`

All observed bytes (`cwd`, Git branch/OID, `env`, `file`, `command`, and config literals) are untrusted display data. Two subtle zsh behaviors dictate how [render.rs](../crates/cli/src/render.rs) and [init.zsh](../crates/cli/src/init.zsh) cooperate:

1. **`PROMPT_SUBST` can flip behind Capsule's back.** When `PROMPT_SUBST` is `on`, zsh performs parameter (`$...`), command (`$(...)`, `` `...` ``), and backslash processing on expanded prompt strings; when `off`, a raw backslash is printed literally. Furthermore, an unpreserved named `precmd` hook can toggle `PROMPT_SUBST` and abort with a shell error *before* Capsule's `precmd` hooks run. Wrapping `$`, `` ` ``, and `\` individually inside zsh's one-column truncation group (`%1<<\$%<<`, `%1<<\`%<<`, `%1<<\\%<<`) and doubling `%` (`%%`) renders each character as a single literal column under **both** `PROMPT_SUBST=on` and `PROMPT_SUBST=off`, even if a hook aborts mid-transition.
2. **Sanitize before measuring width; attach styles after truncating.** Control characters, ANSI escapes, line separators, and bidi controls (including `U+061C`, `U+200E..200F`, `U+202A..202E`, `U+2066..2069`) must be converted into visible printable sequences *before* `unicode-segmentation` and `unicode-width` measure extended grapheme clusters, and `%{\x1b[...m%}` zero-width style wrappers must be emitted *after* whole-grapheme `…` truncation so escape bytes never distort column math. (Terminal emulators and `unicode-width` can still disagree slightly on complex emoji sequences.)

## Why PGID termination precedes `waitpid`

Each direct child is placed into a dedicated process group (`setpgid` in both child and parent to close the post-`fork` scheduling window) with close-on-exec parent pipes and `/dev/null` on stdin/stderr.

A child command (such as a shell wrapper or Git helper) can fork a grandchild that inherits stdout and outlives the group leader. In [os.rs](../crates/cli/src/os.rs), Capsule **must keep the direct child unreaped until after signalling `-pid` (`SIGTERM` / `SIGKILL`)**: as long as the leader remains a zombie (or running), the kernel cannot recycle its PID/PGID to an unrelated process. Reaping the leader first would open a PID-reuse race on `-pid`, while reaping without signalling `-pid` would leak background descendants. Processes that explicitly detach into a new session/PGID or survive `SIGKILL` of the worker itself are out of scope.

## Asymmetric resource bounds

Read exact byte, slot, and timeout constants directly from source ([init.zsh](../crates/cli/src/init.zsh), [wire.rs](../crates/cli/src/wire.rs), [worker.rs](../crates/cli/src/worker.rs), [context.rs](../crates/cli/src/context.rs), [os.rs](../crates/cli/src/os.rs), [render.rs](../crates/cli/src/render.rs)). Preserve one cross-file relationship: zsh's snapshot cap (`261,000` bytes) must stay strictly below the worker's `S` payload limit (`262,144` bytes) so oversized environments fail closed to the shell fallback prompt cleanly instead of dropping a live worker connection mid-frame.
