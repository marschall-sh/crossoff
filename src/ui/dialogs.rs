use chrono::{Datelike, Local, NaiveDate};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

use crate::app::{
    days_in_month, format_duration_compact, App, DatePickerState, DeleteTarget, DescriptionMode,
    LabelCreateField, LabelPickerState, SearchState, TaskEditState, TaskField,
};
use crate::model::{label_color_rgb, LABEL_COLOR_NAMES};

use super::{centered_rect, editor};
use crate::mouse::Target;
use unicode_segmentation::UnicodeSegmentation;

// --- Task Edit Dialog ---

pub fn draw_task_edit(f: &mut Frame, app: &App, state: &TaskEditState) {
    let theme = app.theme;
    let area = editor::task_area(f.area());
    editor::surface(f, area, theme);

    let title = if state.editing_id.is_some() {
        "Edit Task"
    } else {
        "New Task"
    };
    let dirty = if app.task_draft_dirty(state) {
        " *"
    } else {
        ""
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .title(format!(" {title}{dirty} "))
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.header_bg));

    let block = if let Some(message) = state.save_error {
        block.title_bottom(Span::styled(
            format!(" {message} "),
            Style::default().fg(theme.error),
        ))
    } else {
        block
    };
    let inner = block.inner(area);
    f.render_widget(block, area);

    let label_s = Style::default().fg(theme.detail_label);
    let active_s = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let y = inner.y;

    let gap = u16::from(inner.height >= 15);
    let row = |top| Rect::new(inner.x + 2, top, inner.width - 4, 1);
    let title_active = state.active_field == TaskField::Title;
    let title_rect = row(y + gap);
    let title_style = Style::default().fg(theme.fg).add_modifier(Modifier::BOLD);
    editor::input(
        f,
        app,
        title_rect,
        &state.title,
        title_active,
        if title_active {
            title_style.bg(theme.bg_selected)
        } else {
            title_style
        },
    );
    if state.title.text.is_empty() {
        f.render_widget(Span::styled("Task title", label_s), title_rect);
    }
    let desc_top = title_rect.y + 1 + gap;
    let row_due = inner.bottom() - 5 - gap;
    let desc_rows = row_due - gap - desc_top - 1;

    // --- Description (multi-line textarea) ---
    let desc_active = state.active_field == TaskField::Description;
    let desc_label = if desc_active { active_s } else { label_s };
    let desc_mode = match state.description_mode {
        DescriptionMode::Insert => Some((" INSERT ", theme.success, theme.bg)),
        DescriptionMode::Normal => Some((" VIM ", theme.accent, theme.project_count_fg)),
        DescriptionMode::VisualChar { .. } => Some((" VISUAL ", theme.warning, theme.bg)),
        DescriptionMode::VisualLine { .. } => Some((" V-LINE ", theme.warning, theme.bg)),
    };
    let mut desc_label_spans = vec![Span::styled("  Description", desc_label)];
    if desc_active {
        if let Some((label, bg, fg)) = desc_mode {
            desc_label_spans.push(Span::raw(" "));
            desc_label_spans.push(Span::styled(
                label,
                Style::default().bg(bg).fg(fg).add_modifier(Modifier::BOLD),
            ));
        }
    }
    f.render_widget(
        Paragraph::new(Line::from(desc_label_spans)),
        Rect::new(inner.x, desc_top, inner.width, 1),
    );

    let text_area_x = inner.x + 2;
    let text_area_w = inner.width.saturating_sub(4);
    let text_area_y = desc_top + 1;
    let text_area = Rect::new(text_area_x, text_area_y, text_area_w, desc_rows);
    app.mouse.add(
        Rect::new(inner.x, desc_top, inner.width, desc_rows + 1),
        Target::Field(TaskField::Description),
    );

    app.mouse
        .add(text_area, Target::Description(state.description.text.len()));

    // Compute cursor position within the text area (logical lines, not soft-wrap)
    let (cx, cy) = textarea_cursor_pos(&state.description.text, state.description.cursor);
    let scroll_y = cy.saturating_sub(desc_rows.saturating_sub(1));
    let scroll_x = cx.saturating_sub(text_area_w.saturating_sub(1));

    // Render the background for the whole text area when active
    if desc_active {
        for row in 0..desc_rows {
            f.render_widget(
                Paragraph::new("").style(Style::default().bg(theme.bg_selected)),
                Rect::new(inner.x, text_area_y + row, inner.width, 1),
            );
        }
    }

    if state.description.text.is_empty() && !desc_active {
        f.render_widget(
            Paragraph::new("Type a description...").style(Style::default().fg(theme.fg_dim)),
            text_area,
        );
    } else {
        draw_description_editor(f, app, state, text_area, scroll_y, scroll_x);
    }

    if desc_active {
        f.set_cursor_position((
            text_area_x + cx.saturating_sub(scroll_x),
            text_area_y + cy.saturating_sub(scroll_y),
        ));
    }

    let mut metadata = |offset, name: &str, field, value: Line<'_>| {
        let rect = row(row_due + offset);
        if let Some(field) = field {
            app.mouse.add(rect, Target::Field(field));
        }
        let active = field == Some(state.active_field);
        if active {
            f.buffer_mut()
                .set_style(rect, Style::default().bg(theme.bg_selected));
        }
        f.render_widget(
            Span::styled(name, if active { active_s } else { label_s }),
            rect,
        );
        f.render_widget(value, Rect::new(rect.x + 11, rect.y, rect.width - 11, 1));
    };
    let due = state.due_date.map(|d| d.format("%b %d, %Y").to_string());
    metadata(
        0,
        "Due date",
        Some(TaskField::DueDate),
        Line::from(due.unwrap_or_else(|| "No date".into())).style(Style::default().fg(theme.fg)),
    );
    let mut labels = Vec::new();
    for id in &state.label_ids {
        if let Some(label) = app.data.labels.iter().find(|l| l.id == *id) {
            labels.push(editor::pill(&label.name, &label.color));
            labels.push(Span::raw(" "));
        }
    }
    if labels.is_empty() {
        labels.push(Span::styled("No labels", label_s));
    }
    metadata(1, "Labels", Some(TaskField::Labels), Line::from(labels));
    let total = state.checklist.len();
    let done = state.checklist.iter().filter(|item| item.done).count();
    let progress = if total == 0 {
        Line::styled("No items", label_s)
    } else if inner.width < 32 {
        Line::from(format!("{done}/{total}"))
    } else {
        editor::progress(done, total, theme)
    };
    metadata(2, "Checklist", Some(TaskField::Checklist), progress);
    let seconds = state
        .editing_id
        .map(|id| app.task_tracked_seconds(id))
        .unwrap_or(0);
    metadata(
        3,
        "Tracked",
        None,
        Line::styled(
            format_duration_compact(seconds),
            Style::default().fg(theme.fg),
        ),
    );
    if gap > 0 {
        f.render_widget(
            Span::styled(
                "─".repeat((inner.width - 4) as usize),
                Style::default().fg(theme.border),
            ),
            row(inner.bottom() - 2),
        );
    }

    // --- Hints ---
    let actions: &[(&str, &str)] = match state.active_field {
        TaskField::Description => match state.description_mode {
            DescriptionMode::Insert => &[
                ("^S", "save"),
                ("^G", "vim"),
                ("Tab", "next"),
                ("Esc", "normal"),
            ],
            DescriptionMode::Normal => &[
                ("^S", "save"),
                ("Esc", "back"),
                ("v", "visual"),
                ("V", "line"),
                ("p", "paste"),
                ("dd", "delete"),
                ("Enter", "newline"),
            ],
            _ => &[
                ("y", "yank"),
                ("d", "delete"),
                ("p", "replace"),
                ("Esc", "normal"),
                ("^S", "save"),
            ],
        },
        TaskField::Title => &[("^S", "save"), ("Tab", "next"), ("Esc", "back")],
        _ => &[
            ("Enter", "open"),
            ("^S", "save"),
            ("Tab", "next"),
            ("Esc", "back"),
        ],
    };
    editor::hints(f, row(inner.bottom() - 1), app, actions);
}

