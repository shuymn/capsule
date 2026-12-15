# Configuration semantics

See [config.rs](../crates/cli/src/config.rs), [render.rs](../crates/cli/src/render.rs), and [examples/config.toml](../examples/config.toml) (`capsule preset`) for schema types and default style values. Keep tool-specific display in `schema_version = 2` `[[module]]` entries; do not add built-in tool modules, caching keys, or unrequested settings.

## Lookup and live reload

- **Config path**: `$XDG_CONFIG_HOME/capsule/config.toml` when `XDG_CONFIG_HOME` is an exported absolute path; otherwise `$HOME/.config/capsule/config.toml` when `HOME` is an absolute path. Relative or empty roots are ignored. Symlinks are followed for `config.toml` (supporting Nix / Home Manager and dotfile symlinks).
- **Reload trigger**: Every generation (including empty Enter) stats `(dev, ino, mtime, mtime_nsec, size)`. Local `L` redraws (terminal resize or vi keymap switch) reuse the active plan and observations without touching the filesystem.
- **Failure retention**: An unreadable, non-UTF-8, oversized, or invalid `config.toml` logs one single-line warning per distinct file stamp and keeps the previous valid plan (or built-in defaults if startup configuration was invalid). Deleting `config.toml` restores built-in defaults on the next generation.

## Non-obvious candidate and condition rules

- **Empty succeeds; unset or failed falls back.** Candidate fallback advances on unset environment variables, missing/symlinked/oversized files, missing executables, nonzero exit status, child timeout, regex mismatch, or an unmatched optional capture group 1. An exported empty variable (`FOO=""`), an empty regular file, empty command stdout (exit 0), or an empty matched capture group 1 **succeeds** and stops fallback. Likewise, `FOO=""` counts as present in `when.env`. (A module whose final expanded `format` string is empty is omitted from the prompt.)
- **Keep requested vs executed versions separate.** Do not place `.node-version` or `.nvmrc` as a fallback behind `command = ["node", "--version"]`: a version file declares what the directory *requests*, whereas `node` reports what `PATH` actually runs. Expose them as separate values (see `capsule preset`).
- **Path restrictions on sources**:
  - `file` and `when.files` accept only relative paths without `.` or `..` components, reject symlinks at both parent and target components, and open `file` candidates with `O_NOFOLLOW`.
  - `command` runs `argv` directly without a shell; invoke a shell explicitly only when shell syntax is intended. `command[0]` rejects `.`, `..`, and relative slash paths—bare names search only absolute `PATH` directories (defaulting to `/usr/bin:/bin` only when `PATH` is unset, not when `PATH=""`), while paths containing `/` must be absolute.
- **Within-generation `argv` sharing**: Identical `command` arrays across any active modules run once per generation and share stdout or failure; every candidate resets on the next generation.

## Format escaping and cross-slot arbitration

- **Literal brackets inside optional `[...]` sections**: `{{` and `[[` always emit literal `{` and `[`. Because `[[` never opens two nested optional sections, put literal text or `{[}` before a nested `[...]` section, and write `{[}` / `{]}` to emit literal `[` / `]` inside an optional section (for example, `[{[}{state}{]}]`).
- **Cross-slot arbitration**: `arbitration = { group = "...", priority = 10 }` competes across **both** `line1` and `line2` simultaneously. Among modules in the same group whose `when` matched and whose required `{...}` values resolved to non-empty output, only the module with the lowest `priority` number renders (ties broken by declaration order in `config.toml`).
