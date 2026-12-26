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
Existing object and single-file boards stay in their current format. Done tasks are hidden after 24 hours, not automatically deleted.

### Share a board with ownCloud

Shared storage is opt-in. Use the same build on both machines and start with a disposable copy if this is your first trial.

1. Close crossoff on both devices, let ownCloud catch up, and reconcile any existing conflict copies. Choose the machine with the board you want to keep. Use a **new** ownCloud directory alongside, not inside, your existing data directory.
2. On that machine:

   ```sh
   crossoff migrate --dry-run "$HOME/ownCloud/crossoff-shared"
   crossoff migrate "$HOME/ownCloud/crossoff-shared"
   ```

   Migration verifies a private local backup and preserves the original files, including legacy metadata. It activates the new board on this device only.
3. Let ownCloud download the new directory, make it available offline, and run this on the other device:

   ```sh
   crossoff join "$HOME/ownCloud/crossoff-shared"
   ```

You don't edit `config.toml` for this. Once set up, you can start crossoff before ownCloud. Different fields merge; if the same field changes offline on both devices, both alternatives are kept. See `crossoff doctor`, `crossoff conflicts`, and the [operating guide](docs/shared-storage-operations.md).

Don't share mutable `objects` or `single-file` stores if you plan to edit on both devices. The old experimental `--init-journal` is not the migration tool and should only be used with disposable data.

## License

MIT