fn draw_description_editor(
    f: &mut Frame,
    app: &App,
    state: &TaskEditState,
    area: Rect,
    scroll_y: u16,
    scroll_x: u16,
) {
    let theme = app.theme;
    let lines: Vec<&str> = if state.description.text.is_empty() {
        vec![""]
    } else {
        state.description.text.split('\n').collect()
    };

    let selection = match state.description_mode {
        DescriptionMode::Insert | DescriptionMode::Normal => None,
        DescriptionMode::VisualChar { anchor } => Some(normalized_selection(
            &state.description.text,
            anchor,
            state.description.cursor,
            false,
        )),
        DescriptionMode::VisualLine { anchor } => Some(normalized_selection(
            &state.description.text,
            anchor,
            state.description.cursor,
            true,
        )),
    };

    for row in 0..area.height {
        let line_idx = scroll_y as usize + row as usize;
        if let Some(line) = lines.get(line_idx) {
            let line_start = absolute_line_start(&state.description.text, line_idx);
            let mut skipped = 0;
            let mut visible = line.grapheme_indices(true).peekable();
            while skipped < scroll_x as usize {
                let Some((_, glyph)) = visible.next() else {
                    break;
                };
                skipped += Span::raw(glyph).width();
            }
            // Preserve a blank cell when scrolling past half a wide glyph.
            let pad = skipped.saturating_sub(scroll_x as usize) as u16;
            let start = visible.peek().map_or(line.len(), |(i, _)| *i);
            let row_rect = Rect::new(
                area.x + pad,
                area.y + row,
                area.width.saturating_sub(pad),
                1,
            );
            app.mouse
                .add(row_rect, Target::Description(line_start + start));
            let mut spans = Vec::new();
            for (offset, ch) in visible.take(area.width as usize) {
                let byte_index = line_start + offset;
                let selected = selection
                    .map(|(start, end)| byte_index >= start && byte_index < end)
                    .unwrap_or(false);
                let style = if selected {
                    Style::default().bg(theme.accent).fg(theme.project_count_fg)
                } else {
                    Style::default().fg(theme.detail_value)
                };
                spans.push(Span::styled(ch, style));
            }
            f.render_widget(Paragraph::new(Line::from(spans)), row_rect);
        }
    }
}

