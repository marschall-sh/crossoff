use chrono::{Datelike, Local, NaiveDate};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use ratatui::Frame;

use crate::app::{format_duration_compact, ActivePane, App};
use crate::model::{label_color_rgb, Task, TaskLane};
use crate::theme::Theme;

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let theme = app.theme;
    let bg = Block::default().style(Style::default().bg(theme.bg));
    f.render_widget(bg, area);

    if area.width < 24 || area.height < 5 {
        return;
    }

    let area = board_area(area);
    let chunks = Layout::vertical([Constraint::Length(2), Constraint::Min(3)]).split(area);
    draw_board_header(f, app, chunks[0]);

    let board = chunks[1];
    let gutter = if board.width >= 90 { 2 } else { 1 };
    let lanes = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(gutter),
        Constraint::Fill(1),
        Constraint::Length(gutter),
        Constraint::Fill(1),
    ])
    .split(board);

    draw_lane(f, app, lanes[0], TaskLane::Inbox);
    draw_lane(f, app, lanes[2], TaskLane::Todo);
    draw_lane(f, app, lanes[4], TaskLane::Done);
}

// Painted last, without registering hit areas: the lane under the pointer
// remains the drop target even when the preview spans two columns.
pub(super) fn draw_drag(f: &mut Frame, app: &App) {
    let Some((source, grab, pointer)) = app.mouse.preview() else {
        return;
    };
    let Some(task) = app
        .data
        .tasks
        .iter()
        .find(|t| Some(t.id) == app.mouse.dragged_card())
    else {
        return;
    };
    let bounds = f.area();
    if bounds.width < 8 || bounds.height < 3 {
        return;
    }
    let compact = bounds.width < 90 || bounds.height < 21;
    let (width, height, dx, dy) = if compact {
        let width = (Span::raw(&task.title).width() + 6).clamp(16, 32) as u16;
        let width = width.min(bounds.width);
        (width, 3, grab.x.min(width - 2), 1)
    } else {
        (source.width.min(bounds.width), 5, grab.x, grab.y)
    };
    let area = Rect::new(
        pointer
            .x
            .saturating_sub(dx)
            .clamp(bounds.x, bounds.right() - width),
        pointer
            .y
            .saturating_sub(dy)
            .clamp(bounds.y, bounds.bottom() - height),
        width,
        height,
    );
    let theme = app.theme;
    super::editor::surface(f, area, theme);
    if compact {
        let line = Line::from(vec![
            Span::styled("⠿ ", Style::default().fg(theme.accent)),
            Span::styled(
                truncate(&task.title, width as usize - 6),
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
            ),
        ]);
        f.render_widget(
            Block::default().style(Style::default().bg(theme.bg_card)),
            area,
        );
        f.render_widget(line, Rect::new(area.x + 2, area.y + 1, width - 4, 1));
    } else {
        render_task_card(f, app, task, area, false);
    }
    f.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme.accent)),
        area,
    );
}

pub(super) fn board_area(area: Rect) -> Rect {
    let width = area.width.min(210);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y,
        width,
        area.height,
    )
}

fn draw_board_header(f: &mut Frame, app: &App, area: Rect) {
    let theme = app.theme;
    let tasks = app.tasks_for_selected_project();
    let active = tasks.iter().filter(|t| !t.done).count();
    let done = tasks.iter().filter(|t| t.done).count();

    let line = Line::from(vec![
        Span::styled(
            "  crossoff",
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ·  ", Style::default().fg(theme.fg_dim)),
        Span::styled(
            format!("{} active", active),
            Style::default().fg(theme.fg_dim),
        ),
        Span::styled("  ", Style::default()),
        Span::styled(format!("{} done", done), Style::default().fg(theme.success)),
    ]);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.bg)),
        Rect::new(area.x, area.y, area.width, 1),
    );
}

