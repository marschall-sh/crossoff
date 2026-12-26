# Sharing crossoff between a Mac and Linux

**First experiment, superseded for rollout.** See the [follow-up benchmark](storage-decision.md) and [migration specification](migration-spec.md). The journal prototype below is for disposable trials. Its export drops legacy project metadata. Fixing unnecessary writes is worthwhile on its own, but cannot resolve two offline edits to the same mutable file. See the [current operating guide](shared-storage-operations.md) instead of setting up the journal.

## What failed

I tested upstream `ca24b16` and this branch in separate Linux pseudo-terminals using disposable copies of a task from `demo/seed.json`. With `storage = "objects"`, start crossoff with one task, wait for the first frame, replace its JSON with a newer title and add another UUID task file (simulated sync), then press **only `q`**.

| After quit | Upstream | This branch, objects |
|---|---|---|
| Existing title | reverted to stale value | Mac edit retained |
| Just-arrived task | deleted | retained |
| New tombstones | 1 | 0 |
| Manifest rewritten | yes | no |

There are two distinct races:

1. **Sync arrives while crossoff is open.** Upstream `main.rs` saves on exit. `save_objects` compares memory against the current disk, not the board originally loaded. It writes old values over changes and interprets unfamiliar UUIDs as deletions. The existing per-task split doesn't help this case. Scanning every JSON file also admits conflict copies as duplicate identities.
2. **Sync starts after crossoff quits.** An unchanged task isn't necessarily rewritten upstream. But every save replaces `store.json`, toggling a timer touches every task's timestamp, and the 24-hour Done cleanup can publish a deletion for a task already reopened elsewhere. If both machines edit one file, [ownCloud can keep a local conflict copy and download the server version](https://doc.owncloud.com/desktop/7.1/conflicts.html). The local copy may be the only copy of an edit. Don't bulk-delete these files.

The object fix uses a session baseline. Only local diffs are submitted. Before replacing a changed object it checks whether the file still matches the baseline; a detected divergence reports a save error rather than overwriting. This is not a distributed lock: a sync can still race the check or start after the write. A no-op quit does not publish a board. Legacy first-use `data.json` migration remains an exception on open. The manifest is created once. Expiration hides completed tasks instead of writing deletes, and explicit deletion markers no longer expire after seven days. This retains more local data than upstream. Old binaries must not be used on shared data.

## Options considered

| Approach | If Linux starts before ownCloud | Cost / reason |
|---|---|---|
| Start/check ownCloud in a wrapper | Client running doesn't prove catch-up | Useful convenience; no correctness guarantee |
| Mutable objects with local diff | Protects unrelated tasks and no-op quits | Same task can still create a conflicted copy |
| Lock file, single JSON or SQLite inside the synced folder | Offline devices can't see each other's locks | Still publishes competing versions of shared files |
| Direct [WebDAV](https://doc.owncloud.com/ocis/9.0/developer/apis/http/webdav/index.html) with [conditional writes](https://www.rfc-editor.org/rfc/rfc9110.html#name-if-match) | Could fetch latest without desktop client when online | Needs authentication, offline queue, merge/retry on precondition failure and verification of server support; more operational work |
| **Immutable journal** | Local changes get unique filenames even on a stale replica | Reuses existing sync client; more small files, full replay on new arrivals |

If the requirement changes to *always see the server's current board before editing*, use a network check and block offline editing. No local folder algorithm knows what hasn't arrived.

## Journal contract

- `--init-journal NEW_DIRECTORY` reads the configured board without migrating it. It creates a new directory and a single immutable `board.json` (format version, board UUID, initial data). Only initialize once. Do not mix independent journals. The command doesn't query ownCloud; verify the source and item counts yourself.
- One actual save creates one `events/<random-uuid>.json` via a temporary file and rename. There is no shared mutable index, device name or timestamp-based winner. The expected transport is eventual delivery of complete, immutable files, in any order. Keep the directory local, not virtual placeholders. Event contents, like existing JSON data, are plaintext.
- Each event has a board UUID and a logical counter one above the highest counter seen by its writer. Replay sorts by `(counter, event UUID)`, so every observed change precedes a later edit and replicas with the same files agree. Concurrent edits to a single field use this order too: **not** chronological last-writer-wins. A longer offline branch can win, even if it is older by wall time. Both events remain readable. To resolve, wait for sync, then edit that field again on one machine.
- Titles, descriptions, due dates, lane/completion and priority/position merge separately. Checklist items merge by ID, as do label assignments. One checklist item and one task's session list are each a single value, not text or time-series merges. If distinct tasks have running timers, keep the most recent start (task UUID breaks ties) and close older intervals in the projection. Timer accuracy still depends on device clocks. Explicit task deletes beat edits because editing never creates a missing task. A later-arriving create is applied before its dependent operations on the next replay.
- The board polls at three-second intervals when browsing, not while editing, viewing detail, confirming deletion or dragging. Replays use all available files; intermediate views may be incomplete. Failed parses or disappearance of previously seen events during refresh keep the last good view. An unsaved local change blocks refresh. Errors appear in the footer; if saving still fails when quitting, the process returns an error. Preserve unsaved text before quitting. There is no server acknowledgement or completeness check on fresh startup.

## Validation and cost

```sh
cargo test --locked
cargo build --locked
python3 -B tests/mouse_pty.py target/debug/crossoff
python3 -B tests/journal_pty.py target/debug/crossoff
cargo test --release --locked journal_replay_cost -- --ignored --nocapture
```

The tests model two independent directories, late and repeated delivery, real terminal edits, differing task fields and checklist additions, same-field convergence, clock skew, deletion, stale expiration, labels, timers, malformed events, board replacement and migration. The journal PTY test adds a laptop task, starts the stale replica, changes priority offline, delivers the incoming file and observes the task without restarting. No live ownCloud server or macOS machine was tested.

Linux release build, one task repeatedly renamed, median of seven warm local reads per size. `open` measures the store only; polling scans filenames, and new arrivals trigger a full replay. These are not network or initial sync timings.

| Event files | Open | Poll with no changes |
|---:|---:|---:|
| 100 | 0.94 ms | 0.15 ms |
| 1,000 | 8.92 ms | 1.10 ms |
| 10,000 | 118.81 ms | 11.13 ms |

One file per edit is the main trade-off. At 30 saves/day that's about 11,000 files/year. ownCloud indexing, inode usage, cold startup and slow disks could dominate. Before making this the default, measure initial sync on the real clients, test offline restarts in both directions and consider a device-local replay cache. Do not automatically prune history based on file age: a disconnected replica may need it.

## Safe trial and rollback

1. Back up both existing folders **outside sync**. Compare conflict copies with the canonical files and incorporate unique edits on the source board. Leave originals intact. Ambiguous task, label or tombstone filenames stop object loading rather than guessing which is newer.
2. Follow the README setup. First use a disposable board. Stop Linux sync, edit a title on Mac, edit the same task's description on Linux, then restart sync. After both clients report completion, verify both fields on both machines. Repeat with Linux open but untouched, and with one device deleting a task edited on the other. Check for ownCloud conflict notifications and extra JSON files.
3. To roll back a trial, close both apps and restore their old configs. The original source was not modified by export. **New journal edits won't be in the old board.** Keep the journal backup and transfer those edits before going back. To rotate a large journal, stop all writers, fully sync every replica, back up, initialize a new directory from the converged journal and switch all machines together. A late writer on the old directory won't reach the new one.
