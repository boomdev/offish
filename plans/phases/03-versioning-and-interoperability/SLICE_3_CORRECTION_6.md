# Slice 3 correction 6

Continue from the current worktree and the [original handoff](SLICE_3_CURSOR_HANDOFF.md), including [correction 5](SLICE_3_CORRECTION_5.md) and its predecessors. Preserve unrelated work and workspace-wide permissions. Metrics task `0c4d9a8e-78ff-4d4c-9f7c-f22831b1a2ed`, package `slice3-review-correction-6`.

## Blocking test failures

The requested native lifecycle test correction remains unresolved. Two independent full runs of `cargo test --locked --no-default-features` failed:

- Both runs: `agent::tests::cancelled_native_turn_keeps_its_reservation_until_the_worker_drains` panicked at `agent/tests.rs:2021` with `The provider session did not match this chat.` A subsequent isolated run of this exact test also failed with the same error. Use that small reproduction to diagnose the actual session/fixture behavior; verify that the fix preserves the intended reservation and cancellation guarantees.
- Both runs: `agent::tests::native_ask_streams_and_cancel_does_not_complete_or_cross_chats` failed its delta assertion at `agent/tests.rs:1798`. Diagnose whether the same defect causes this failure; preserve the cross-chat isolation assertions.
- The second full run also failed `agent::cursor::tests::closed_output_unread_input_and_closed_stdin_finish_without_credentials` at `agent/cursor.rs:2758`: the observed error was `Cursor timed out` instead of `BrokenPipe`. Diagnose the transport behavior or test scheduling assumptions and fix the underlying cause without simply broadening the assertion.

Do not mask failures with retries or serialize the entire suite. Add a focused regression if needed. Run each failing test independently and the full no-default-features suite repeatedly at normal concurrency; report actual results. Continue to satisfy the cancellation crash and persistence checks in correction 5 and all prior acceptance criteria. Run the workflow CI sequence and report unqualified Windows and live-provider behavior.

## Independent review evidence

The first full run ended with 181 passed, 2 failed and 9 ignored library tests; the second had 180 passed, 3 failed and 9 ignored. The isolated cancellation test failed as above. Clean npm install, frontend build, 81 Node tests, `cargo fmt --all --check`, `git diff --check`, `cargo build --locked` and 5 desktop binary tests passed. Windows and live-provider behavior were not independently verified.
