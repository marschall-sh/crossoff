# crossoff

A keyboard-first Kanban task manager for your terminal. Use it locally, or share a board across Linux and macOS with ownCloud. Mouse controls are optional.

![crossoff demo: moving a task, editing a checklist, and marking it done](demo/demo.gif)

[Watch the MP4 demo](demo/demo.mp4) · [Download the latest release](../../releases/latest) · [Shared storage guide](docs/shared-storage-operations.md)

## What you can do

- Move tasks between **ToDo**, **In Progress**, and **Done** with the keyboard or by dragging cards.
- Add due dates, labels, descriptions, and checklists. Pin priority tasks and find work with fuzzy search.
- Track time on tasks and review it in the task detail view.
- Switch between eight built-in themes or disable mouse capture for native terminal text selection.
- Work offline on two devices. Shared storage merges changes to different fields and keeps both alternatives when the same field changes concurrently.

## Install or update

Download the binary for your platform from [GitHub Releases](../../releases/latest):

| Platform | Release asset |
| --- | --- |
| Linux x86-64 | `crossoff-linux-x86_64` |
| Linux ARM64 | `crossoff-linux-aarch64` |
| macOS Apple Silicon | `crossoff-macos-aarch64` |
| macOS Intel | Build from source using Cargo |

For example, after downloading the Linux x86-64 binary:

```sh
mkdir -p "$HOME/.local/bin"
install -m 755 crossoff-linux-x86_64 "$HOME/.local/bin/crossoff"
```

Substitute the downloaded filename for your platform. Make sure the destination is on your `PATH`. When updating, replace the binary in its existing location (`command -v crossoff`) rather than installing a second copy.

**Build or update with Cargo:**

```sh
cargo install --locked --git https://github.com/marschall-sh/crossoff --tag v0.6.1
```

Run `crossoff` to open the board. Run `crossoff --version`, or press `?` in the app, to check which version you're using. Updating never opts you into shared storage or converts your board.

## Controls

| Key | Action |
| --- | --- |
| `↑` / `↓`, `j` / `k` | Navigate tasks |
| `←` / `→`, `h` / `l`, `Tab` / `Shift+Tab` | Switch lanes |
| `H` / `L` | Move the selected task to another lane |
| `Enter` | Open task details |
| `Space` | Mark done or reopen |
| `n` / `e` / `d` | Create, edit, or delete a task |
| `p` / `t` | Toggle priority or start/stop the timer |
| `/` | Search tasks |
| `Ctrl+S` | Save in the editor |
| `?` | Open help and see the version |
| `q` | Close details or quit from the board |

Click a card to select it, double-click to edit, or drag it to another lane. Press `Esc` or release outside the lanes to cancel a drag. Dragging to **Done** stops the task’s timer; dragging it back reopens it.

To edit a checklist, open the **Checklist** field with `Enter`. Use `n` to add an item, `Space` to toggle it, and `e` or `d` to edit or delete it. Pressing `Enter` on a blank item draft finishes entry. Press `Esc` to return to the task editor, then `Ctrl+S` to save.

## Share a board with ownCloud

Shared storage is optional. Use the same crossoff version on both devices. The first setup needs a complete sync; after that, you can start crossoff before ownCloud and work offline.

1. Close crossoff on both devices, let ownCloud finish syncing, and reconcile any existing ownCloud conflict copies. Pick the device with the board you want to keep.
2. On that device, choose a **new** ownCloud directory alongside your existing board, not inside it. Check the source path and counts in the dry run before migrating:

   ```sh
   crossoff migrate --dry-run "$HOME/ownCloud/crossoff-shared"
   crossoff migrate "$HOME/ownCloud/crossoff-shared"
   crossoff doctor
   ```

   Migration verifies a private backup, leaves the original files unchanged, and activates the new board locally. No `config.toml` changes are needed.
3. Wait for the new folder to sync. Make it available offline, then **join** it on the other device:

   ```sh
   crossoff join "$HOME/ownCloud/crossoff-shared"
   crossoff doctor
   ```

   Substitute that device’s local path if it differs. `doctor` should show the same board ID and a different writer ID. **Migrate once; join everywhere else.**

Changes appear while you browse once their files arrive. If you see **shared conflict**, two edits to the same field are still available; this is a crossoff warning, not an ownCloud conflict copy. Once both clients finish syncing, close crossoff and run `crossoff conflicts`. To choose an alternative, run `crossoff resolve WRITER SEQUENCE` using the IDs shown. See the [operating guide](docs/shared-storage-operations.md) for recovery, export, and rollback.

## Configuration and data

The config file is `~/.config/crossoff/config.toml` (or `$XDG_CONFIG_HOME/crossoff/config.toml`). See [the example config](config.example.toml).

```toml
theme = "tokyo-night"
mouse = true
# data_dir = "/absolute/path/to/local-board"
```

**Themes:** `tokyo-night`, `catppuccin-mocha`, `catppuccin-latte`, `dracula`, `gruvbox-dark`, `nord`, `solarized-light`, `rose-pine-dawn`.

- **Local board:** `$XDG_DATA_HOME/crossoff` or `~/.local/share/crossoff`. Existing object and single-file boards stay in their current format. Use shared storage, not a mutable single-file or object store, if both devices will edit offline.
- **Shared profile and backups:** `$XDG_STATE_HOME/crossoff` or `~/.local/state/crossoff`. Keep this directory private to each device and outside ownCloud. Only the shared board folder belongs in ownCloud.
- **Done tasks** are hidden after 24 hours, not automatically deleted.

To uninstall, run `cargo uninstall crossoff` if you used Cargo, or remove only the installed executable if you downloaded a binary. This keeps your board, configuration, and backups.

## License

[MIT](LICENSE)
