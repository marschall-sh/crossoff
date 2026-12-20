mod detail;
mod dialogs;
mod tasks;

use chrono::Local;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use crate::app::{format_duration_compact, ActivePane, App, InputMode};

pub fn draw(f: &mut Frame, app: &App) {
    let theme = app.theme;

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
    draw_status_bar(f, app, chunks[1]);
    match &app.input_mode {
        InputMode::TaskEdit(state) => dialogs::draw_task_edit(f, app, state),
        InputMode::DatePicker(state) => dialogs::draw_date_picker(f, app, state),
        InputMode::LabelPicker(state) => dialogs::draw_label_picker(f, app, state),
        InputMode::ChecklistEditor(state) => dialogs::draw_checklist_editor(f, app, state),
        InputMode::Search(state) => dialogs::draw_search(f, app, state),
        InputMode::ConfirmDelete(target) => dialogs::draw_confirm_delete(f, app, target),
        InputMode::Help => dialogs::draw_help(f, app),
        InputMode::Normal => {}
    }
}

fn draw_content(f: &mut Frame, app: &App, area: Rect) {
    draw_right_pane(f, app, area);
}

fn draw_right_pane(f: &mut Frame, app: &App, area: Rect) {
    tasks::draw(f, app, area);
    if app.active_pane == ActivePane::Detail {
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

    // Task stats
    let tasks = app.tasks_for_selected_project();
    let active_count = tasks.iter().filter(|t| !t.done).count();
    let overdue_count = tasks
        .iter()
        .filter(|t| !t.done && t.due_date.map(|d| d < today).unwrap_or(false))
        .count();

    let mut stats_spans: Vec<Span> = vec![Span::raw("  ")];
    stats_spans.push(Span::styled(
        format!("{}", active_count),
        Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
    ));
    stats_spans.push(Span::styled(
        if active_count == 1 { " task" } else { " tasks" },
        Style::default().fg(theme.fg_dim),
    ));
    if overdue_count > 0 {
        stats_spans.push(Span::styled("  ", Style::default()));
        stats_spans.push(Span::styled(
            format!("{}", overdue_count),
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
        ));
        stats_spans.push(Span::styled(" overdue", Style::default().fg(theme.error)));
    }
    if let Some((title, seconds)) = app.running_task_summary() {
        let display_title = if title.chars().count() > 20 {
            format!("{}…", title.chars().take(20).collect::<String>())
        } else {
            title
        };
        stats_spans.push(Span::styled("  ", Style::default()));
        stats_spans.push(Span::styled("●", Style::default().fg(theme.accent)));
        stats_spans.push(Span::styled(" ", Style::default()));
        stats_spans.push(Span::styled(display_title, Style::default().fg(theme.fg)));
        stats_spans.push(Span::styled(" ", Style::default()));
        stats_spans.push(Span::styled(
            format_duration_compact(seconds),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Key hints
    let hint_spans = match app.active_pane {
        ActivePane::Tasks => build_hints(
            &[
                ("h/l", "lane"),
                ("H/L", "move"),
                ("Space", "done"),
                ("Enter", "detail"),
                ("n", "new"),
                ("e", "edit"),
                ("p", "priority"),
                ("t", "timer"),
                ("?", "help"),
            ],
            theme,
        ),
        ActivePane::Detail => build_hints(
            &[
                ("\u{2191}\u{2193}", "scroll"),
                ("e", "edit"),
                ("y/Y/c", "copy"),
                ("q/Esc", "back"),
                ("/", "search"),
                ("?", "help"),
            ],
            theme,
        ),
    };

    // Calculate widths and padding
    let stats_width: usize = stats_spans.iter().map(|s| s.content.len()).sum();
    let hint_width: usize = hint_spans.iter().map(|s| s.content.len()).sum();
    let used = stats_width + hint_width;
    let padding = (bar_area.width as usize).saturating_sub(used + 1);

    let mut spans = stats_spans;
    spans.push(Span::raw(" ".repeat(padding)));
    spans.extend(hint_spans);

    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.header_bg));
    f.render_widget(bar, bar_area);
}

fn build_hints<'a>(hints: &[(&'a str, &'a str)], theme: &crate::theme::Theme) -> Vec<Span<'a>> {
    let mut spans = Vec::new();
    for (i, (key, desc)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", Style::default().fg(theme.fg_dim)));
        }
        spans.push(Span::styled(
            *key,
            Style::default()
                .fg(theme.key_hint)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {}", desc),
            Style::default().fg(theme.fg_dim),
        ));
    }
    spans
}

pub fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
}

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