fn draw_lane(f: &mut Frame, app: &App, area: Rect, lane: TaskLane) {
    let theme = app.theme;
    use crate::mouse::Target;
    app.mouse.add(area, Target::Lane(lane));
    let tasks = app.tasks_for_lane(lane);
    let focused = app.active_pane == ActivePane::Tasks && app.task_lane == lane;
    let lane_color = lane_indicator_color(lane, theme);
    let target = app.mouse.drop_target(lane, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if target {
            if lane == TaskLane::Done {
                theme.success
            } else {
                theme.accent
            }
        } else if focused && app.mouse.dragged_card().is_none() {
            theme.border_active
        } else {
            theme.border
        }))
        .padding(Padding::new(1, 1, 0, 1))
        .style(Style::default().bg(theme.bg));
    let inner = block.inner(area);
    f.render_widget(block, area);

    draw_lane_header(f, app, inner, lane, tasks.len(), lane_color);

    let cards_area = Rect::new(
        inner.x,
        inner.y.saturating_add(3),
        inner.width,
        inner.height.saturating_sub(3),
    );

    if tasks.is_empty() {
        let msg = match lane {
            TaskLane::Inbox => "Add a task with n",
            TaskLane::Todo => "Move tasks here with L",
            TaskLane::Done => "Completed tasks stay 24h",
        };
        let empty = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme.border));
        let empty_inner = empty.inner(Rect::new(cards_area.x, cards_area.y, cards_area.width, 4));
        f.render_widget(
            empty,
            Rect::new(cards_area.x, cards_area.y, cards_area.width, 4),
        );
        f.render_widget(
            Paragraph::new(Span::styled(msg, Style::default().fg(theme.fg_dim)))
                .wrap(ratatui::widgets::Wrap { trim: true }),
            Rect::new(
                empty_inner.x + 1,
                empty_inner.y,
                empty_inner.width.saturating_sub(2),
                empty_inner.height,
            ),
        );
        return;
    }

    let card_height = 5;
    let gap = 1;
    let stride = card_height + gap;
    let max_cards = ((cards_area.height + gap) / stride).max(1) as usize;
    let max_cards_used_height = if max_cards == 0 {
        0
    } else {
        (max_cards as u16 - 1) * stride + card_height
    };
    let has_indicator_room = cards_area.height.saturating_sub(max_cards_used_height) >= 1;
    let reserve_more_indicator = tasks.len() > max_cards && !has_indicator_room && max_cards > 1;
    let visible = if reserve_more_indicator {
        max_cards.saturating_sub(1).max(1)
    } else {
        max_cards
    };
    let start = if focused && app.task_index >= visible {
        app.task_index + 1 - visible
    } else {
        0
    };
    let has_more_above = start > 0;
    let has_more_below = start + visible < tasks.len();

    for (visible_i, (i, task)) in tasks
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let y = cards_area.y + visible_i as u16 * stride;
        let dragged = app.mouse.dragged_card();
        let selected = dragged.is_none() && focused && i == app.task_index;
        let card = Rect::new(cards_area.x, y, cards_area.width, card_height);
        app.mouse
            .add(card.intersection(area), Target::Card(lane, i, task.id));
        render_task_card(f, app, task, card, selected);
        if dragged == Some(task.id) {
            super::editor::dim(f, card.intersection(area));
        }
    }

    if has_more_above || has_more_below {
        let used_height = if visible == 0 {
            0
        } else {
            (visible as u16 - 1) * stride + card_height
        };
        let indicator_y = if cards_area.height.saturating_sub(used_height) >= 1 {
            cards_area.y + used_height
        } else {
            cards_area.y + visible as u16 * stride
        };
        if indicator_y < cards_area.y + cards_area.height {
            draw_more_indicator(
                f,
                theme,
                Rect::new(cards_area.x, indicator_y, cards_area.width, 1),
                has_more_above,
                has_more_below,
                tasks.len().saturating_sub(start + visible),
            );
        }
    }
}

fn draw_more_indicator(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    has_more_above: bool,
    has_more_below: bool,
    hidden_below: usize,
) {
    let text = match (has_more_above, has_more_below) {
        (true, true) => format!(" ↑  {} more  ↓ ", hidden_below),
        (true, false) => " ↑  more above ".to_string(),
        (false, true) => format!(" {} more  ↓ ", hidden_below),
        (false, false) => String::new(),
    };
    if text.is_empty() || area.width == 0 {
        return;
    }

    let text_width = text.chars().count() as u16;
    let x = area.x + area.width.saturating_sub(text_width) / 2;
    f.render_widget(
        Paragraph::new(Span::styled(
            text,
            Style::default()
                .fg(theme.accent)
                .bg(theme.header_bg)
                .add_modifier(Modifier::BOLD),
        )),
        Rect::new(x, area.y, text_width.min(area.width), 1),
    );
}

