# Shared storage: choose bounded per-device state for the next trial

**Status: implemented as an opt-in trial.** See the [operating guide](shared-storage-operations.md) for the actual CLI and remaining live validation. This supersedes the rollout recommendation in [the first experiment](shared-storage.md). That branch's `journal` is a useful control, not the format to migrate customers to. The [migration contract](migration-spec.md) is a separate release gate.

## Decision

Use one immutable starting board and **up to 256 small files per writer**, created only on first edit to that part of the board. The Mac never rewrites Linux's files, and vice versa. A save replaces the latest values of changed fields in the relevant file, not the whole board, not the other writer's contributions, and not an ever-growing list of actions. No age-based pruning, shared counter, shared mutable manifest, checkpoint election or device acknowledgements are required for normal operation.

For this two-machine case that means **at most 512 data files plus the starting board**, whether there are 100 or 100,000 edits, assuming two stable writer identities. A reinstall that loses local identity adds a new writer. This bounds file count, **not bytes**. It also trades away a permanent history of every intermediate edit. Use backups for history, not the sync protocol.

Why not one state file per device? Even a *sparse* file containing only the writer's changes became expensive to replace. Why not segments? They perform well when all devices acknowledge snapshots. Keeping safe recovery, handling delayed deletion, and retiring old devices add complexity for a personal board. This is a choice between the specific layouts tested, not a claim that all log designs require acknowledgements.

## What was measured

`research/shared_storage/compare.py` generated the same 10,950 edits per year for each layout. Two writers alternate every 15 edits. One edit changes one register. The small and large boards have 100 and 1,000 tasks respectively. Churn keeps 100 live tasks but adds and deletes five per day, retaining tombstones and payloads. The size experiment assumes each writer saw prior edits; offline delivery is tested separately.

- **Log:** each writer replaces an active segment of up to 64 records, seals it and creates a cumulative snapshot every eight segments. Two counts show immediate safe cleanup vs no cleanup. Snapshots carry that writer's latest field values and causal metadata. No charge for acknowledgement traffic.
- **State:** same record format and metadata. Replace a writer's sparse map, partitioned into 1, 16, 64 or 256 slots by the first byte of task UUID modulo slot count. No per-save history. Files are created lazily.
- **Published MiB** sums the actual compact JSON payload lengths for every replacement, including snapshots, assuming no batching. It is not measured network traffic. ownCloud may coalesce writes, keep versions or add metadata. The shared starting board, filesystem block overhead, cloud version history, caches and backups are excluded from all rows. Counts are end-of-run, not peak. All layouts were read back and checked against the merged full history.

| Workload | Layout | Files (no cleanup) | Retained KiB | Published MiB |
|---|---|---:|---:|---:|
| 100 tasks | Log | 14 (192) | 295 | 60.5 |
| | 1 slot | 2 | 171 | 805.4 |
| | 16 slots | 32 | 175 | 57.4 |
| | 64 slots | 100 | 184 | 20.5 |
| | **256 slots** | **174** | **193** | **11.7** |
| 1,000 tasks | Log | 14 (192) | 1,052 | 56.9 |
| | 1 slot | 2 | 982 | 2,945.8 |
| | 16 slots | 32 | 985 | 189.2 |
| | 64 slots | 128 | 998 | 51.1 |
| | **256 slots** | **502** | **1,046** | **16.7** |
| Churn | Log | 14 (192) | 1,783 | 74.7 |
| | 1 slot | 2 | 1,759 | 4,710.6 |
| | 16 slots | 32 | 1,762 | 300.8 |
| | 64 slots | 128 | 1,775 | 80.2 |
| | **256 slots** | **512** | **1,825** | **24.5** |
| Churn, 5 years | Log | 10 (962) | 8,819 | 562.5 |
| | 64 slots | 128 | 8,820 | 1,870.8 |
| | **256 slots** | **512** | **8,870** | **493.3** |

Five years changed the choice. At 64 slots the turnover workload rewrote almost four times as much as at 256. At 256, the five-year cost was about 277 KiB/day, without log cleanup. Uniform UUIDs matter: a board dominated by one enormous task will not get this distribution. Measure actual ownCloud initial indexing and version retention before freezing the slot count.

Seven warm reads of final files on Linux x86-64, Python 3.11, median parse + merge for 256 slots: 10 ms (100), 64 ms (1,000), 110 ms (churn), 731 ms (five years of churn). The corresponding five-year log was 742 ms. **These aren't crossoff timings.** The two designs retained similar amounts of information. Don't reread all files on every UI tick. Cache validated contributions locally, process changed files off the UI thread, and periodically reconcile the directory in case notifications were missed. Benchmark the Rust implementation separately.

