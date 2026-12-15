# Migrate from 0.x to schema v2

Capsule 1.0+ runs one worker per zsh session and reads `schema_version = 2` configuration. No background service or socket remains.

## 1. Remove the 0.x daemon

Before replacing the 0.x binary, uninstall any user service it registered:

```sh
capsule daemon uninstall
```

If the 0.x binary is already gone, remove the service directly:

- **macOS (`launchd`)**:
  ```sh
  launchctl bootout "gui/$(id -u)/com.github.shuymn.capsule" 2>/dev/null || true
  rm -f "$HOME/Library/LaunchAgents/com.github.shuymn.capsule.plist"
  ```
- **Linux (`systemd`)**:
  ```sh
  systemctl --user disable --now capsule.socket capsule.service
  rm -f "$HOME/.config/systemd/user/capsule.socket" "$HOME/.config/systemd/user/capsule.service"
  ```
- **Nix (Home Manager / NixOS / nix-darwin)**: remove `programs.capsule.daemon`, keep `programs.capsule.enable = true`, and move any daemon environment variables into your shell's exported environment.

Remove `CAPSULE_SOCKET_PATH` and `CAPSULE_SOCK_DIR` exports from `.zshenv` or `.zshrc`.

## 2. Update `config.toml`

1. Move `~/.capsule/config.toml` to `~/.config/capsule/config.toml` (or `$XDG_CONFIG_HOME/capsule/config.toml` when `XDG_CONFIG_HOME` is an absolute path).
2. Set `schema_version = 2` at the top level and delete `[timeout]` and `[cache]`.
3. Replace any relative slash-containing command (`./tool`, `bin/tool`) with a bare program name on `PATH` or an absolute path.
4. Convert `[[module.source]]` blocks into `[module.values]` candidate arrays (use `value` when `source.name` was omitted):

```toml
schema_version = 2

[[module]]
name = "cloud"
format = "{region}"

[module.values]
region = [
  { env = "AWS_REGION" },
  { env = "AWS_DEFAULT_REGION" },
]
```

See [extending.md](extending.md) for full value, condition, and format semantics.

## 3. Start a new shell

Install the updated binary, keep `eval "$(capsule init zsh)"` in `.zshrc`, and start a fresh `zsh` (`exec zsh`). Closing the shell or running `exec zsh` terminates its worker automatically.
