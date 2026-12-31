mod detail;
mod dialogs;
mod editor;
mod tasks;

use chrono::Local;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use crate::app::{ActivePane, App, InputMode};

pub fn draw(f: &mut Frame, app: &App) {
    let theme = app.theme;

    app.mouse.layer();
    let full_area = f.area();
    let bg = Block::default().style(Style::default().bg(theme.bg));
    f.render_widget(bg, full_area);

    // Keep a subtle outer margin so panes don't touch terminal borders.
    let app_area = Rect::new(
        full_area.x.saturating_add(1),
        full_area.y.saturating_add(1),
        full_area.width.saturating_sub(2),
        full_area.height.saturating_sub(2),
    );

    let chunks = Layout::vertical([
        Constraint::Min(3),    // content
        Constraint::Length(2), // footer spacing + status bar
    ])
    .split(app_area);

    draw_content(f, app, chunks[0]);
    draw_status_bar(f, app, tasks::board_area(chunks[1]));
    if !matches!(app.input_mode, InputMode::Normal) {
        app.mouse.layer();
    }
    let parent = match &app.input_mode {
        InputMode::TaskEdit(s) | InputMode::ConfirmDiscard(s) => Some(s),
        InputMode::DatePicker(s) => Some(&s.task_state),
        InputMode::LabelPicker(s) => Some(&s.task_state),
        InputMode::ChecklistEditor(s) => Some(&s.task_state),
        _ => None,
    };
    if let Some(task) = parent {
        if full_area.width < 24 || full_area.height < 12 {
            f.render_widget(ratatui::widgets::Clear, full_area);
            f.render_widget(Paragraph::new("Resize to 24×12 to edit"), full_area);
            return;
        }
        editor::dim(f, full_area);
        dialogs::draw_task_edit(f, app, task);
        if !matches!(app.input_mode, InputMode::TaskEdit(_)) {
            app.mouse.layer();
            editor::dim(f, editor::task_area(full_area));
        }
    }
    if matches!(
        app.input_mode,
        InputMode::Search(_) | InputMode::ConfirmDelete(_) | InputMode::Help
    ) {
        editor::dim(f, full_area);
    }
    match &app.input_mode {
        InputMode::TaskEdit(_) => {}
        InputMode::ConfirmDiscard(_) => dialogs::draw_confirm_discard(f, app),
        InputMode::DatePicker(state) => dialogs::draw_date_picker(f, app, state),
        InputMode::LabelPicker(state) => dialogs::draw_label_picker(f, app, state),
        InputMode::ChecklistEditor(state) => editor::draw_checklist(f, app, state),
        InputMode::Search(state) => dialogs::draw_search(f, app, state),
        InputMode::ConfirmDelete(target) => dialogs::draw_confirm_delete(f, app, target),
        InputMode::Help => dialogs::draw_help(f, app),
        InputMode::Normal => tasks::draw_drag(f, app),
    }
}

fn draw_content(f: &mut Frame, app: &App, area: Rect) {
    draw_right_pane(f, app, area);
}

fn draw_right_pane(f: &mut Frame, app: &App, area: Rect) {
    tasks::draw(f, app, area);
    if app.active_pane == ActivePane::Detail {
        app.mouse.layer();
        editor::dim(f, area);
        detail::draw(f, app, area);
    }
}

