# Shared storage: operating guide

Build the same branch on both machines (`cargo build --release --locked`). This is an opt-in Mac/Linux trial; no new dependencies on external services. It needs a regular local sync folder, not placeholders or a network mount. Use the sync client’s “available offline” or “always keep on this device” setting for the whole board. The commands below use ownCloud as an example; substitute your local sync path for Dropbox, OneDrive, or another client. Keep `$XDG_STATE_HOME/crossoff` (default `~/.local/state/crossoff`) **outside every synced folder**; don't sync or clone it. It holds a unique writer identity, verified backup, seed cache and durable pending edits. The app does not discover where your cloud client syncs.

## Start with a copy

Close other crossoff instances and finish syncing both existing replicas. Keep an independent backup. Resolve existing ownCloud conflict copies before migrating; they may contain the only copy of an edit. Choose one authoritative source. Do not have the old binary write to the original while switching over.

```sh
# On the authoritative device; change the path to your actual ownCloud root.
crossoff migrate --dry-run "$HOME/ownCloud/crossoff-shared"
crossoff migrate "$HOME/ownCloud/crossoff-shared"
# After the new directory has synced, on the second device:
crossoff join "$HOME/ownCloud/crossoff-shared"
crossoff doctor
```

The destination **must not exist**. Its parent must exist. `migrate` and `join` leave legacy data and config unchanged and set only a local profile. No automatic migration happens on upgrade. Migration backs up raw source files and config, verifies the backup, checks for source drift, writes a new seed, verifies it against the original JSON data, then activates it. If interrupted after `board.json` was published, inspect it and use `join` on that directory instead of initializing another board. Partial backups and inactive directories are retained; they are never automatically cleaned up.

The seed retains legacy projects and project links, unknown JSON metadata, old Done tasks, and object-store tombstones. A coexisting `data.json` or `data.json.migrated-backup` alongside a native object store is backed up as an archive, **not** merged with the live object data. The old experimental `journal` is a distinct format and is not accepted by `migrate`; don't point it at that directory as if it were the source. When intentionally recovering a known-good single-file `.bak`, use `migrate --from-backup NEW_DIRECTORY` (optionally with `--dry-run` first). An invalid primary never silently authorizes migration from its backup.

`join` refuses a different existing legacy board. Sync and compare first. If you knowingly want to leave the local legacy board separate, `join PATH --accept-different` backs it up and leaves it untouched; this does **not** merge any of its edits into the shared board.

## Normal use and conflicts

- Start crossoff in either order with ownCloud. The app polls while browsing, not while a dialog, detail view, or drag is active. Only user edits publish to the shared folder. It can use the private cache and queue changes if the shared folder is temporarily unavailable.
- Different fields merge automatically. Concurrent changes to the same field retain alternatives. The displayed value is deterministic, not necessarily the most recent by wall clock. An explicit task deletion wins over stale edits, and aging out of Done only hides tasks.
- Only one process can open a given local shared profile for writing. Close the UI before running a command that changes the local profile or publishes a resolution.
- The footer only reports things needing attention. `Saved locally; publication pending` means the edit is durable on this device, not that ownCloud has uploaded it. Fix the folder or sync problem and reopen crossoff to retry. Don't delete files to force a retry.

```sh
crossoff doctor                     # local-only diagnostics, no task titles
crossoff conflicts                  # shows competing values with writer/sequence IDs
crossoff resolve WRITER SEQUENCE    # choose the displayed alternative with those IDs
```

A missing or stale slot doesn't delete previously accepted data. Conflicted copies, malformed content, and writer forks are flagged, not overwritten with a guess. A newly installed device does not know which files are still in flight. If a folder issue persists, preserve both copies and run `recover` before making manual repairs. Never reuse a writer ID whose private state was lost.

## Export, rollback and rollover

| Command | Behavior |
|---|---|
| `crossoff export NEW_DIRECTORY` | Saves a normal single-file board in `NEW_DIRECTORY/legacy/data.json` and a recovery archive alongside it. Requires a healthy local view and resolved fields. Does not switch profiles. |
| `crossoff recover NEW_DIRECTORY` | Copies the last locally accepted seed and writer state, including pending edits, without reading or writing ownCloud. Exports a `legacy/data.json` if the locally cached fields have no unresolved alternatives. Does not claim to include remote edits that haven't arrived. |
| `crossoff rollback` | Deactivates a shared profile only when no shared contributions are known and the original source/config still verify. |
| `crossoff rollback --export NEW_DIRECTORY` | Verifies and exports the latest resolved local view before deactivation. The next launch opens the original legacy profile, **not** the exported file. Point `storage = "single-file"` and `data_dir` at the new exported file if you want to continue with those edits. |
| `crossoff rollover NEW_DIRECTORY` | Archives the converged old board locally and activates a new shared board ID. On the other device, after the new directory syncs, run `crossoff join PATH --replace`. It verifies the old slots against the rollover checkpoint before switching. |

Before export for rollback or rollover, close both apps and finish syncing on all devices. A local scan can't certify there aren't out-of-date, offline writers. Keep the prior directory and recovery archive; late edits to the old board don't automatically cross into the new one. Do not prune individual files. Two devices write at most 512 slot files plus the seed; the bytes retained, number of writers, ownCloud versions and backups can still grow. Metadata the old format cannot represent (such as causality and tombstones) remains in the recovery archive, not in the standalone `data.json`.

## Verification

```sh
cargo test --locked
cargo build --locked
python3 -B tests/shared_pty.py target/debug/crossoff
python3 -B tests/mouse_pty.py target/debug/crossoff
python3 -B tests/journal_pty.py target/debug/crossoff
cargo check --locked --target aarch64-apple-darwin
```

Automated checks use real CLI commands and terminal processes, test both legacy storage formats plus five tagged fixture sets, and simulate uploads arriving late, offline edits to the same field, conflict resolution, folder disappearance, replay after interruption, backups, rollback and rollover. Rust tests also cover stale/missing slot versions, duplicate keys, timer/checklist merging and exclusive local access. The automated Apple Silicon cross-check is compilation only and does not exercise any live sync provider. Validate the smoke test with your provider before relying on it for a live board.

A release-build benchmark on a Linux local filesystem (1,000 tasks, 512 populated slots) measured about 50 ms for initial open, 9.4 ms for a warm scan and 5.2 ms for a durable edit (scan and edit medians of seven). Run `cargo test --release --locked shared_storage_cost -- --ignored --nocapture` to reproduce. This measures local storage, not ownCloud transfer or metadata overhead.

**Live smoke test:** On a disposable board, pause Linux ownCloud. Edit a task title on Mac, and its description on Linux. Resume ownCloud with crossoff running. When both clients finish, both edits should appear with no new conflict copies. Repeat with two competing titles: `crossoff conflicts` should show both, and resolving one should converge on both machines. Confirm that the original board is unchanged before trying it on real data.
