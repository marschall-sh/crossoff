use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use unicode_segmentation::UnicodeSegmentation;

use super::centered_rect;
use crate::app::{App, ChecklistEditorState, LabelPickerState, TextInput};
use crate::model::label_color_rgb;
use crate::theme::Theme;

pub(super) fn task_area(full: Rect) -> Rect {
    let width = (u32::from(full.width) * 78 / 100).clamp(64, 108) as u16;
    let height = (u32::from(full.height) * 84 / 100).clamp(21, 42) as u16;
    centered_rect(width, height, full)
}

pub(super) fn dim(f: &mut Frame, area: Rect) {
    f.buffer_mut()
        .set_style(area, Style::default().add_modifier(Modifier::DIM));
}

pub(super) fn surface(f: &mut Frame, area: Rect, theme: &Theme) {
    let shadow = Rect::new(area.x + 2, area.y + 1, area.width, area.height).intersection(f.area());
    f.render_widget(Clear, shadow);
    f.render_widget(
        Block::default().style(Style::default().bg(theme.header_bg)),
        shadow,
    );
    f.render_widget(Clear, area);
}

pub(super) fn hints(f: &mut Frame, area: Rect, theme: &Theme, actions: &[(&str, &str)]) {
    let mut spans = Vec::new();
    let mut remaining = area.width as usize;
    for &(key, action) in actions {
        let width = Span::raw(key).width() + Span::raw(action).width() + 1;
        if width > remaining {
            continue;
        }
        spans.push(Span::styled(key, Style::default().fg(theme.key_hint)));
        spans.push(Span::styled(
            format!(" {action}  "),
            Style::default().fg(theme.fg_dim),
        ));
        remaining = remaining.saturating_sub(width + 2);
    }
    f.render_widget(Line::from(spans), area);
}

// TextInput stores byte offsets; terminal columns count display cells. Never cut a
// wide glyph at the left edge and reserve one cell for the insertion cursor.
pub(super) fn input(f: &mut Frame, area: Rect, value: &TextInput, active: bool, style: Style) {
    if area.is_empty() {
        return;
    }
    let mut start = 0;
    if active {
        let mut col = 0;
        start = value.cursor;
        for (index, glyph) in value.text[..value.cursor].grapheme_indices(true).rev() {
            let width = Span::raw(glyph).width();
            if col + width >= area.width as usize {
                break;
            }
            col += width;
            start = index;
        }
        f.set_cursor_position((area.x + col as u16, area.y));
    }
    f.render_widget(Paragraph::new(&value.text[start..]).style(style), area);
}

pub(super) fn pill(name: &str, color: &str) -> Span<'static> {
    let (r, g, b) = label_color_rgb(color);
    let fg = if u16::from(r) + u16::from(g) + u16::from(b) > 384 {
        Color::Black
    } else {
        Color::White
    };
    Span::styled(
        format!(" {name} "),
        Style::default().bg(Color::Rgb(r, g, b)).fg(fg),
    )
}

pub(super) fn progress(done: usize, total: usize, theme: &Theme) -> Line<'static> {
    let filled = done * 8 / total.max(1);
    Line::from(vec![
        Span::styled("━".repeat(filled), Style::default().fg(theme.success)),
        Span::styled("━".repeat(8 - filled), Style::default().fg(theme.border)),
        Span::styled(format!("  {done}/{total}"), Style::default().fg(theme.fg)),
    ])
}

pub(super) fn picker_area(full: Rect, labels: bool) -> Rect {
    let parent = task_area(full);
    let width = parent
        .width
        .saturating_sub(8)
        .max(32)
        .min(if labels { 62 } else { 92 });
    let height = parent
        .height
        .saturating_sub(6)
        .clamp(8, if labels { 16 } else { 22 });
    centered_rect(width, height, full)
}

struct Row<'a> {
    text: &'a str,
    checked: bool,
    color: Option<Color>,
}

pub(super) fn draw_labels(f: &mut Frame, app: &App, state: &LabelPickerState) {
    let rows = app
        .data
        .labels
        .iter()
        .map(|label| {
            let (r, g, b) = label_color_rgb(&label.color);
            Row {
                text: &label.name,
                checked: state.assigned.contains(&label.id),
                color: Some(Color::Rgb(r, g, b)),
            }
        })
        .collect::<Vec<_>>();
    draw_rows(f, app.theme, &rows, state.index, None, true, &state.page);
}

pub(super) fn draw_checklist(f: &mut Frame, app: &App, state: &ChecklistEditorState) {
    let mut rows = state
        .items
        .iter()
        .map(|item| Row {
            text: &item.text,
            checked: item.done,
            color: None,
        })
        .collect::<Vec<_>>();
    if state.index == rows.len() && state.editing.is_some() {
        rows.push(Row {
            text: "",
            checked: false,
            color: None,
        });
    }
    draw_rows(
        f,
        app.theme,
        &rows,
        state.index,
        state.editing.as_ref(),
        false,
        &state.page,
    );
}

fn wrapped<'a>(text: impl Into<ratatui::text::Text<'a>>) -> Paragraph<'a> {
    Paragraph::new(text).wrap(Wrap { trim: true })
}