fn absolute_line_start(text: &str, target_line: usize) -> usize {
    let mut line = 0;
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if line == target_line {
            return start;
        }
        if ch == '\n' {
            line += 1;
            start = i + 1;
        }
    }
    start
}

fn normalized_selection(text: &str, a: usize, b: usize, line_mode: bool) -> (usize, usize) {
    let (mut start, mut end) = if a <= b { (a, b) } else { (b, a) };
    if line_mode {
        start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        end = text[end..]
            .find('\n')
            .map(|i| end + i)
            .unwrap_or(text.len());
    }
    (start, end)
}

/// Compute (col, row) cursor position within explicit newline-separated text.
fn textarea_cursor_pos(text: &str, cursor: usize) -> (u16, u16) {
    let before = &text[..cursor];
    let line = before.rsplit('\n').next().unwrap_or_default();
    (
        Span::raw(line).width() as u16,
        before.matches('\n').count() as u16,
    )
}

// --- Date Picker Dialog ---

pub fn draw_date_picker(f: &mut Frame, app: &App, state: &DatePickerState) {
    let theme = app.theme;
    let area = centered_rect(44, 15, f.area());
    editor::surface(f, area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .title(" Due Date ")
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let today = Local::now().date_naive();

    let month_names = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let month_name = month_names[(state.month - 1) as usize];
    let month_str = format!("\u{25c0}  {} {}  \u{25b6}", month_name, state.year);
    let gap = u16::from(inner.height >= 12);
    let cell = (inner.width / 7).min(4) as usize;
    let calendar_row = |y| Rect::new(inner.x, y, inner.width, 1);
    let month_width = Span::raw(month_str.as_str()).width() as u16;
    let month_x = inner.x + (inner.width - month_width) / 2;
    for (x, code) in [
        (month_x, ratatui::crossterm::event::KeyCode::PageUp),
        (
            month_x + month_width - 2,
            ratatui::crossterm::event::KeyCode::PageDown,
        ),
    ] {
        app.mouse.add(
            Rect::new(x, inner.y + gap, 2, 1),
            Target::Button(code.into()),
        );
    }
    f.render_widget(
        Line::styled(
            month_str,
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        )
        .centered(),
        calendar_row(inner.y + gap),
    );
    let headers = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
        .map(|s| format!("{s:>cell$}"))
        .concat();
    let header_y = inner.y + 1 + gap * 2;
    f.render_widget(
        Line::styled(headers, Style::default().fg(theme.fg_dim)).centered(),
        calendar_row(header_y),
    );

    let first = NaiveDate::from_ymd_opt(state.year, state.month, 1).unwrap();
    let weekday_offset = first.weekday().num_days_from_monday() as usize;
    let dim = days_in_month(state.year, state.month);

    let mut day = 1u32;
    for week in 0..6u16 {
        if day > dim {
            break;
        }
        let mut spans = Vec::new();
        for wd in 0..7usize {
            if (week == 0 && wd < weekday_offset) || day > dim {
                spans.push(Span::raw(" ".repeat(cell)));
            } else {
                let date = NaiveDate::from_ymd_opt(state.year, state.month, day).unwrap();
                let x = inner.x + (inner.width - 7 * cell as u16) / 2 + (wd * cell) as u16;
                app.mouse.add(
                    Rect::new(x, header_y + 1 + week, cell as u16, 1),
                    Target::Date(date),
                );
                let is_selected = date == state.selected;
                let is_today = date == today;
                let text = format!("{day:>cell$}");
                let style = if is_selected {
                    Style::default()
                        .bg(theme.accent)
                        .fg(theme.project_count_fg)
                        .add_modifier(Modifier::BOLD)
                } else if is_today {
                    Style::default()
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.fg)
                };
                spans.push(Span::styled(text, style));
                day += 1;
            }
        }
        f.render_widget(
            Line::from(spans).centered(),
            calendar_row(header_y + 1 + week),
        );
    }

    editor::hints(
        f,
        calendar_row(inner.bottom() - 1),
        app,
        &[
            ("⏎", "pick"),
            ("Esc", "back"),
            ("t", "today"),
            ("Bs", "clear"),
        ],
    );
}

