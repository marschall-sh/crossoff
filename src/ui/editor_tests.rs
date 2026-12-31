use super::*;
use crate::app::{DescriptionMode, TaskField};
use crate::model::{AppData, ChecklistItem, Label, Task, TaskLane};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn save(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
}

fn leave_clean_edit(app: &mut App) {
    key(app, KeyCode::Esc);
    assert!(matches!(app.input_mode, InputMode::Normal));
    assert_eq!(app.active_pane, ActivePane::Detail);
    key(app, KeyCode::Esc);
    assert_eq!(app.active_pane, ActivePane::Tasks);
}

#[test]
fn timer_and_unchanged_editor_do_not_dirty_unrelated_tasks() {
    let mut app = editor(TaskField::Title);
    let original = app.data.tasks[0].clone();
    save(&mut app);
    assert_eq!(app.data.tasks[0], original);
    leave_clean_edit(&mut app);
    let other = Task::new("other".into());
    app.data.tasks.push(other.clone());
    key(&mut app, KeyCode::Char('t'));
    assert_eq!(app.data.tasks[0].time_sessions.len(), 1);
    assert_eq!(app.data.tasks[1], other);
}

fn editor(field: TaskField) -> App {
    let mut app = App {
        store: crate::store::Store::memory(),
        storage_error: None,
        last_check: std::time::Instant::now(),
        data: AppData::default(),
        active_pane: ActivePane::Tasks,
        task_index: 0,
        task_lane: TaskLane::Inbox,
        detail_scroll: 0,
        input_mode: InputMode::Normal,
        theme: crate::theme::by_name("tokyo-night"),
        yank_buffer: String::new(),
        should_quit: false,
        clipboard: None,
        copy_feedback: None,
        mouse: Default::default(),
        mouse_enabled: true,
    };
    app.data.tasks.push(Task::new("Parent task".into()));
    key(&mut app, KeyCode::Char('e'));
    let InputMode::TaskEdit(s) = &mut app.input_mode else {
        panic!()
    };
    s.active_field = field;
    app
}

use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind as Kind};

fn point(app: &App, text: &str) -> (u16, u16) {
    let screen = render(app, 120, 35);
    // TestBackend includes a blank continuation cell after each wide glyph.
    screen
        .lines()
        .enumerate()
        .find_map(|(y, line)| {
            line.split_once(text)
                .map(|(before, _)| (before.chars().count() as u16, y as u16))
        })
        .unwrap_or_else(|| panic!("missing {text}: {screen}"))
}
fn mouse(app: &mut App, (column, row): (u16, u16), kind: Kind) {
    app.handle_mouse(MouseEvent {
        column,
        row,
        kind,
        modifiers: KeyModifiers::NONE,
    });
}
fn click(app: &mut App, text: &str) {
    let pos = point(app, text);
    mouse(app, pos, Kind::Down(Left));
    mouse(app, pos, Kind::Up(Left));
}

#[test]
fn description_escape_unwinds_modes_and_protects_the_draft() {
    let mut app = editor(TaskField::Description);
    app.handle_paste("draft");
    key(&mut app, KeyCode::Esc);
    for visual in ['v', 'V'] {
        key(&mut app, KeyCode::Char(visual));
        key(&mut app, KeyCode::Esc);
        assert!(matches!(&app.input_mode, InputMode::TaskEdit(s)
            if matches!(s.description_mode, DescriptionMode::Normal)));
    }
    key(&mut app, KeyCode::Char('d'));
    key(&mut app, KeyCode::Esc);
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s) if !s.description_pending_d));
    key(&mut app, KeyCode::Esc);
    assert!(
        matches!(&app.input_mode, InputMode::ConfirmDiscard(s) if s.description.text == "draft")
    );
    assert!(render(&app, 120, 35).contains("Unsaved Changes"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('i'));
    let pos = match &app.input_mode {
        InputMode::TaskEdit(s) => s.description.cursor,
        _ => panic!("expected to keep editing"),
    };
    save(&mut app);
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s)
        if matches!(s.description_mode, DescriptionMode::Insert) && s.description.cursor == pos));
    assert_eq!(app.data.tasks[0].description, "draft");
    key(&mut app, KeyCode::Esc);
    leave_clean_edit(&mut app);
}

