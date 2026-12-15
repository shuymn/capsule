# Tooling

[mise.toml](../mise.toml) defines development tasks and pins `uv` and `lefthook`; [rust-toolchain.toml](../rust-toolchain.toml) selects stable Rust via `rustup`; `zsh`, `git`, `ps`, `bash`, and `jq` come from the host OS. Do not commit generated `mise.lock` files.

## Non-obvious task and environment pitfalls

- **`verify` vs `check`**: Agents and CI must run `mise run fmt`, `mise run verify`, and `mise run test:pty`. Avoid `mise run check` and `mise run check:fast` unless intentionally installing or refreshing git hooks via `lefthook install`.
- **Container target isolation (`docker:linux:*`)**: The Docker tasks in [mise.toml](../mise.toml) run [linux-ci.Dockerfile](../docker/linux-ci.Dockerfile) under the caller's `uid:gid` and mount a container-local `tmpfs` at `/workspace/target` (`exec,mode=1777`) so Linux builds neither clobber macOS `target/` artifacts nor leave root-owned files in the working tree.
- **Nix ignores untracked files**: `mise run nix:check` evaluates [flake.nix](../flake.nix) from the Git index/tree; any newly created source or fixture file that is still untracked in Git is invisible to Nix builds and will fail `nix:check` even when `cargo test` passes.
- **Release tag check on dirty trees**: `mise run release:check` validates a candidate commit against its version tag and fails whenever `[workspace.package].version` already matches an ancestor `vX.Y.Z` tag; use `mise run release:test` (included in `verify`) during normal development.

## Mechanical guardrails

- **Single-threaded lint bans**: [clippy.toml](../clippy.toml) forbids concurrency primitives and `std::process::Command` across production code. `#[allow(clippy::disallowed_types, clippy::disallowed_methods)]` is permitted only at the top of integration test harnesses under `crates/cli/tests/`.
- **Zero duplicate crate versions & flat budget**: Keep the entire dependency graph free of duplicate crate versions across all targets, and keep runtime dependencies, line counts, and FFI boundaries within [budget.rs](../crates/cli/tests/budget.rs). After any `Cargo.toml` or `Cargo.lock` change, verify:

```sh
cargo tree --workspace --all-features --target all --locked -d
cargo metadata --format-version 1 --all-features --locked \
  | jq '.packages | group_by(.name) | map(select(length > 1) | map([.name, .version]))'
cargo test --locked --test budget
```
