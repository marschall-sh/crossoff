# Migration contract for shared storage

**Design record.** The current opt-in implementation uses CLI commands instead of the proposed wizard. See the [operating guide](shared-storage-operations.md) for shipped behavior and verification, and the [layout comparison](storage-decision.md) for the design rationale. The old `--init-journal` does not implement this contract.

## Customer promise

An upgrade alone never opts a board into a new format, changes its path or rewrites it. Existing single-file and object users can keep using them. No network login or service is required. One person initializes a fresh destination once, and other installations **join**, never reinitialize. The original source and an independent backup remain available. No cleanup is necessary to try the new format.

Ship stale-session protections separately from any format migration. Specifically review the prototype's changed Done retention, tombstone lifetime, invalid-config handling and conflict-copy behavior before backporting. Release v0.3–v0.5 already auto-imports some legacy `data.json` files on first open; the proposed upgrade must detect legacy boards **before** invoking that path and require consent for conversion. Never call a mutating loader from discovery or dry-run.

## Release archaeology and a verified blocker

| Source | Detect and preserve |
|---|---|
| v0.1.0–0.1.3 | Default XDG/home `data.json`; projects and task-to-project links. |
| v0.1.4–0.1.6 | Also a configured directory or exact `.json` file, adjacent `.bak` and possibly `.tmp`. Time sessions from v0.1.5. |
| v0.2.x | Single file with projects, timers and lanes. Preserve manual position and pinned meaning; don't infer ordering from directory order. |
| v0.3.0–v0.5.0 | Default `store.json` version 1 plus UUID task, label and tombstone files; optional explicit `single-file`. `data.json` and `data.json.migrated-backup` may coexist with a newer object board. Do not merge those into it. |
| Experimental journal | Detect `board.json` and `events/` separately. Don't treat it as an empty object store. Require a dedicated validated replay/export path with archived history, or block and explain. |

I ran the actual `dc01972` prototype against five tagged demo JSON files in temporary single-file profiles. All source files remained byte-identical. The exported board passed task counts **but omitted every project and task project link**:

| Demo tag | Tasks before → after | Projects before → after |
|---|---:|---:|
| v0.1.0 | 6 → 6 | 2 → 0 |
| v0.1.6 | 5 → 5 | 3 → 0 |
| v0.2.5 | 4 → 4 | 1 → 0 |
| v0.3.2 and v0.5.0 | 4 → 4 each | 1 → 0 each |

These are repository fixtures, not customer data. Later demo files retained legacy fields even though v0.3 removed projects from `AppData`; they are not native object-store samples. The test compares values already present, ignoring newly supplied defaults. Reproduce in a full checkout with tags:

```sh
cargo build --locked
python3 -B research/shared_storage/audit_legacy.py
```

**Required change:** parse the original wire format before deserializing into today's UI model. Preserve projects, project links and supported-but-hidden fields in a lossless compatibility section keyed by stable IDs in the immutable seed. Keep them through round-trip export even if the UI no longer shows projects. Preserve unknown fields losslessly or block unsupported semantics, never just count tasks. If a past release already discarded projects, report the limitation and offer to inspect older backups; do not silently infer links from a potentially stale file.

## Proposed experience

1. On both machines close crossoff, upgrade all writers and let ownCloud finish. Make data available offline. Resolve any existing conflicted copies first. Choose one authoritative source. This coordination is needed for **cutover**, not everyday use.
2. On that machine run `crossoff migrate --dry-run` for an audit, or `crossoff migrate` for the same preview followed by confirmation. Choose a new sibling location under ownCloud, not a subdirectory of the old store. Crossoff generates a unique board ID and directory. No path changes by hand.
3. After the new board syncs, on Linux choose **Join existing board** in `crossoff migrate`. Offer matching sibling candidates by source fingerprint and show the board ID, path and counts. Allow explicit path selection for different mount layouts. Never guess based on folder name or auto-adopt without confirmation. Never initialize again just because sync hasn't arrived yet.
4. Confirm the shared board on both machines before resuming edits. If an old binary or offline machine later writes to the original, flag source drift and offer comparison. Do not overwrite, delete, or auto-import either board.

Example confirmation, not a permanent sync dashboard:

```text
 Share this board                              Step 1 of 2
 Source       ~/ownCloud/tasks          Objects v1
 Destination  ~/ownCloud/crossoff-<id>  New board
 Contents     142 tasks · 12 labels · 384 sessions
 Preserved    2 legacy projects · 8 deletion markers
 Backup       Local, outside sync · not created yet

 Your old board will not change. Finish syncing all devices first.
 [Enter] Back up & verify    [Esc] Cancel
```

Step 2 shows the verified backup location and counts, then **Use shared board** or **Keep current board**. No success claim about remote sync. If a matching destination already exists, lead with Join, not Create. If two offline migrations occurred, keep both distinct and block automatic consolidation.

## Safety gates and crash behavior