#[test]
fn discard_requires_confirmation_and_covers_metadata() {
    let mut app = editor(TaskField::DueDate);
    let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 31);
    let InputMode::TaskEdit(s) = &mut app.input_mode else {
        panic!()
    };
    s.due_date = date;
    key(&mut app, KeyCode::Esc);
    assert!(matches!(&app.input_mode, InputMode::ConfirmDiscard(s) if s.due_date == date));
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.input_mode, InputMode::ConfirmDiscard(_)));
    click(&mut app, "y discard");
    assert!(matches!(app.input_mode, InputMode::Normal));
    assert_eq!(app.active_pane, ActivePane::Detail);
    assert_eq!(app.data.tasks[0].due_date, None);
}

#[test]
fn a_failed_write_leaves_the_draft_dirty_and_retryable() {
    let mut app = editor(TaskField::Title);
    let dir = std::env::temp_dir().join(format!("crossoff-edit-{}", uuid::Uuid::new_v4()));
    let config = crate::config::Config {
        data_dir: Some(dir.to_string_lossy().into_owned()),
        storage: crate::config::StorageMode::SingleFile,
        ..Default::default()
    };
    app.store = crate::store::Store::open(&config).unwrap().0;
    app.save().unwrap();
    // Replace the directory with a file so the next save fails even as root.
    let backup = dir.with_extension("backup");
    std::fs::rename(&dir, &backup).unwrap();
    std::fs::File::create(&dir).unwrap();
    app.handle_paste(" edited");
    save(&mut app);
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&backup, &dir).unwrap();
    assert_eq!(app.data.tasks[0].title, "Parent task");
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s) if s.save_error.is_some()));
    key(&mut app, KeyCode::Esc);
    assert!(
        matches!(&app.input_mode, InputMode::ConfirmDiscard(s) if s.title.text == "Parent task edited")
    );
    save(&mut app);
    let saved = crate::store::Store::open(&config).unwrap().1;
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(saved.tasks[0].title, "Parent task edited");
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s) if s.save_error.is_none()));
}

#[test]
fn saving_new_task_twice_updates_one_task_and_keeps_detail_selection() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    key(&mut app, KeyCode::Char('n'));
    save(&mut app);
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s)
        if s.editing_id.is_none() && s.save_error.is_some()));
    assert_eq!(app.data.tasks.len(), 1);
    app.handle_paste("New task");
    save(&mut app);
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s) if s.editing_id.is_some()));
    app.handle_paste(" updated");
    save(&mut app);
    assert_eq!(app.data.tasks.len(), 2);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.active_pane, ActivePane::Detail);
    assert_eq!(app.selected_task().unwrap().title, "New task updated");
}

#[test]
fn mouse_board_and_modal_isolation() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    let mut other = Task::new("Other card".into());
    other.lane = TaskLane::Todo;
    app.data.tasks.push(other);
    click(&mut app, "Other card");
    assert_eq!(app.task_lane, TaskLane::Todo);
    click(&mut app, "Other card");
    assert!(
        matches!(&app.input_mode, InputMode::TaskEdit(s) if s.editing_id == Some(app.data.tasks[1].id))
    );
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.active_pane, ActivePane::Detail);
    click(&mut app, "ToDo");
    assert_eq!(app.task_lane, TaskLane::Todo);
    click(&mut app, "Esc back");
    click(&mut app, "ToDo");
    assert_eq!(app.task_lane, TaskLane::Inbox);
    click(&mut app, "e edit");
    click(&mut app, "n new");
    assert_eq!(app.task_lane, TaskLane::Inbox);
    assert!(matches!(&app.input_mode,InputMode::TaskEdit(s) if s.editing_id.is_some()));
}
#[test]
fn double_click_description_edits_the_viewed_task() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    app.data.tasks[0].description = "Review the notes".into();
    let id = app.data.tasks[0].id;
    key(&mut app, KeyCode::Enter);
    click(&mut app, "Review the notes");
    assert_eq!(app.active_pane, ActivePane::Detail);
    assert!(matches!(app.input_mode, InputMode::Normal));
    click(&mut app, "Review the notes");
    assert!(matches!(&app.input_mode, InputMode::TaskEdit(s) if s.editing_id == Some(id)));
}

