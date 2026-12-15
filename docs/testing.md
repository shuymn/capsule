# Testing

Write or update the named check before changing runtime behavior, and cite it in [architecture.md](architecture.md#behavioral-contract).

## Why four test layers exist

Each layer exercises failure modes the others cannot observe:

1. **In-crate unit tests & [budget.rs](../crates/cli/tests/budget.rs)**: Pure rendering/wire/config invariants and mechanical Negative Space bounds (exact runtime dependency set, total `crates/cli/src/*.rs` and `init.zsh` line caps, and `#![deny(unsafe_code)]` confinement to `mod os`). Note that `#[cfg(test)]` lines inside `src/*.rs` count toward the Rust source budget.
2. **Non-PTY zsh harness ([shell_contract.rs](../crates/cli/tests/shell_contract.rs), [init.rs](../crates/cli/tests/init.rs))**: Drives `init.zsh` functions directly in `zsh -fc` to test partial `syswrite` backpressure, preserved `precmd` hook `$?` propagation, `PROMPT_SUBST` flips, NUL export truncation, and idempotent re-initialization without PTY timing noise.
3. **Worker subprocess tests ([session.rs](../crates/cli/tests/session.rs), [preset.rs](../crates/cli/tests/preset.rs))**: Drives the compiled `capsule worker` over raw pipes, checking both pending (`complete = 0`) and settled (`complete = 1`) frames independently, real zsh prompt-expansion width, symlink isolation, and PGID cleanup when a grandchild outlives its leader.
   - **Linux `ETXTBSY` trap**: Integration tests run concurrently in one process; never write an executable script via an in-process `File` right before another thread calls `Command::spawn`, because a concurrent `fork` can inherit the open writable descriptor and cause `ETXTBSY` on `execve`. Install runnable fixture scripts through a short-lived `/bin/sh` writer (`Session::tool`).
4. **Real interactive PTY suite ([session_pty.py](../scripts/session_pty.py), `mise run test:pty`)**: Drives interactive ZLE keystrokes, async `zle -F` wakeups, resize signals, and `exec zsh` / shell exit cleanup.
   - **Why both macOS and Linux runs are required**: macOS uses `kqueue` and APFS rejects non-UTF-8 filenames (`non_utf8_fixture_supported = false`), whereas Linux exercises the `poll` + `signalfd` loop and raw non-UTF-8 `cwd` / export bytes (`non_utf8_fixture_supported = true`). Run Linux from macOS with `mise run docker:linux:check`.

## PTY harness invariants

- **FIFO gate timing**: Slow-acquisition fixtures hold `git` and tool scripts behind named pipes; release gates within `< 450 ms` so normal scenarios settle strictly before the worker's `500 ms` per-child timeout.
- **Exclusive private `--output`**: [session_pty.py](../scripts/session_pty.py) creates `--output` exclusively with mode `0700` (ignoring permissive caller umasks) or allocates a fresh `0700` temporary directory when omitted, and refuses any pre-existing file, directory, or symlink without modifying its target ([test_session_pty.py](../scripts/test_session_pty.py)).
- **No retries**: Never mask a failed PTY scenario with automatic retries; inspect `results.json`, `transitions`, and `terminal.log` inside the printed artifact directory.

## Interactive shell contract registry

Register new PTY scenarios in [SCENARIOS](../scripts/pty_suite/scenarios/__init__.py) and [contracts.py](../scripts/pty_suite/contracts.py), then regenerate the table below with `uv run --no-project scripts/session_pty.py --update-docs`.

<!-- pty-contract:begin -->
| Scope | Required behavior | `results.json` records |
|---|---|---|
| Binary selection | A renamed selected executable supplies init, worker, and fd-config even beside a different executable named capsule | `renamed_selected_binary_provides_init_worker_and_fd_config` |
| Cleanup safety | Confirmed-dead worker identities are retired. Historical PIDs never become signal targets after reuse | `retired_worker_pids_are_not_cleanup_targets` |
| One shell | One worker per shell. Resize and keymap changes reuse acquisition | `one_shell_starts_one_worker`<br>`resize_and_keymap_rerender_without_acquisition` |
| Empty Enter | Empty Enter shows Git changes made outside the shell, keeps zsh's unchanged `$?` as the status, and omits the previous command's duration. The next command, including one using a nested line editor, shows its own duration. Repeated empty Enter settles on the newest generation with the same worker | `empty_enter_refreshes_git_keeps_shell_status_and_omits_duration`<br>`repeated_empty_enter_settles_on_the_newest_generation_with_one_worker`<br>`command_after_empty_enter_reports_its_own_status_and_duration`<br>`command_using_nested_line_editor_keeps_its_duration` |
| Hook matrix | Combine commands and empty Enter with hooks that change cwd, exports or `PROMPT_SUBST`, or with a preserved-hook error. Require one generation on the same worker, post-hook cwd and exports, zsh's `$?`, duration only for commands and literal prompt data | `user_hook_changes_keep_snapshot_shell_status_and_literal_prompt_for_commands_and_empty_enter` |
| Initialization | With `add-zsh-hook` already loaded by another integration, ordinary commands advance generations and update real Git state and file-backed modules using the same worker | `preloaded_add_zsh_hook_preserves_command_reacquisition_of_git_and_modules` |
| Hook status | Every preserved user precmd hook receives the command's original status, even after an earlier hook returns nonzero | `user_precmd_hooks_receive_original_command_status_after_nonzero_hook_returns` |
| Hook errors | When a preserved precmd hook raises a genuine shell error, later user hooks are skipped, the generation is still submitted with the command's status and duration, and the retained display stays literal across command- and hook-level `PROMPT_SUBST` changes | `command_and_hook_promptsubst_transitions_remain_literal_after_genuine_hook_errors`<br>`hook_errors_skip_later_user_hooks_but_submit_generations_with_command_status_and_duration` |
| Revalidation | With file-controlled slow acquisition released before the deadline and unchanged cwd, exports, config and HEAD, ordinary commands preserve the branch, Git dirty indicator and tool output in every intermediate frame and actual shell prompt assignment, including finalized precmd. The first command after a directory-aware precmd hook updates exports also preserves the settled display | `ordinary_command_preserves_git_and_tools_in_every_render_and_precmd`<br>`first_command_after_directory_hook_update_retains_settled_display`<br>`slow_fixtures_release_before_acquisition_deadline` |
| Replacement | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `external_snapshot_commits_atomically_and_clears_missing_values_and_false_conditions`<br>`failed_value_is_retained_pending_then_cleared_when_settled` |
| Invalidation | After a cwd change, export change or valid configuration change, every pending render shows the current Tier-0 branch, file and applicable exports without stale command output or Git dirty indicators. An invalid reload preserves the previous plan and settled display | `changed_cwd_discards_settled_external_display_immediately`<br>`changed_exported_environment_discards_settled_external_display_immediately`<br>`changed_valid_config_shows_tier0_before_commands_complete`<br>`invalid_config_retains_previous_valid_plan_and_settled_display` |
| Local display | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `pending_acquisition_renders_status_duration_resize_and_vi_without_losing_input` |
| Snapshot | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `full_export_snapshot_preserves_bytes_and_removes_absent_variables`<br>`cwd_bytes_reach_acquisition`<br>`directory_hook_exports_reach_the_directory_change_generation` |
| Input | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `asynchronous_prompt_update_preserves_typed_buffer_and_cursor` |
| Transport | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `backpressure_completes_large_request_without_more_keyboard_input`<br>`stale_and_future_responses_do_not_replace_prompt`<br>`rejected_future_completion_does_not_satisfy_pending_generation` |
| Recovery | The [Behavioral contract](architecture.md#behavioral-contract) clause citing these records | `worker_failure_uses_fallback_and_next_command_restarts_worker`<br>`hook_errors_do_not_prevent_snapshot_invalidation_or_replacement_worker_startup` |
| Named hook | After a named `precmd` enables `PROMPT_SUBST` and raises a genuine shell error, the expanded worker display and a later matching response stay literal without marker side effects. The following empty Enter omits the skipped command's duration. The next command keeps its status and worker | `named_precmd_error_expands_worker_display_literally`<br>`response_after_named_precmd_error_stays_literal`<br>`empty_enter_after_named_precmd_error_omits_stale_duration`<br>`named_precmd_recovery_keeps_command_status_and_worker` |
| Exit and exec | Pipes close and the worker and active acquisition descendants terminate. Check exec cleanup after a replacement-ready marker and while the controlled replacement remains alive | `exit_closes_cloexec_pipes_and_cleans_active_process_group`<br>`exec_closes_cloexec_pipes_and_cleans_active_process_group` |
| Ten shells | Ten distinct workers, one initial acquisition each, and no workers left active after exit | `ten_shells_own_ten_workers_and_leave_none_active` |
<!-- pty-contract:end -->