fn draw_status_bar(f: &mut Frame, app: &App, area: Rect) {
    let theme = app.theme;
    let today = Local::now().date_naive();

    // Keep one quiet spacer row above the status line for better visual balance.
    let footer_chunks = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(area);
    let bar_area = footer_chunks[1];

    let bg = Block::default().style(Style::default().bg(theme.header_bg));
    f.render_widget(bg, bar_area);

    if let Some(message) = &app.storage_error {
        f.render_widget(
            Paragraph::new(message.as_str()).style(Style::default().fg(theme.error)),
            bar_area,
        );
        return;
    }

    if let Some(message) = app.clipboard_message() {
        f.render_widget(
            Paragraph::new(message).style(Style::default().fg(theme.fg)),
            bar_area,
        );
        return;
    }

    // Task stats
    let tasks = app.tasks_for_selected_project();
    let active_count = tasks.iter().filter(|t| !t.done).count();
    let overdue_count = tasks
        .iter()
        .filter(|t| !t.done && t.due_date.map(|d| d < today).unwrap_or(false))
        .count();

    let mut stats = Line::from(vec![
        Span::styled(
            format!("{}", active_count),
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if active_count == 1 { " task" } else { " tasks" },
            Style::default().fg(theme.fg_dim),
        ),
    ]);
    if overdue_count > 0 {
        stats.spans.push(Span::styled(
            format!(" · {} overdue", overdue_count),
            Style::default().fg(theme.error),
        ));
    }
    let available = bar_area.width as usize;
    let left_width = stats.width().min(available);
    f.render_widget(
        stats,
        Rect::new(bar_area.x, bar_area.y, left_width as u16, 1),
    );

    let actions: &[(&str, &str)] = match app.active_pane {
        ActivePane::Tasks => &[
            ("?", "help"),
            ("n", "new"),
            ("e", "edit"),
            ("t", "timer"),
            ("/", "search"),
            ("Space", "done"),
            ("Enter", "detail"),
            ("H", "move ←"),
            ("L", "move →"),
            ("p", "priority"),
            ("d", "delete"),
            ("h", "lane ←"),
            ("l", "lane →"),
        ],
        ActivePane::Detail => &[
            ("Esc", "back"),
            ("e", "edit"),
            ("y", "copy"),
            ("Y", "markdown"),
            ("c", "description"),
            ("↑", "up"),
            ("↓", "down"),
            ("?", "help"),
        ],
    };
    let timer = app.running_task_summary();
    let timer_reserve = if timer.is_some() { 13 } else { 0 };
    let width = bar_area
        .width
        .saturating_sub(left_width as u16 + 2 + timer_reserve);
    let right_x = editor::buttons(
        f,
        Rect::new(bar_area.right() - width, bar_area.y, width, 1),
        app,
        actions,
        true,
    );
    if let Some((title, seconds)) = timer {
        let time = format!(
            "{:02}:{:02}:{:02}",
            seconds.max(0) / 3600,
            seconds.max(0) / 60 % 60,
            seconds.max(0) % 60
        );
        let room = right_x.saturating_sub(bar_area.x + left_width as u16 + 2) as usize;
        if room >= time.len() + 2 {
            let max_title = room.saturating_sub(time.len() + 3);
            let title = unicode_segmentation::UnicodeSegmentation::graphemes(title.as_str(), true)
                .scan(0usize, |width, g| {
                    *width += Span::raw(g).width();
                    (*width <= max_title).then_some(g)
                })
                .collect::<String>();
            let line = Line::from(vec![
                Span::styled("● ", Style::default().fg(theme.accent)),
                Span::styled(title, Style::default().fg(theme.fg)),
                Span::raw(" "),
                Span::styled(
                    time,
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
            ]);
            f.render_widget(
                line,
                Rect::new(
                    bar_area.x + left_width as u16 + 2,
                    bar_area.y,
                    room as u16,
                    1,
                ),
            );
        }
    }
}

pub fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}

#[cfg(test)]
mod editor_tests;

#[cfg(test)]
mod tests {
    use ratatui::{buffer::Buffer, layout::Rect};

    #[test]
    fn large_terminal_buffer_updates_keep_their_coordinates() {
        // More than 65,535 cells: older Ratatui versions wrapped the cell index.
        let area = Rect::new(0, 0, 600, 200);
        let previous = Buffer::empty(area);
        let mut current = Buffer::empty(area);
        current[(100, 150)].set_symbol("X");
        current[(599, 199)].set_symbol("Y");

        let changes = previous.diff(&current);
        assert_eq!(changes.len(), 2);
        assert_eq!((changes[0].0, changes[0].1), (100, 150));
        assert_eq!((changes[1].0, changes[1].1), (599, 199));
    }
}