// --- Label Picker Dialog ---

pub fn draw_label_picker(f: &mut Frame, app: &App, state: &LabelPickerState) {
    editor::draw_labels(f, app, state);
    if let Some(creating) = &state.creating {
        app.mouse.layer();
        editor::dim(f, editor::picker_area(f.area(), true));
        draw_label_create(f, app, creating);
    }
}

fn draw_label_create(f: &mut Frame, app: &App, state: &crate::app::LabelCreateState) {
    let theme = app.theme;
    let area = centered_rect(44, 11, f.area());
    editor::surface(f, area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .title(" New Label ")
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let label_s = Style::default().fg(theme.detail_label);
    let active_s = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);

    // Name
    let ns = if state.active_field == LabelCreateField::Name {
        active_s
    } else {
        label_s
    };
    f.render_widget(
        Paragraph::new(Span::styled("  Name", ns)),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );
    let focused = state.active_field == LabelCreateField::Name;
    let style = Style::default().fg(theme.detail_value);
    editor::input(
        f,
        app,
        Rect::new(inner.x + 2, inner.y + 2, inner.width - 4, 1),
        &state.name,
        focused,
        if focused {
            style.bg(theme.bg_selected)
        } else {
            style
        },
    );

    // Color
    let cs = if state.active_field == LabelCreateField::Color {
        active_s
    } else {
        label_s
    };
    f.render_widget(
        Paragraph::new(Span::styled("  Color", cs)),
        Rect::new(inner.x, inner.y + 4, inner.width, 1),
    );

    let mut color_spans = vec![Span::raw("  ")];
    for (i, &name) in LABEL_COLOR_NAMES.iter().enumerate() {
        let swatch = Rect::new(inner.x + 2 + i as u16 * 2, inner.y + 5, 2, 1);
        app.mouse.add(swatch.intersection(inner), Target::Color(i));
        let (r, g, b) = label_color_rgb(name);
        let sym = if i == state.color_index {
            "\u{25c6} "
        } else {
            "\u{25cf} "
        };
        let mut s = Style::default().fg(Color::Rgb(r, g, b));
        if i == state.color_index {
            s = s.add_modifier(Modifier::BOLD);
        }
        color_spans.push(Span::styled(sym, s));
    }
    f.render_widget(
        Paragraph::new(Line::from(color_spans)).style(
            if state.active_field == LabelCreateField::Color {
                Style::default().bg(theme.bg_selected)
            } else {
                Style::default()
            },
        ),
        Rect::new(inner.x, inner.y + 5, inner.width, 1),
    );
    f.render_widget(
        Paragraph::new(Span::styled(
            format!("  {}", LABEL_COLOR_NAMES[state.color_index]),
            Style::default().fg(theme.fg_dim),
        )),
        Rect::new(inner.x, inner.y + 6, inner.width, 1),
    );

    editor::hints(
        f,
        Rect::new(inner.x + 1, inner.y + 8, inner.width - 2, 1),
        app,
        &[("Enter", "save"), ("Tab", "field"), ("Esc", "cancel")],
    );
}

