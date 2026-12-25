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
# Can be either a directory or a full .json file path.
# data_dir = "/absolute/path/to/crossoff-data"
# data_dir = "/absolute/path/to/crossoff-data/data.json"
```

Available themes:

`tokyo-night` · `catppuccin-mocha` · `catppuccin-latte` · `dracula` · `gruvbox-dark` · `nord` · `solarized-light` · `rose-pine-dawn`

## Storage

Default data path:

- `~/.local/share/crossoff/data.json`
- or `XDG_DATA_HOME/crossoff/data.json`

Storage uses sync-safe task files by default:

- `storage = "objects"` stores each task in an individual JSON file, avoiding whole-board overwrites when devices add or change different tasks offline
- this format writes 7-day tombstones for deleted and expired Done tasks, preventing stale devices from reviving them
- on first use, an existing `data.json` is migrated to `tasks/` and `labels/`, while `data.json.migrated-backup` is retained
- before sharing a folder, upgrade every device to a compatible crossoff version; let the first migration sync fully before starting crossoff on another device
- `storage = "single-file"` remains available only for legacy `data.json` compatibility

## License

MIT