fn draw_rows(
    f: &mut Frame,
    theme: &Theme,
    rows: &[Row<'_>],
    selected: usize,
    editing: Option<&TextInput>,
    labels: bool,
    page: &crate::app::RowPage,
) {
    let area = picker_area(f.area(), labels);
    surface(f, area, theme);
    let new_item = editing.is_some() && rows.get(selected).is_some_and(|r| r.text.is_empty());
    let title = if labels {
        " Labels ".to_owned()
    } else {
        let done = rows.iter().filter(|r| r.checked).count();
        format!(" Checklist  {done}/{} ", rows.len() - usize::from(new_item))
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .title(title)
        .title_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
        .style(Style::default().bg(theme.bg));
    let inner = block.inner(area);
    f.render_widget(block, area);
    let footer = Rect::new(inner.x + 1, inner.bottom() - 1, inner.width - 2, 1);
    let actions: &[(&str, &str)] = if editing.is_some() {
        &[
            (
                "Enter",
                if !new_item {
                    "confirm"
                } else if editing.is_some_and(|v| v.text.trim().is_empty()) {
                    "finish"
                } else {
                    "next"
                },
            ),
            ("Esc", "cancel"),
            ("^S", "done"),
        ]
    } else if labels {
        &[
            ("Sp", "toggle"),
            ("Enter", "apply"),
            ("Esc", "back"),
            ("n", "new"),
            ("d", "del"),
        ]
    } else {
        &[
            ("n", "add"),
            ("Esc", "back"),
            ("Sp", "toggle"),
            ("e", "edit"),
            ("d", "del"),
            ("^S", "done"),
        ]
    };
    hints(f, footer, theme, actions);
    let body = Rect::new(inner.x + 1, inner.y + 1, inner.width - 2, inner.height - 3);
    if rows.is_empty() {
        let msg = if labels {
            "Press n to add a label"
        } else {
            "Press n to add an item"
        };
        f.render_widget(wrapped(msg).style(Style::default().fg(theme.fg_dim)), body);
        return;
    }
    let prefix = if labels { 6 } else { 4 };
    let width = body.width - prefix;
    let height = |i: usize| {
        if selected == i && editing.is_some() {
            1
        } else {
            wrapped(rows[i].text).line_count(width).max(1)
        }
    };
    // Walk backwards only as far as the viewport. Keep the entire focused item
    // visible whenever possible, even when preceding items span multiple rows.
    let selected = selected.min(rows.len() - 1);
    let mut start = selected;
    let mut used = height(selected);
    let page_size = body.height as usize;
    let pages = used.div_ceil(page_size);
    let page = page.clamp_to(pages - 1);
    while start > 0 {
        used += height(start - 1);
        if used > body.height as usize {
            break;
        }
        start -= 1;
    }
    let mut y = body.y;
    let mut more = false;
    for (i, row) in rows.iter().enumerate().skip(start) {
        let room = body.bottom() - y;
        if room == 0 {
            more = true;
            break;
        }
        let lines = height(i);
        let visible = lines.min(room as usize) as u16;
        more = lines > room as usize;
        let active = i == selected;
        let rect = Rect::new(body.x, y, body.width, visible);
        if active {
            f.buffer_mut()
                .set_style(rect, Style::default().bg(theme.bg_selected));
        }
        let mut marker = vec![
            Span::styled(
                if active { "▸ " } else { "  " },
                Style::default().fg(theme.accent),
            ),
            Span::styled(
                if row.checked { "☑ " } else { "☐ " },
                Style::default().fg(if row.checked {
                    theme.success
                } else {
                    theme.fg_dim
                }),
            ),
        ];
        if let Some(color) = row.color {
            marker.push(Span::styled("● ", Style::default().fg(color)));
        }
        f.render_widget(Line::from(marker), Rect::new(body.x, y, prefix, 1));
        let text_area = Rect::new(body.x + prefix, y, width, visible);
        if let Some(value) = editing.filter(|_| active) {
            input(
                f,
                text_area,
                value,
                true,
                Style::default().fg(theme.detail_value),
            );
        } else {
            let style = if row.checked && !labels {
                Style::default()
                    .fg(theme.fg_dim)
                    .add_modifier(Modifier::CROSSED_OUT)
            } else {
                Style::default().fg(theme.fg)
            };
            let offset = if active { page * page_size } else { 0 };
            f.render_widget(
                wrapped(Span::styled(row.text.trim_end(), style))
                    .scroll((offset.min(u16::MAX as usize) as u16, 0)),
                text_area,
            );
        }
        y += visible;
    }
    if start > 0 || more {
        let indicator = if pages > 1 {
            format!("PgUp/Dn  {}/{}", page + 1, pages)
        } else {
            format!(
                "{} {}/{} {}",
                if start > 0 { "↑" } else { "" },
                selected + 1,
                rows.len(),
                if more { "↓" } else { "" }
            )
        };
        f.render_widget(
            Line::from(indicator)
                .right_aligned()
                .style(Style::default().fg(theme.accent)),
            Rect::new(body.x, body.bottom(), body.width, 1),
        );
    }
}