| Phase | Required behavior | If interrupted |
|---|---|---|
| Inspect | Read config strictly, honor XDG/custom paths and explicit mode. Distinguish missing, empty, unreadable and partially synced sources. No storage writes, lock files, backups, expirations or fallback conversion on dry-run. | No change. |
| Validate | Pin an inventory of source paths, lengths and content digests. Validate schema versions, ID uniqueness/syntax, filename↔ID consistency, timestamps, references and conflicts. Keep canonical semantic fingerprints separate from raw byte digests. Estimate space and check destination/backup paths, permissions and symlink aliases. | Show actionable problem and leave originals untouched. |
| Back up | With exclusive local access, write an independently readable, private local backup including raw files, config and inventory outside synchronized roots, not merely next to `data.json`. Ask for a safe location if uncertain. Reopen and verify bytes and inventory. Record phase and target ID durably outside the sync tree. | Incomplete backup cannot authorize activation. Resume or discard only verified tool-owned staging files. |
| Prepare | Convert a frozen copy, **not** live UI data. Build and verify the seed in local staging. Re-inventory source after backup and before activation; abort on drift. A local lock cannot stop ownCloud or old binaries. | Resume only when the source fingerprint and staged contents match; otherwise require a fresh audit. |
| Publish | Create a fresh unique destination exclusively. Publish a complete, validated, self-contained `board.json` via same-filesystem temporary file, flush/rename and directory sync where supported. No shared mutable current-board pointer. Never replace an existing seed. | Missing or invalid seed means not ready to join. A published seed without activation is harmless; resume by ID rather than creating another. |
| Verify | Read the published data through the new reader, round-trip to a lossless logical inventory, compare with the frozen source and show differences. Verify the backup again. | Any discrepancy blocks activation. Retain backup and report. |
| Activate | Obtain explicit confirmation and atomically switch **one local profile** containing the board ID, path, original source reference, backup reference and fresh writer identity. Flush it durably. Do not write an unknown storage enum to a synchronized legacy config: older releases can silently fall back to defaults. | Either old or new profile is active. On startup inspect the durable phase and actual profile before resuming. Never silently fall back to writing the old board if the new one is unavailable. |
| Join | Validate the seed and available writer files, compare the **initial** source fingerprint to the joining device's old board, back up that local source too, then activate locally with a distinct ID. A differing source requires review of unsynced local edits. | Stay on the old profile or in read-only recovery. No change to other devices. |

**Blockers:** invalid config; unsupported version; missing expected files; malformed JSON or duplicate keys; duplicate IDs; mismatched canonical filenames; unexplained conflicting copies anywhere relevant; ambiguous mixed stores; unverified backups; source drift; unsafe overlapping paths; insufficient space. A missing primary and a good `.bak` is a recovery choice, not implicit consent. Treat a task with a valid tombstone as hidden, preserve both records and report it. Never interpret a missing file as a confirmed delete. A folder scan cannot prove the desktop sync client has caught up.

**Round-trip inventory:** compare identities and field values, not just totals. Include source schema, projects and links, exact strings including Unicode/newlines, null vs absent where meaningful, creation/update timestamps, due dates, lane/completion and order, pin state, label definitions and assignments, checklist order/IDs/text/status, all timer intervals including open ones, hidden/expired tasks, deletion markers and preserved extensions. Document any deterministic defaults (e.g. missing pre-v0.2 lane), retain provenance and never insert wall-clock defaults during validation. No display filters or timer normalization in verification. Distinguish intentionally different ordering of object files from meaningful list order.

## Rollback and recovery

- **Before new edits:** switch the local profile back to the verified original after confirming no participating replica has edited the shared board. Keep the new directory and backup. Coordinate all participants; no local machine can establish this from an offline directory alone.
- **After edits:** reverting config alone would strand work. Reconcile all writers first, take a fresh backup of both layouts, export the latest resolved projection to a *new* legacy destination, verify all representable fields and report unsupported metadata. Block unattended lossy downgrade. Keep the full shared board, alternatives and history for recovery. Never overwrite the old board as part of rollback.
- **`doctor`:** read-only by default. Report board ID/format, source drift, local unsent changes, questionable writer revisions, unreadable files, alternatives, backup verification and recovery steps. No customer titles in default diagnostics. Never present “all devices synced” based solely on local file presence.

## Local validation before release

**Automate in CI:** tagged data fixtures plus native v1 object directories, tombstones older than seven days, original JSON plus migrated backup, custom direct file paths, missing lane/timestamps, Unicode, empty stores, `.bak` recovery, duplicate objects, active timers and projects. Assert zero writes for dry-run and ordinary open/quit. Inject interruption at every phase, disk full, permission failures and source changes between reads. Test idempotent restart and join, rollback before/after edits, disconnected writers and old binaries. Render each wizard state with Ratatui `TestBackend` at narrow/normal/wide dimensions and both light/dark themes. These migration tests are requirements, not tests already passed.

**Check locally on a Mac and Linux with a disposable ownCloud share:**

1. Use isolated config/data/state directories and synthetic customer fixtures, not your personal profile. Preview success, conflict, unavailable backup, interrupted migration and join in both terminals. Check contrast, font widths, wrapped paths, mouse targets, resize and Esc. In a narrow window the primary action and whether anything was written must remain visible.
2. Observe the source folder and ownCloud activity. Dry-run, cancel and read-only open/quit must cause no source writes. Migrate once, then join on the other machine. Verify different writer IDs and identical seed identity.
3. Stop Linux sync. Edit a Mac title; on Linux change the due date. Start ownCloud while crossoff is open. Both edits should appear without a restart or conflict copy. Repeat with Linux closed before sync, with a stale Done task reopened on Mac, and with an unsaved draft open during delivery.
4. Change the same title offline on both. Both versions must be recoverable without deleting a file. Resolve once and verify convergence. Exercise rapid same-length edits within one second, server version restoration, a missing bucket, two local processes, rollback and an old writer returning.
5. Measure initial download, directory scans, version storage, startup and save latency with 512 populated slots on the actual clients. Reject silent loss, unexpected source writes, unintended opt-in, or unresolved provider conflict copies before inviting customers.