// --- Search Dialog ---

pub fn draw_search(f: &mut Frame, app: &App, state: &SearchState) {
    let theme = app.theme;
    let today = Local::now().date_naive();

    let width = (u32::from(f.area().width) * 70 / 100).clamp(50, 76) as u16;
    let height = (u32::from(f.area().height) * 70 / 100).clamp(12, 30) as u16;
    let area = centered_rect(width, height, f.area());

    editor::surface(f, area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border_active))
        .title(" Search ")
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));

    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height < 4 || inner.width < 10 {
        return;
    }

    // Search input
    let input_area = Rect::new(inner.x, inner.y + 1, inner.width, 1);
    f.render_widget(
        Block::default().style(Style::default().bg(theme.bg_selected)),
        input_area,
    );
    f.render_widget(
        Span::styled("  ▸ ", Style::default().fg(theme.accent)),
        input_area,
    );
    editor::input(
        f,
        app,
        Rect::new(inner.x + 4, inner.y + 1, inner.width - 4, 1),
        &state.query,
        true,
        Style::default()
            .fg(theme.detail_value)
            .bg(theme.bg_selected),
    );

    // Results
    let results_y = inner.y + 3;
    let results_height = inner.height.saturating_sub(5);

    if state.results.is_empty() && !state.query.text.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(
                "  No results found",
                Style::default().fg(theme.fg_dim),
            )),
            Rect::new(inner.x, results_y, inner.width, 1),
        );
    } else {
        let mut y = results_y;
        let capacity = (results_height + 1) / 3;
        let first = (state.selected + 1).saturating_sub(capacity as usize);
        for (i, result) in state.results.iter().enumerate().skip(first) {
            if y + 1 >= results_y + results_height {
                break;
            }

            app.mouse
                .add(Rect::new(inner.x, y, inner.width, 2), Target::Result(i));
            let is_selected = i == state.selected;
            let marker = if is_selected { "\u{25b8} " } else { "  " };
            let row_bg = if is_selected {
                Style::default().bg(theme.bg_selected)
            } else {
                Style::default()
            };

            // Line 1: marker + highlighted title + labels
            let mut title_spans = vec![Span::styled(
                marker,
                Style::default().fg(theme.cursor_marker),
            )];

            // Render title with fuzzy match highlights
            if result.matched_indices.is_empty() {
                let ts = if result.done {
                    Style::default()
                        .fg(theme.fg_dim)
                        .add_modifier(Modifier::CROSSED_OUT)
                } else {
                    Style::default().fg(theme.fg)
                };
                title_spans.push(Span::styled(result.title.as_str(), ts));
            } else {
                let chars: Vec<char> = result.title.chars().collect();
                let mut run = String::new();
                let mut in_match = false;

                let normal = if result.done {
                    Style::default()
                        .fg(theme.fg_dim)
                        .add_modifier(Modifier::CROSSED_OUT)
                } else {
                    Style::default().fg(theme.fg)
                };
                let highlight = Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);

                for (ci, &ch) in chars.iter().enumerate() {
                    let is_match = result.matched_indices.contains(&ci);
                    if is_match != in_match {
                        if !run.is_empty() {
                            title_spans.push(Span::styled(
                                run.clone(),
                                if in_match { highlight } else { normal },
                            ));
                            run.clear();
                        }
                        in_match = is_match;
                    }
                    run.push(ch);
                }
                if !run.is_empty() {
                    title_spans.push(Span::styled(run, if in_match { highlight } else { normal }));
                }
            }

            // Inline label pills
            for label_id in &result.label_ids {
                if let Some(label) = app.data.labels.iter().find(|l| l.id == *label_id) {
                    let (r, g, b) = label_color_rgb(&label.color);
                    let bg = Color::Rgb(r, g, b);
                    let fg = if (r as u16 + g as u16 + b as u16) > 384 {
                        Color::Rgb(0x1a, 0x1a, 0x1a)
                    } else {
                        Color::Rgb(0xf0, 0xf0, 0xf0)
                    };
                    title_spans.push(Span::raw(" "));
                    title_spans.push(Span::styled(
                        format!(" {} ", label.name),
                        Style::default().bg(bg).fg(fg),
                    ));
                }
            }

            f.render_widget(
                Paragraph::new(Line::from(title_spans)).style(row_bg),
                Rect::new(inner.x, y, inner.width, 1),
            );
            y += 1;

            // Line 2: project name + due date
            if y < results_y + results_height {
                let mut ctx_spans = vec![Span::styled(
                    format!("    {}", result.project_name),
                    Style::default().fg(theme.fg_dim),
                )];
                if let Some(due) = result.due_date {
                    let days = (due - today).num_days();
                    let (date_str, date_color) = if days < 0 {
                        ("Overdue".to_string(), theme.error)
                    } else if days == 0 {
                        ("Today".to_string(), theme.warning)
                    } else if days == 1 {
                        ("Tomorrow".to_string(), theme.warning)
                    } else if days < 7 {
                        (due.format("%a").to_string(), theme.accent)
                    } else if due.year() == today.year() {
                        (due.format("%b %d").to_string(), theme.fg_dim)
                    } else {
                        (due.format("%b %d, %Y").to_string(), theme.fg_dim)
                    };
                    ctx_spans.push(Span::styled(
                        " \u{00b7} ",
                        Style::default().fg(theme.border),
                    ));
                    ctx_spans.push(Span::styled(date_str, Style::default().fg(date_color)));
                }
                f.render_widget(
                    Paragraph::new(Line::from(ctx_spans)).style(row_bg),
                    Rect::new(inner.x, y, inner.width, 1),
                );
                y += 1;
            }

            y += 1; // gap between results
        }
    }

    // Hints
    let hy = inner.y + inner.height.saturating_sub(1);
    editor::hints(
        f,
        Rect::new(inner.x + 1, hy, inner.width.saturating_sub(2), 1),
        app,
        &[
            ("Esc", "close"),
            ("Enter", "open"),
            ("↑", "up"),
            ("↓", "down"),
        ],
    );
}