#[test]
fn dragging_previews_destination_and_cancels_without_moving() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    let from = point(&app, "Parent task");
    let to = point(&app, "In Progress");
    for cancel in [true, false] {
        mouse(&mut app, from, Kind::Down(Left));
        mouse(&mut app, to, Kind::Drag(Left));
        let screen = render(&app, 120, 35);
        assert_eq!(screen.matches("Parent task").count(), 2);
        assert!(!screen.contains("Drop here"));
        assert_eq!(app.data.tasks[0].lane, TaskLane::Inbox);
        if cancel {
            key(&mut app, KeyCode::Esc);
            mouse(&mut app, to, Kind::Up(Left));
        } else {
            mouse(&mut app, (0, 0), Kind::Up(Left));
        }
        assert_eq!(render(&app, 120, 35).matches("Parent task").count(), 1);
        assert_eq!(app.data.tasks[0].lane, TaskLane::Inbox);
    }
}

#[test]
fn floating_card_tracks_pointer_and_dims_source() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    let from = point(&app, "Parent task");
    mouse(&mut app, from, Kind::Down(Left));
    let mut term = Terminal::new(TestBackend::new(120, 35)).unwrap();
    for (x, color) in [
        (50, app.theme.accent),
        (56, app.theme.accent),
        (84, app.theme.success),
    ] {
        assert!(app.handle_mouse(MouseEvent {
            column: x,
            row: 16,
            kind: Kind::Drag(Left),
            modifiers: KeyModifiers::NONE
        }));
        term.draw(|f| draw(f, &app)).unwrap();
        let buf = term.backend().buffer();
        assert_eq!(buf[(x, 16)].symbol(), "P");
        assert!(buf[from].modifier.contains(Modifier::DIM));
        assert_eq!(buf[(x, 3)].fg, color);
    }
}

#[test]
fn compact_preview_stays_visible_at_edges() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    render(&app, 64, 18);
    mouse(&mut app, (7, 8), Kind::Down(Left));
    for pos in [(63, 17), (0, 0)] {
        mouse(&mut app, pos, Kind::Drag(Left));
        let screen = render(&app, 64, 18);
        assert!(screen.contains("⠿ Parent task"), "{screen}");
    }
}

#[test]
fn mouse_buttons_hover_cancel_and_resize() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    let pos = point(&app, "n new");
    let bg = |app: &App| {
        let mut term = Terminal::new(TestBackend::new(120, 35)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        term.backend().buffer()[pos].bg
    };
    assert_eq!(bg(&app), app.theme.bg_card);
    mouse(&mut app, pos, Kind::Moved);
    assert_eq!(bg(&app), app.theme.bg_selected);
    mouse(&mut app, pos, Kind::Down(Left));
    assert_eq!(bg(&app), app.theme.accent);
    mouse(&mut app, (0, 0), Kind::Up(Left));
    assert!(matches!(app.input_mode, InputMode::Normal));
    render(&app, 60, 20);
    mouse(&mut app, pos, Kind::Down(Left));
    mouse(&mut app, pos, Kind::Up(Left));
    assert!(matches!(app.input_mode, InputMode::Normal));
}

#[test]
fn mouse_wheel_uses_hovered_lane_and_stops_at_end() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    for i in 0..8 {
        let mut t = Task::new(format!("Task {i}"));
        t.lane = TaskLane::Todo;
        app.data.tasks.push(t);
    }
    let pos = point(&app, "In Progress");
    for _ in 0..10 {
        mouse(&mut app, pos, Kind::ScrollDown);
        render(&app, 120, 35);
    }
    assert_eq!((app.task_lane, app.task_index), (TaskLane::Todo, 7));
    mouse(&mut app, pos, Kind::ScrollUp);
    assert_eq!(app.task_index, 6);
}

#[test]
fn mouse_labels_and_text_cursor() {
    let mut app = editor(TaskField::Title);
    app.data
        .labels
        .push(Label::new("Review".into(), "blue".into()));
    click(&mut app, "Labels");
    click(&mut app, "Review");
    click(&mut app, "Enter apply");
    click(&mut app, "Type a description");
    app.handle_paste("東京abc");
    click(&mut app, "abc");
    app.handle_paste("!");
    let InputMode::TaskEdit(s) = &app.input_mode else {
        panic!()
    };
    assert_eq!(s.description.text, "東京!abc");
    assert_eq!(s.label_ids.len(), 1);
}

#[test]
fn mouse_search_and_delete_cancel() {
    let mut app = editor(TaskField::Title);
    leave_clean_edit(&mut app);
    let mut other = Task::new("Unique result".into());
    other.lane = TaskLane::Todo;
    app.data.tasks.push(other);
    click(&mut app, "/ search");
    app.handle_paste("uniq");
    click(&mut app, "Unique result");
    assert_eq!(app.task_lane, TaskLane::Todo);
    key(&mut app, KeyCode::Char('d'));
    click(&mut app, "Esc cancel");
    assert!(matches!(app.input_mode, InputMode::Normal));
    assert_eq!(app.data.tasks.len(), 2);
}

