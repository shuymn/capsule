---
status: accepted
---

# One single-threaded worker per zsh session

Run one dedicated, single-threaded worker process per interactive zsh session instead of either synchronous per-prompt subprocesses or a shared multi-shell daemon:

- Synchronous prompt subprocesses block ZLE keystrokes for the full duration of `git status` and external tool commands.
- A shared daemon introduces socket lifecycle management (`launchd` / `systemd`), version-skew handshakes across binary upgrades, cross-shell environment isolation bugs, and cache invalidation state without reducing per-prompt subprocess work.

Binding one worker to zsh's close-on-exec pipes ties process lifetime, cancellation, live reload, and PGID cleanup directly to that shell (`EOF` on exit or `exec zsh`) with zero shared state ([architecture.md](../architecture.md)).