// --- Confirm Delete Dialog ---

pub fn draw_confirm_delete(f: &mut Frame, app: &App, target: &DeleteTarget) {
    let theme = app.theme;
    let area = centered_rect(46, 7, f.area());
    editor::surface(f, area, theme);

    let (title, msg1, msg2) = match target {
        DeleteTarget::Task { title, .. } => {
            let display = if title.chars().count() > 30 {
                format!("{}...", title.chars().take(27).collect::<String>())
            } else {
                title.clone()
            };
            (
                " Delete Task ",
                format!("  Delete \"{}\"?", display),
                String::new(),
            )
        }
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.error))
        .title(title)
        .title_style(
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));

    let inner = block.inner(area);
    f.render_widget(block, area);

    f.render_widget(
        Paragraph::new(Span::styled(&msg1, Style::default().fg(theme.fg))),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );
    if !msg2.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled(&msg2, Style::default().fg(theme.warning))),
            Rect::new(inner.x, inner.y + 2, inner.width, 1),
        );
    }

    if inner.width >= 2 && inner.height > 0 {
        editor::hints(
            f,
            Rect::new(inner.x + 1, inner.bottom() - 1, inner.width - 2, 1),
            app,
            &[("y", "delete"), ("Esc", "cancel")],
        );
    }
}

pub fn draw_confirm_discard(f: &mut Frame, app: &App) {
    let theme = app.theme;
    let area = centered_rect(42, 5, f.area());
    editor::surface(f, area, theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.warning))
        .title(" Unsaved Changes ")
        .style(Style::default().bg(theme.bg));
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(
        Paragraph::new("Discard this draft?").style(Style::default().fg(theme.fg)),
        Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), 1),
    );
    editor::hints(
        f,
        Rect::new(
            inner.x + 1,
            inner.bottom() - 1,
            inner.width.saturating_sub(2),
            1,
        ),
        app,
        &[("Esc", "keep"), ("^S", "save"), ("y", "discard")],
    );
}