#[test]
fn mouse_picker_and_checklist() {
    let mut app = editor(TaskField::Title);
    if let InputMode::TaskEdit(s) = &mut app.input_mode {
        s.checklist.push(ChecklistItem::new("Test item".into()));
    }
    click(&mut app, "Checklist");
    click(&mut app, "☐");
    click(&mut app, "Esc back");
    click(&mut app, "Due date");
    click(&mut app, "▶");
    click(&mut app, " 15");
    let InputMode::TaskEdit(s) = &app.input_mode else {
        panic!()
    };
    assert!(s.checklist[0].done);
    assert_eq!(s.due_date.unwrap().format("%d").to_string(), "15");
}

fn render(app: &App, w: u16, h: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| draw(f, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(w as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn unselected_cards_use_a_distinct_theme_surface() {
    for name in [
        "tokyo-night",
        "catppuccin-mocha",
        "catppuccin-latte",
        "dracula",
        "gruvbox-dark",
        "nord",
        "solarized-light",
        "rose-pine-dawn",
    ] {
        let mut app = editor(TaskField::Title);
        app.input_mode = InputMode::Normal;
        app.theme = crate::theme::by_name(name);
        app.data.tasks.push(Task::new("Unselected card".into()));
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|f| draw(f, &app)).unwrap();
        let cell = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .find(|c| c.symbol() == "U")
            .unwrap();
        assert_eq!(cell.bg, app.theme.bg_card, "{name}");
        assert_ne!(cell.bg, app.theme.bg, "{name}");
        assert_ne!(cell.bg, app.theme.bg_selected, "{name}");
    }
}

#[test]
fn board_shows_running_background_and_completed_age() {
    let mut app = editor(TaskField::Title);
    app.input_mode = InputMode::Normal;
    app.data.tasks.push(Task::new("Running work".into()));
    app.data.tasks[1].lane = TaskLane::Todo;
    app.data.tasks[1]
        .time_sessions
        .push(crate::model::TimeSession::new_started());
    let mut done = Task::new("Finished work".into());
    done.done = true;
    done.lane = TaskLane::Done;
    done.done_at = Some(chrono::Utc::now() - chrono::Duration::minutes(12));
    app.data.tasks.push(done);
    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    terminal.draw(|f| draw(f, &app)).unwrap();
    let buf = terminal.backend().buffer();
    let text = buf.content.iter().map(|c| c.symbol()).collect::<String>();
    assert!(text.contains("12m ago"));
    let running = buf.content.iter().position(|c| c.symbol() == "R").unwrap();
    assert_eq!(buf.content[running].bg, app.theme.bg_running);
    assert!(text.contains("00:00:"));
}

#[test]
fn tiny_terminals_do_not_panic() {
    let mut app = editor(TaskField::Title);
    app.input_mode = InputMode::Normal;
    for (w, h) in [(1, 1), (10, 4), (24, 8), (32, 12), (40, 16)] {
        let _ = render(&app, w, h);
        key(&mut app, KeyCode::Enter);
        let _ = render(&app, w, h);
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('/'));
        let _ = render(&app, w, h);
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('?'));
        let _ = render(&app, w, h);
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn dialogs_remain_readable_across_sizes_and_themes() {
    for name in ["tokyo-night", "catppuccin-latte", "solarized-light"] {
        let mut app = editor(TaskField::Title);
        app.theme = crate::theme::by_name(name);
        app.input_mode = InputMode::Normal;
        for (w, h) in [(40, 16), (80, 24), (160, 45)] {
            key(&mut app, KeyCode::Char('/'));
            assert!(render(&app, w, h).contains("Search"));
            key(&mut app, KeyCode::Esc);
            key(&mut app, KeyCode::Char('?'));
            let screen = render(&app, w, h);
            assert!(screen.contains("Help"));
            assert!(screen.contains(crate::VERSION_LABEL));
            key(&mut app, KeyCode::Esc);
        }
    }
}

#[test]
fn rapid_entry_and_cancel_do_not_leave_empty_items() {
    let mut app = editor(TaskField::Checklist);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('n'));
    for value in ["first", "second", ""] {
        app.handle_paste(value);
        key(&mut app, KeyCode::Enter);
    }
    key(&mut app, KeyCode::Char('n'));
    app.handle_paste("discard");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('e'));
    app.handle_paste(" edited");
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    let InputMode::TaskEdit(s) = &app.input_mode else {
        panic!()
    };
    assert_eq!(
        s.checklist
            .iter()
            .map(|i| i.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "second edited"]
    );
}

