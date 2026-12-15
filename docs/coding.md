# Rust and zsh implementation rules

Read [architecture.md](architecture.md) and [threat-model.md](threat-model.md) before modifying runtime behavior.

## Single-threaded state and raw OS bytes

- **One mutable `Worker`, one OS readiness loop.** Drive stdin frames, queued stdout, child stdout pipes, signals, and deadlines together on `&mut Worker` (`kqueue` on macOS; `poll` + `signalfd` on Linux). [clippy.toml](../clippy.toml) bans threads, mutexes, atomics, channels, and `std::process::Command` in production code—do not work around those bans.
- **Keep OS bytes lossless until display.** `cwd`, exported variable values, and `PATH` directories may contain non-UTF-8 bytes on Unix. Carry them as raw bytes / `OsStr` / `CString` through wire decoding, snapshot identity checks, `PATH` splitting, and `fork` / `execve`; apply `from_utf8_lossy` only when extracting display text.
- **Whole-plan validation and per-generation reset.** Parse and validate a `config.toml` edit completely before replacing the active `Plan`. Deduplicate identical `argv` operations within a single generation, never across generations.

## Invariants, errors, and `unsafe`

- **`assert!` for bugs, `Result`/`Option` for the outside world.** Assert internal invariants (`assert!`, `assert_eq!`, or `expect("why earlier step guarantees this")`) so logic bugs surface immediately rather than silently skipping prompt segments. Use `Result` or `Option` for pipe I/O, wire input, `config.toml` edits, filesystem lookups, and child execution. Never include raw snapshot or export values in stderr diagnostics.
- **`unsafe` stays in `mod os` only.** `#![deny(unsafe_code)]` at [main.rs](../crates/cli/src/main.rs) permits only `#[allow(unsafe_code)] mod os;`, enforced mechanically by [budget.rs](../crates/cli/tests/budget.rs). Inside [os.rs](../crates/cli/src/os.rs):
  - `Strings` stores `Vec<CString>` alongside a null-terminated `Vec<*const c_char>` pointing into those heap buffers; never mutate or reallocate the `CString` elements after constructing `ptrs`, and keep `&Strings` live across `fork` / `execve`.
  - Between `fork` and `execve` (or `_exit(127)`), invoke only async-signal-safe POSIX functions (`setpgid`, `chdir`, `sigprocmask`, `signal`, `open`, `dup2`, `close`, `execve`, `_exit`)—avoid non-POSIX `_np` extensions so Linux cross-compilation targets older glibc baselines cleanly.