fn draw_lane_header(
    f: &mut Frame,
    app: &App,
    area: Rect,
    lane: TaskLane,
    count: usize,
    lane_color: Color,
) {
    let theme = app.theme;
    if area.width == 0 || area.height == 0 {
        return;
    }
    let heading = format!("● {}", App::lane_title(lane));
    let count_text = count.to_string();
    let padding =
        (area.width as usize).saturating_sub(Span::raw(&heading).width() + count_text.len());
    let title = Line::from(vec![
        Span::styled("● ", Style::default().fg(lane_color)),
        Span::styled(
            App::lane_title(lane),
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(padding)),
        Span::styled(count_text, Style::default().fg(theme.fg_dim)),
    ]);
    f.render_widget(
        Paragraph::new(title).style(Style::default().bg(theme.bg)),
        Rect::new(area.x, area.y, area.width, 1),
    );

    if area.height < 2 {
        return;
    }
    let subtitle = if lane == TaskLane::Done {
        "Auto-clears after 24h".to_owned()
    } else {
        "─".repeat(area.width as usize)
    };
    f.render_widget(
        Paragraph::new(Span::styled(subtitle, Style::default().fg(theme.fg_dim)))
            .style(Style::default().bg(theme.bg)),
        Rect::new(area.x, area.y + 1, area.width, 1),
    );
}

fn render_task_card(f: &mut Frame, app: &App, task: &Task, area: Rect, selected: bool) {
    let theme = app.theme;
    let running = app.is_task_running(task.id);
    let bg = match (running, selected, task.done) {
        (true, true, _) => theme.bg_running_selected,
        (true, false, _) => theme.bg_running,
        (false, true, _) => theme.bg_selected,
        (false, false, true) => theme.bg,
        _ => theme.bg_card,
    };
    let block = Block::default()
        .padding(Padding::new(1, 1, 1, 1))
        .style(Style::default().bg(bg));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if selected && inner.height > 0 {
        let rail_lines: Vec<Line> = (0..inner.height)
            .map(|_| Line::from(Span::styled("┃", Style::default().fg(theme.accent))))
            .collect();
        f.render_widget(
            Paragraph::new(rail_lines).style(Style::default().bg(bg)),
            Rect::new(inner.x, inner.y, 1, inner.height),
        );
    }

    let content_x = inner.x + 2;
    let content_width = inner.width.saturating_sub(3);
    let has_priority = task.pinned && !task.done;
    let title_max = if has_priority {
        content_width.saturating_sub(3)
    } else if task.done {
        content_width.saturating_sub(2)
    } else {
        content_width
    };
    let title = truncate(&task.title, title_max as usize);
    let title_style = if task.done {
        Style::default()
            .fg(theme.fg_dim)
            .add_modifier(Modifier::BOLD | Modifier::CROSSED_OUT)
    } else {
        Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)
    };
    let mut title_spans = Vec::new();
    if task.done {
        title_spans.push(Span::styled("✓ ", Style::default().fg(theme.success)));
    }
    title_spans.push(Span::styled(title.clone(), title_style));
    if has_priority {
        let title_width = Span::raw(&title).width() as u16;
        let padding = content_width.saturating_sub(title_width + 3) as usize;
        title_spans.push(Span::raw(" ".repeat(padding)));
        title_spans.push(Span::styled(
            " P ",
            Style::default()
                .fg(theme.warning)
                .bg(priority_badge_bg(theme)),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(title_spans)).style(Style::default().bg(bg)),
        Rect::new(content_x, inner.y, content_width, 1),
    );

    let meta = if task.done {
        task.done_at
            .map(|at| {
                vec![Span::styled(
                    completed_age(at, chrono::Utc::now()),
                    Style::default().fg(theme.fg_dim),
                )]
            })
            .unwrap_or_default()
    } else {
        task_meta_spans(app, task, content_width as usize, bg)
    };
    f.render_widget(
        Paragraph::new(Line::from(meta)).style(Style::default().bg(bg)),
        Rect::new(content_x, inner.y + 2, content_width, 1),
    );
}