#[test]
fn long_checklist_follows_selection_and_input() {
    let mut app = editor(TaskField::Checklist);
    if let InputMode::TaskEdit(s) = &mut app.input_mode {
        s.checklist = (0..35)
            .map(|i| ChecklistItem::new(format!("Item {i}")))
            .collect();
    }
    key(&mut app, KeyCode::Enter);
    for _ in 0..34 {
        key(&mut app, KeyCode::Down);
    }
    assert!(render(&app, 80, 24).contains("Item 34"));
    key(&mut app, KeyCode::Char('e'));
    app.handle_paste(&format!("{} END", "東京 café ".repeat(25)));
    for (w, h) in [(48, 16), (80, 24), (160, 45)] {
        assert!(render(&app, w, h).contains("END"));
    }
    key(&mut app, KeyCode::Home);
    assert!(render(&app, 80, 24).contains("Item 34"));
}

#[test]
fn completed_item_strikes_text_but_not_row_padding() {
    let mut app = editor(TaskField::Checklist);
    if let InputMode::TaskEdit(s) = &mut app.input_mode {
        let mut item = ChecklistItem::new("Finished".into());
        item.done = true;
        s.checklist.push(item);
    }
    key(&mut app, KeyCode::Enter);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| draw(f, &app)).unwrap();
    let cells = &terminal.backend().buffer().content;
    let start = cells.iter().position(|c| c.symbol() == "☑").unwrap() + 2;
    assert_eq!(cells[start].symbol(), "F");
    assert!(cells[start..start + 8]
        .iter()
        .all(|c| c.modifier.contains(Modifier::CROSSED_OUT)));
    assert!(!cells[start + 8].modifier.contains(Modifier::CROSSED_OUT));
}

#[test]
fn oversized_row_can_be_read_without_editing() {
    let mut app = editor(TaskField::Checklist);
    if let InputMode::TaskEdit(s) = &mut app.input_mode {
        s.checklist.push(ChecklistItem::new(format!(
            "START {} END",
            "long ".repeat(90)
        )));
    }
    key(&mut app, KeyCode::Enter);
    assert!(render(&app, 48, 16).contains("START"));
    for _ in 0..4 {
        key(&mut app, KeyCode::PageDown);
    }
    assert!(render(&app, 48, 16).contains("END"));
    for _ in 0..4 {
        key(&mut app, KeyCode::PageUp);
    }
    assert!(render(&app, 48, 16).contains("START"));
}

#[test]
fn cursor_stays_inside_new_item_after_wide_text() {
    let mut app = editor(TaskField::Checklist);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('n'));
    app.handle_paste(&"東京é".repeat(40));
    let mut terminal = Terminal::new(TestBackend::new(48, 16)).unwrap();
    terminal.draw(|f| draw(f, &app)).unwrap();
    let caret = terminal.get_cursor_position().unwrap();
    let popup = editor::picker_area(Rect::new(0, 0, 48, 16), false);
    assert!(caret.x < popup.right() - 1 && caret.x > popup.x + 4);
    assert_eq!(
        terminal.backend().buffer()[(caret.x - 1, caret.y)].symbol(),
        "é"
    );
}

#[test]
fn child_dialogs_keep_task_visible_and_wrap_rows() {
    for field in [TaskField::Labels, TaskField::Checklist, TaskField::DueDate] {
        let mut app = editor(field);
        app.data.labels = (0..40)
            .map(|i| Label::new(format!("Label {i}"), "blue".into()))
            .collect();
        if let InputMode::TaskEdit(s) = &mut app.input_mode {
            s.checklist.push(ChecklistItem::new(format!(
                "{}wrapped tail",
                "word ".repeat(20)
            )));
        }
        key(&mut app, KeyCode::Enter);
        let screen = render(&app, 100, 30);
        assert!(screen.contains("Parent task"));
        if field == TaskField::Checklist {
            assert!(screen.contains("wrapped tail"));
        }
        if field == TaskField::Labels {
            for _ in 0..39 {
                key(&mut app, KeyCode::Down);
            }
            assert!(render(&app, 80, 24).contains("Label 39"));
            key(&mut app, KeyCode::Char('n'));
            assert!(render(&app, 100, 30).contains("Parent task"));
        }
    }
}