// --- Help Dialog ---

pub fn draw_help(f: &mut Frame, app: &App) {
    let theme = app.theme;
    let area = centered_rect(64, 34, f.area());
    editor::surface(f, area, theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border_active))
        .title(format!(" Help · {} ", crate::VERSION_LABEL))
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));

    let section = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let key = Style::default().fg(theme.key_hint);
    let desc = Style::default().fg(theme.fg);
    let dim = Style::default().fg(theme.fg_dim);

    let text = vec![
        Line::from(""),
        Line::from(Span::styled("  Navigation", section)),
        help_line("    \u{2191}/\u{2193} or j/k", "Navigate tasks", key, desc),
        help_line("    \u{2190}/\u{2192} or h/l", "Switch lane", key, desc),
        help_line("    Tab / Shift+Tab", "Next / previous lane", key, desc),
        help_line("    H / L", "Move task between lanes", key, desc),
        help_line("    Enter", "Open task details", key, desc),
        help_line("    Space", "Mark done / undo done", key, desc),
        help_line("    p", "Toggle task priority", key, desc),
        help_line("    t", "Start/stop timer on task", key, desc),
        Line::from(""),
        Line::from(Span::styled("  Actions", section)),
        help_line("    n", "New task", key, desc),
        help_line("    e", "Edit selected task", key, desc),
        help_line("    d", "Delete selected task", key, desc),
        help_line("    /", "Fuzzy search all tasks", key, desc),
        Line::from(""),
        Line::from(Span::styled("  Editors", section)),
        help_line("    Ctrl+S", "Save without closing the task", key, desc),
        help_line("    Tab / Shift+Tab / ↑↓", "Navigate fields", key, desc),
        help_line("    Enter", "Confirm / Open sub-editor", key, desc),
        help_line("    Esc", "Go back (ask before discarding)", key, desc),
        Line::from(""),
        Line::from(Span::styled("  Description Vim Mode", section)),
        help_line("    Ctrl+G", "Toggle vim mode", key, desc),
        help_line("    i", "Return to typing / insert mode", key, desc),
        help_line("    v / V", "Visual char / line selection", key, desc),
        help_line("    y / p", "Yank / paste selection", key, desc),
        help_line("    d / dd", "Delete selection / delete line", key, desc),
        help_line("    h j k l", "Move cursor in vim mode", key, desc),
        help_line(
            "    Enter",
            "Insert newline and return to insert mode",
            key,
            desc,
        ),
        help_line("    Esc", "Insert/Visual → Normal → task view", key, desc),
        Line::from(""),
        Line::from(Span::styled("  Date Picker", section)),
        help_line("    \u{2190}/\u{2192}", "Previous/next day", key, desc),
        help_line("    \u{2191}/\u{2193}", "Previous/next week", key, desc),
        help_line("    </> or PgUp/Dn", "Previous/next month", key, desc),
        help_line("    t", "Jump to today", key, desc),
        Line::from(""),
        Line::from(Span::styled("          Press any key to close", dim)),
    ];

    let inner = block.inner(area);
    let limit = text
        .len()
        .saturating_sub(inner.height.saturating_sub(1) as usize);
    app.mouse.scroll_limit.set(limit);
    let offset = app.mouse.help_scroll.min(limit);
    f.render_widget(
        Paragraph::new(text).block(block).scroll((offset as u16, 0)),
        area,
    );
    if inner.height > 0 {
        let footer = Rect::new(inner.x, inner.bottom() - 1, inner.width, 1);
        f.render_widget(ratatui::widgets::Clear, footer);
        f.render_widget(
            Block::default().style(Style::default().bg(theme.bg)),
            footer,
        );
        editor::hints(f, footer, app, &[("Esc", "close")]);
    }
}

fn help_line<'a>(k: &'a str, d: &'a str, key_style: Style, desc_style: Style) -> Line<'a> {
    let padding = 24usize.saturating_sub(k.len());
    Line::from(vec![
        Span::styled(k, key_style),
        Span::raw(" ".repeat(padding)),
        Span::styled(d, desc_style),
    ])
}
