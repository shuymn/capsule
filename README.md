# capsule

English・[日本語](README.ja.md)

An asynchronous zsh prompt for macOS and Linux, written in Rust. Each interactive shell runs one dedicated worker process so zsh accepts input immediately while Git status and external tools run in the background.

<p align="center">
  <img src="assets/vhs/readme-prompt.gif" alt="capsule prompt demo">
</p>

## Design

- **Non-blocking and flicker-free.** When the directory, exported environment, configuration, or `.git/HEAD` changes, Capsule renders the new branch, file, and environment values right away without waiting for subprocesses. When context stays compatible across commands, previous Git indicators and tool output stay on screen until the refreshed results commit atomically.
- **Configuration instead of built-in tool modules.** Capsule ships no per-language or per-cloud modules. Tool versions and active profiles are defined in a few lines of TOML reading environment variables, project files, or commands.
- **zsh only.** Targeting one shell lets Capsule hook directly into ZLE (`zle -F`, `reset-prompt`, vi keymap callbacks) without cross-shell compromises.
- **Prompt text is never evaluated.** Branch names, file contents, and command stdout are sanitized and quoted so zsh renders them literally whether `PROMPT_SUBST` is on or off ([runtime boundaries](docs/threat-model.md)).

## Measured latency

Empty Enter in a dirty 50,000-file Git repository (200 modified, 200 untracked, 100 extra exported variables) immediately after switching branches outside the shell. Both tools use default settings; values show p50 / p90 across 50 interleaved samples on GitHub-hosted runners.

<p align="center">
  <img src="assets/benchmarks/prompt-latency.svg" alt="Bar chart of prompt latency on Linux and macOS GitHub-hosted runners: capsule unblocks input in 1.2–2.5 ms and shows the switched branch in 1.5–3.4 ms, versus 70–217 ms for starship.">
</p>

| Runner | Tool | Input blocked (p50 / p90) | Fresh branch shown (p50 / p90) |
|---|---|---|---|
| ubuntu-latest (Intel Xeon 6973P-C, 4 vCPU) | capsule (`91a80b5`) | 1.2 / 1.4 ms | 1.5 / 1.7 ms |
| | starship 1.26.0 | 70.1 / 78.0 ms | 70.0 / 77.9 ms |
| macos-latest (Apple M1 VM, 3 vCPU) | capsule (`91a80b5`) | 2.5 / 5.7 ms | 3.4 / 6.1 ms |
| | starship 1.26.0 | 216.8 / 320.2 ms | 216.7 / 320.2 ms |

*Input blocked* is the time until ZLE accepts keystrokes again (a plain zsh prompt takes 0.4–0.8 ms). *Fresh branch shown* is the time until the new branch appears on screen; Capsule reads `.git/HEAD` before `git status` finishes (`git status` alone takes 35.2 ms on Linux and 180.1 ms on macOS in this run). Numbers compare tools within the same CI run; see [full results](docs/benchmarks/2026-12-15-91a80b5.md) and [methodology](docs/benchmarking.md).

## Layout

```text
<directory> on <git branch> [indicators] via <module> took <duration>
<line2 modules> at <optional time> ❯
```

Line 2’s prompt character reflects the last command's exit status and switches to `❮` in vi `vicmd` mode.

## Installation

Requires `zsh` on macOS or Linux, plus `git` on an absolute `PATH` entry for working-tree indicators.

```sh
brew install shuymn/tap/capsule
# or
mise use -g github:shuymn/capsule
```

Add to `.zshrc`:

```zsh
eval "$(capsule init zsh)"
```

Upgrading from 0.x (shared daemon)? Follow the [migration guide](docs/migration.md).

### Nix

```sh
nix profile install github:shuymn/capsule
```

Or enable the declarative module in Home Manager (`homeManagerModules.default`), NixOS (`nixosModules.default`), or nix-darwin (`darwinModules.default`):

```nix
# flake input: inputs.capsule.url = "github:shuymn/capsule";
{
  imports = [ inputs.capsule.homeManagerModules.default ];
  programs.capsule.enable = true;
}
```

Enable zsh integration in only one layer; set `programs.capsule.enableZshIntegration = false` if `.zshrc` initializes Capsule manually.

## Configuration

Capsule runs with zero configuration. Run `capsule preset` to print annotated [starter examples](examples/config.toml) and save the parts you want to `~/.config/capsule/config.toml` (or `$XDG_CONFIG_HOME/capsule/config.toml`):

```toml
schema_version = 2

[[module]]
name = "node"
when.files = ["package.json"]
format = "v{version}"
connector = "via"

[module.values]
version = [{ command = ["node", "--version"], regex = 'v?(\d[\d.]*)' }]
```

See [extending.md](docs/extending.md) for value fallback rules, template syntax, arbitration, and live reload.

## Development

Requires stable Rust (`rustup`), `mise` (`mise install` sets up `uv` and `lefthook`), `zsh`, and `git`. See [AGENTS.md](AGENTS.md), [architecture.md](docs/architecture.md), [tooling.md](docs/tooling.md), and [releasing.md](docs/releasing.md).
