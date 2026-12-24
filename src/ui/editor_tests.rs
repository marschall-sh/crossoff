use super::*;
use crate::app::TaskField;
use crate::model::{AppData, ChecklistItem, Label, Task, TaskLane};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn editor(field: TaskField) -> App {
    let mut app = App {
        data: AppData::default(),
        active_pane: ActivePane::Tasks,
        task_index: 0,
        task_lane: TaskLane::Inbox,
        detail_scroll: 0,
        input_mode: InputMode::Normal,
        theme: crate::theme::by_name("tokyo-night"),
        yank_buffer: String::new(),
        should_quit: false,
        copied_until: None,
    };
    app.data.tasks.push(Task::new("Parent task".into()));
    key(&mut app, KeyCode::Char('e'));
    let InputMode::TaskEdit(s) = &mut app.input_mode else {
        panic!()
    };
    s.active_field = field;
    app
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
            assert!(render(&app, w, h).contains("Help"));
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