## Protocol to prototype

```text
<new board UUID>/
  board.json                              immutable version, UUID, seed, source fingerprint
  writers/<mac-writer-uuid>/7a.json       only Mac writes here
  writers/<linux-writer-uuid>/7a.json     only Linux writes here
```

1. **Identity and durability.** Allocate a random writer ID per installation and board, never from a hostname, a config synced via dotfiles or a file in the shared folder. Hold an OS lock per local board; a second local instance is read-only. Persist sequences, the last accepted contributions, dirty writes and local recovery state outside the sync tree. Commit an intent locally before publishing via same-directory temporary file, flush and rename. Retry interrupted publication idempotently. Never recycle an identity after local state loss. A cloned profile must get a new ID before both copies write; two disconnected clones with identical identity cannot always be detected.
2. **Ownership.** A slot holds all current contributions by its owner for entities whose UUID starts with that byte. Child records route by parent task; label definitions use label UUID. Validate board, schema, owner, slot, revision and complete payload. Never write another writer's slot. Don't treat directory absence as deletion. Keep a durable local copy of accepted slots and reject regressions, missing prior entries without protocol justification, malformed or foreign files and divergent same-revision payloads. Quarantine conflicts logically, not by moving customer files. Don't overwrite a questionable own slot; preserve pending edits for recovery. A newly installed device cannot prove that all files have arrived.
3. **Per-field causality.** A field value carries `(writer, sequence)` and the per-writer maximum revisions of that **field** it supersedes, including inherited context. Its own previous edits are implicit. Use unique sequence numbers per record. Increment only for user changes, not for rendering, sync, expiration, or unchanged saves. Compare editor output to the version the user actually edited. Carry forward that writer's own prior context; never mark an unseen remote update as observed just because a different slot has a higher sequence. Accumulating the latest contribution per writer per field is sufficient under this exclusive, monotone writer rule.
4. **Merge.** Union contributions, drop causally covered values in the projection, retain concurrent alternatives. Equal values need no prompt; differing concurrent text requires a recoverable choice, not a silent timestamp winner. Display the same provisional choice everywhere (stable writer-ID ordering) with a small conflict indicator. A resolution writes a value covering all displayed alternatives, even if the chosen text is unchanged. No writes on receipt. For example, offline edits to title and due date both apply. Two offline titles remain available until resolved. A remote upload arriving while a draft is open must not change its base.
5. **Domain rules.** A task has an immutable creation identity and independent edits. Treat lane/done/done-at and pinned/position as coupled groups. Checklist entries, label links and timer sessions need stable identities. Explicit task deletion wins over stale edits; retain a permanent marker and allow recovery as a new ID. A 24-hour Done timeout is a view filter only. Do not lose timer history when two devices start timers: retain both sessions and project a single active timer deterministically. Cross-slot operations require a durable local batch with retry; remote views can be temporarily partial. Don't repair a partial view by writing it back.
6. **Growth.** Rewriting an existing field replaces that writer's previous value. New tasks, deleted identities, sessions, checklist entries and writers still cost space. Report totals and affected writers in diagnostics. Don't silently discard old tombstones. For unusually large stores, support explicit rollover only after reconciling all writers and backing up the old board. A new board UUID fences stale writers; late edits to the archived board require review, not automatic import. Do not provide unattended destructive cleanup in the first release.

## Confidence and limits

The model exercises 250 seeded partition schedules across log, one-file and 256-slot delivery, duplicates, old versions arriving late, rejoining after three checkpoints, causal resolution, delete-vs-edit, a missing lower sequence, foreign boards and one detectable writer fork. It keeps received versions in memory: this models a durable receiver, **not** an ownCloud client actually rolling a file back. The log test models the final checkpoint and late arrivals, not a crash-safe checkpoint/ack implementation. It does not simulate UI, locking, timers, filesystem crashes, full migration or a live server.

```sh
python3 -B research/shared_storage/compare.py
python3 -B research/shared_storage/compare.py --long
python3 -B research/shared_storage/test_compare.py -v
```

Next gate: follow the [local trial plan](migration-spec.md#local-validation-before-release) on actual Mac and Linux clients. Reject this design if the provider repeatedly creates conflict copies under exclusive slot ownership or misses same-size rapid rewrites. In that case prefer uniquely named immutable files and a separately tested checkpoint protocol over guessing whether a mutable slot is current.
