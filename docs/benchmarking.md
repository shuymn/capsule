# Benchmarking

[prompt_latency.py](../scripts/prompt_latency.py) measures user-visible prompt latency across real interactive zsh PTY sessions (`capsule`, `starship`, and a plain `PROMPT`), each with default settings, an isolated `HOME`, and identical extra exported variables.

## User-visible prompt latency

- **Two distinct user-perceived latencies**: After switching `.git/HEAD` from outside the shell and sending an empty Enter, the harness records:
  1. **Input blocked** (`Enter` → `zle-line-init` OSC marker): how long ZLE refuses typing.
  2. **Fresh branch shown** (`Enter` → new branch bytes on the PTY): how long stale branch text stays on screen. Capsule updates the branch in Tier-0 from `.git/HEAD` while `git status` is still running in Tier-1; check full Tier-1 completion (`complete = 1`) in [session.rs](../crates/cli/tests/session.rs), not here.
- **Interleaved same-host sampling**: Tools execute in seeded random order within every round against the same repository after warm-up rounds, so background load and filesystem cache state affect all tools equally. Compare tools only within the same run on the same host—never mix numbers across machines or separate runs.

## Recording and updating published results

- Publish numbers **only** from the [Prompt latency](../.github/workflows/bench.yml) workflow on GitHub-hosted runners (`ubuntu-latest` and `macos-latest`); use local `mise run bench:latency` runs for development checks only. Keep `STARSHIP_VERSION` and per-platform SHA-256 checksums in `bench.yml` updated together.
- Save the workflow artifacts under [benchmarks/](benchmarks/) with the GitHub Actions run URL, p50/p90, sample count, workload file counts, extra export count, OS/kernel, CPU model and vCPU count, and `zsh`, `git`, `capsule`, and `starship` versions (current published run: [2026-12-15-91a80b5.md](benchmarks/2026-12-15-91a80b5.md)).
- Regenerate the README chart from that run's Linux and macOS JSON artifacts:

```sh
uv run --no-project scripts/latency_chart.py <linux>/results.json <macos>/results.json assets/benchmarks/prompt-latency.svg
```
