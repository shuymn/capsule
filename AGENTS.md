# Capsule

Write this file and technical documents under [docs/](docs/) as direct instructions for coding agents. Keep [README.md](README.md), [README.ja.md](README.ja.md), and [migration.md](docs/migration.md) for people installing, upgrading, and configuring Capsule. State only design intent, non-obvious invariants, and operational contracts—do not restate constants, struct fields, or control flow obvious from source code.

## Negative Space

- Keep one private binary crate (`crates/cli`, no `lib.rs`) and one single-threaded `&mut Worker` per interactive zsh. Do not add threads, async runtimes, shared locks, daemons, or cross-shell caches.
- Trust the same-UID parent shell pipe, selected binary, and `config.toml`. Keep hung filesystems (uninterruptible D-state I/O) out of scope. Focus runtime hardening on untrusted-`cwd` lookup isolation, G1 literal display/width, and process-group (PGID) cleanup.
- Use `assert!` / `expect("...")` for internal invariants; use `Result` or `Option` for external OS, wire, configuration, and child failures. Confine `unsafe` to [os.rs](crates/cli/src/os.rs).
- Express tool-specific prompt items through schema-v2 `[[module]]` configuration. Do not add unrequested configuration keys, command caches, built-in tool modules, or shells other than zsh.
- Keep runtime dependencies and source line budgets within [budget.rs](crates/cli/tests/budget.rs) and single-threaded bans in [clippy.toml](clippy.toml).

## Where to read before editing

- Rust or zsh implementation: [coding.md](docs/coding.md), [architecture.md](docs/architecture.md), [threat-model.md](docs/threat-model.md). Write the named test or PTY scenario first and cite it in the relevant `Spec:` clause.
- Configuration semantics: [extending.md](docs/extending.md).
- Tests and PTY contracts: [testing.md](docs/testing.md).
- Build, lints, Docker, and Nix: [tooling.md](docs/tooling.md).
- Benchmarks: [benchmarking.md](docs/benchmarking.md).
- Releases: [releasing.md](docs/releasing.md).
- Code review: [review.md](docs/review.md). Consult [ADRs](docs/adr/) only for historical rationale.

## Workflow

Run `mise run fmt` and `mise run verify` (neither installs git hooks). Run `mise run build` after manifest edits. Run `mise run test:pty` on macOS and `mise run docker:linux:check` (or equivalent container check) when touching shell hooks, pipe framing, filesystem lookup, or process lifecycle.

Commit with `<type>(<scope>): <imperative summary>` when asked. Never pass `--no-verify`; fix failing hooks instead.