fn completed_age(at: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> String {
    let seconds = (now - at).num_seconds().max(0);
    if seconds < 60 {
        "just now".into()
    } else if seconds < 3600 {
        format!("{}m ago", seconds / 60)
    } else {
        format!("{}h ago", seconds / 3600)
    }
}

fn task_meta_spans<'a>(
    app: &'a App,
    task: &'a Task,
    max_width: usize,
    card_bg: Color,
) -> Vec<Span<'a>> {
    let theme = app.theme;
    let today = Local::now().date_naive();
    let mut spans = Vec::new();
    let mut used = 0usize;

    if let Some(due) = task.due_date {
        let (date, color) = format_due_date(due, today, theme);
        let chip = format!(" {} ", date);
        used += chip.len() + 1;
        spans.push(Span::styled(chip, Style::default().fg(color)));
        spans.push(Span::raw(" "));
    }

    for label_id in &task.label_ids {
        if let Some(label) = app.data.labels.iter().find(|l| l.id == *label_id) {
            let pill = format!(" {} ", label.name);
            if used + pill.len() > max_width.saturating_sub(8) {
                break;
            }
            let (r, g, b) = label_color_rgb(&label.color);
            let fg = Color::Rgb(r, g, b);
            let bg = match card_bg {
                Color::Rgb(br, bg, bb) => Color::Rgb(
                    ((br as u16 * 4 + r as u16) / 5) as u8,
                    ((bg as u16 * 4 + g as u16) / 5) as u8,
                    ((bb as u16 * 4 + b as u16) / 5) as u8,
                ),
                _ => card_bg,
            };
            used += pill.len() + 1;
            spans.push(Span::styled(pill, Style::default().bg(bg).fg(fg)));
            spans.push(Span::raw(" "));
        }
    }

    if !task.checklist.is_empty() {
        let done_count = task.checklist.iter().filter(|item| item.done).count();
        let total = task.checklist.len();
        let checklist = format!(" ✓ {}/{} ", done_count, total);
        if used + checklist.len() <= max_width.saturating_sub(8) {
            let complete = done_count == total;
            used += checklist.len() + 1;
            spans.push(Span::styled(
                checklist,
                Style::default().fg(if complete {
                    theme.success
                } else {
                    theme.fg_dim
                }),
            ));
            spans.push(Span::raw(" "));
        }
    }

    let tracked_seconds = app.task_tracked_seconds(task.id);
    if tracked_seconds > 0 || app.is_task_running(task.id) {
        let timer = format!(
            " {}{} ",
            if app.is_task_running(task.id) {
                "● "
            } else {
                "◷ "
            },
            format_duration_compact(tracked_seconds)
        );
        if used + timer.len() <= max_width {
            let timer_bg = if app.is_task_running(task.id) {
                theme.bg_running
            } else {
                theme.border
            };
            spans.push(Span::styled(
                timer,
                Style::default().fg(theme.accent).bg(timer_bg),
            ));
        }
    }

    spans
}

fn priority_badge_bg(theme: &Theme) -> Color {
    match theme.warning {
        Color::Rgb(r, g, b) => Color::Rgb(r / 3, g / 3, b / 3),
        _ => theme.border,
    }
}

fn lane_indicator_color(lane: TaskLane, theme: &Theme) -> Color {
    match lane {
        TaskLane::Inbox => theme.warning,
        TaskLane::Todo => theme.accent,
        TaskLane::Done => theme.success,
    }
}

fn truncate(text: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if Span::raw(text).width() <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut width = 0;
    let prefix = text
        .graphemes(true)
        .take_while(|glyph| {
            width += Span::raw(*glyph).width();
            width < max
        })
        .collect::<String>();
    format!("{prefix}…")
}

fn format_due_date(due: NaiveDate, today: NaiveDate, theme: &Theme) -> (String, Color) {
    let days = (due - today).num_days();

    if days < -1 {
        (due.format("%b %d").to_string(), theme.error)
    } else if days == -1 {
        ("Yesterday".to_string(), theme.error)
    } else if days == 0 {
        ("Today".to_string(), theme.warning)
    } else if days == 1 {
        ("Tomorrow".to_string(), theme.warning)
    } else if days < 7 {
        (due.format("%a").to_string(), theme.fg_dim)
    } else if due.year() == today.year() {
        (due.format("%b %d").to_string(), theme.fg_dim)
    } else {
        (due.format("%b %d, %Y").to_string(), theme.fg_dim)
    }
}
