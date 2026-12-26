# crossoff

A keyboard-first terminal task manager with optional mouse controls, built in Rust.

![Dragging a task between lanes, editing its checklist, and completing it in crossoff](demo/demo.gif)

[Watch the demo as an MP4](demo/demo.mp4)

## Features

- Kanban board with ToDo, In Progress, and Done lanes
- Drag and drop between lanes, double-click to edit, or use keyboard shortcuts
- Task cards with due dates, label pills, checklist progress, and timer chips
- Tasks with labels, due dates, descriptions, and checklists
- Prioritize tasks to the top of a lane
- Start/stop time tracking per task with one active timer globally
- Centered detail and edit views, plus fuzzy search
- Eight built-in themes
- XDG-aware storage with atomic saves and backup fallback

## Install

**Pre-built binaries**

Download the matching binary from the [Releases](../../releases) page, then:

```sh
chmod +x crossoff-*
mv crossoff-* /usr/local/bin/crossoff
```

**From source**

```sh
cargo install --git https://github.com/marschall-sh/crossoff
```

## Uninstall

```sh
cargo uninstall crossoff
```

If installed manually:

```sh
rm /usr/local/bin/crossoff
rm -rf ~/.config/crossoff ~/.local/share/crossoff
```

## Controls

### Keyboard shortcuts

| Key | Action |
|---|---|
| `↑` / `↓` or `j` / `k` | Navigate tasks |
| `←` / `→` or `h` / `l` or `Tab` / `Shift+Tab` | Switch kanban lane |
| `H` / `L` | Move task between lanes |
| `q` / `Esc` | Close task details |
| `Enter` | Open task details |
| `Space` | Mark task done / undo done |
| `n` / `e` / `d` | New / edit / delete task |
| `p` | Toggle task priority |
| `t` | Start / stop timer on task |
| `/` | Fuzzy search |
| `Ctrl+S` | Save in editors |
| `?` | Help |
| `q` | Quit app / close details |

### Mouse controls

Click a lane to focus it, click a card to select it, or double-click a card to edit it. Use `Enter` or the Detail button to view details. Double-click the description or other content in Task Details to edit the task. Scroll over a lane to navigate its tasks.

Drag a card into another lane and release to move it. A floating preview follows the pointer, switching to a compact title in smaller terminals. The destination border turns blue, or green for Done. Dropping into Done completes the task and stops its timer; dragging it back reopens it. Press `Esc` or release outside the lanes to cancel. Cards keep their automatic sort order. The shortcut buttons run the same actions as the keyboard.

In the task editor, click a text field to position the cursor or click a metadata row to open its picker. Click a date to choose it, a label to toggle it, or a checklist box to mark an item done. Clicking checklist text selects the row without toggling it. Scroll to navigate lists, change calendar months, or read details and help.

Mouse capture is on by default. Set `mouse = false` and restart crossoff to use native terminal text selection instead.

### Editing a checklist

Open **Checklist** with `Enter`. Press `n` to add an item, then `Enter` to start the next one. Press `Enter` on a blank item to finish. Use `Space` to toggle, `e` to edit, or `d` to delete. Long items wrap; `PgUp` / `PgDn` page through an item taller than the dialog.

`Esc` cancels the current draft. From the list, `Esc` returns to the task. Press `Ctrl+S` in the task editor to save.

## Configuration

Config file:

`~/.config/crossoff/config.toml`

```toml
theme = "tokyo-night"
mouse = true

# Optional custom storage path.
# Use a directory unless storage = "single-file".
# data_dir = "/absolute/path/to/crossoff-data"
# data_dir = "/absolute/path/to/crossoff-data/data.json"
```

Available themes:

`tokyo-night` · `catppuccin-mocha` · `catppuccin-latte` · `dracula` · `gruvbox-dark` · `nord` · `solarized-light` · `rose-pine-dawn`

## Storage

By default, crossoff uses `$XDG_DATA_HOME/crossoff` or `~/.local/share/crossoff`.

- `storage = "objects"` (default): one JSON file per task and label. Existing `data.json` is imported with a `data.json.migrated-backup` copy. Saves only touch local changes, but two offline edits to one file can still conflict.
- `storage = "single-file"`: legacy local `data.json`, with a backup. Don't share this file between devices.
- `storage = "journal"` (experimental): for an ownCloud folder on multiple machines, including when a sync client starts late. Each save adds a uniquely named file. No server setup or credentials in crossoff.

### Share a board with ownCloud

> **Prototype: use a disposable board.** `--init-journal` omits legacy project definitions and task-to-project links. This is not a customer migration tool. See the [storage comparison](docs/storage-decision.md) and [proposed migration safeguards](docs/migration-spec.md).

1. Build this version on **both** machines. Close crossoff, finish syncing, back up your board, and reconcile any existing conflict copies. Pick the machine with the correct board.
2. On that machine only, **before changing your config**, export the configured board to a **new** directory under ownCloud:

   ```sh
   crossoff --init-journal "$HOME/ownCloud/crossoff-shared"
   ```

   Check the reported counts. The source stays in place. Wait for the new folder to sync; keep its entire contents available offline. Don't initialize the second device.
3. On each machine, set the local absolute path in `~/.config/crossoff/config.toml`:

   ```toml
   storage = "journal"
   data_dir = "/home/alex/ownCloud/crossoff-shared"
   ```

After setup you can start crossoff first. The board checks for new files every three seconds, pausing in dialogs, details and drags. A stopped ownCloud client still means **stale information** until it syncs. Different fields of a task merge; competing edits to the same field have one deterministic winner, not necessarily the latest by wall time. Explicit deletion beats editing.

Done tasks disappear after 24 hours. In objects and journal modes this hides them without deleting shared data. Tombstones and journal history are retained, including deleted content in the journal. **Do not prune individual files.** See [storage research, tests and rollback](docs/shared-storage.md).

## License

MIT
