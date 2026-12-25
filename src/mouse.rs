use crate::{
    app::{ActivePane, App, InputMode, LabelCreateField, TaskField},
    model::TaskLane,
};
use chrono::NaiveDate;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
    text::Span,
};
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Lane(TaskLane),
    Card(TaskLane, usize, Uuid),
    Detail(Uuid),
    Button(KeyEvent),
    DeleteLine,
    Field(TaskField),
    Input(usize),
    Description(usize),
    Date(NaiveDate),
    Color(usize),
    Label(usize),
    Item(usize, bool),
    Result(usize),
}

#[derive(Clone, Copy, PartialEq)]
struct Hit(Rect, Target);

// Only the top layer participates in hit testing. Rebuild from the actual
// rendered rectangles each frame, including after scrolling and resizing.
#[derive(Default)]
pub struct Mouse {
    hits: RefCell<Vec<Hit>>,
    pointer: Option<Position>,
    pressed: Option<(Hit, Position)>,
    drag: Option<(Uuid, TaskLane)>,
    last_card: Option<(Uuid, Instant)>,
    pub pages: Cell<(usize, usize)>,
    pub help_scroll: usize,
    pub scroll_limit: Cell<usize>,
}
impl Mouse {
    pub fn layer(&self) {
        self.hits.borrow_mut().clear();
        self.pages.set((0, 0));
    }
    pub fn add(&self, area: Rect, target: Target) {
        if !area.is_empty() {
            self.hits.borrow_mut().push(Hit(area, target));
        }
    }
    fn at(&self, p: Position) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|h| h.0.contains(p))
            .copied()
    }
    pub fn highlight(&self, area: Rect, target: Target) -> (bool, bool) {
        let hovered = self.drag.is_none() && self.pointer.is_some_and(|p| area.contains(p));
        (
            hovered,
            hovered && self.pressed.map(|(hit, _)| hit) == Some(Hit(area, target)),
        )
    }
    fn lane_at(&self, p: Position) -> Option<TaskLane> {
        self.hits.borrow().iter().find_map(|h| match h.1 {
            Target::Lane(lane) if h.0.contains(p) => Some(lane),
            _ => None,
        })
    }
    pub fn dragged_card(&self) -> Option<Uuid> {
        self.drag.map(|(id, _)| id)
    }
    // Return the source rectangle, grab offset and current pointer in terminal cells.
    pub fn preview(&self) -> Option<(Rect, Position, Position)> {
        self.drag?;
        let (Hit(area, _), origin) = self.pressed?;
        Some((
            area,
            Position::new(origin.x - area.x, origin.y - area.y),
            self.pointer?,
        ))
    }
    pub fn drop_target(&self, lane: TaskLane, area: Rect) -> bool {
        self.drag.is_some_and(|(_, source)| source != lane)
            && self.pointer.is_some_and(|p| area.contains(p))
    }
    pub fn cancel(&mut self) {
        self.drag = None;
        self.pressed = None;
        self.last_card = None;
        self.pointer = None;
    }
}

fn cursor(text: &str, start: usize, column: u16) -> usize {
    let mut x = 0;
    for (i, g) in text[start..].grapheme_indices(true) {
        x += Span::raw(g).width();
        if g == "\n" || x > column as usize {
            return start + i;
        }
    }
    text.len()
}
impl App {
    fn press(&mut self, code: KeyCode) {
        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    pub fn handle_mouse(&mut self, event: MouseEvent) -> bool {
        use MouseEventKind::*;
        let p = Position::new(event.column, event.row);
        let hit = self.mouse.at(p);
        let moved = self.mouse.pointer != Some(p);
        let old = self.mouse.pointer.and_then(|pos| self.mouse.at(pos));
        self.mouse.pointer = Some(p);
        match event.kind {
            Moved => return old != hit || (self.mouse.drag.is_some() && moved),
            Drag(MouseButton::Left) => {
                if self.mouse.drag.is_some() {
                    return moved;
                }
                // Allow a cell of horizontal jitter, but lift before leaving the card.
                if let Some((Hit(area, Target::Card(source, _, id)), origin)) = self.mouse.pressed {
                    if !area.contains(p) || p.x.abs_diff(origin.x) > 1 || p.y != origin.y {
                        self.mouse.drag = Some((id, source));
                        self.mouse.last_card = None;
                        return true;
                    }
                }
                return old != hit;
            }
            Down(MouseButton::Left) => {
                self.mouse.drag = None;
                self.mouse.pressed = hit.map(|hit| (hit, p));
            }
            Up(MouseButton::Left) => {
                let pressed = self.mouse.pressed.take().map(|(hit, _)| hit);
                if let Some((id, source)) = self.mouse.drag.take() {
                    if let Some(dest) = self.mouse.lane_at(p).filter(|lane| *lane != source) {
                        self.move_task_to(id, dest);
                    }
                    return true;
                }
                if let Some(Hit(area, target)) = hit.filter(|_| pressed == hit) {
                    self.activate(target, p.x - area.x);
                } else {
                    self.mouse.last_card = None;
                }
            }
            ScrollUp | ScrollDown => {
                self.mouse.cancel();
                self.wheel(p, event.kind == ScrollDown);
            }
            _ => return false,
        }
        true
    }
    fn focus_lane(&mut self, lane: TaskLane) {
        if self.task_lane != lane {
            self.task_lane = lane;
            self.task_index = 0;
        }
    }
    fn wheel(&mut self, p: Position, down: bool) {
        let mut code = if down { KeyCode::Down } else { KeyCode::Up };
        match &self.input_mode {
            InputMode::Normal if self.active_pane == ActivePane::Tasks => {
                let Some(lane) = self.mouse.lane_at(p) else {
                    return;
                };
                self.focus_lane(lane);
            }
            InputMode::Normal | InputMode::Search(_) => {}
            InputMode::Help => {
                let y = self.mouse.help_scroll;
                self.mouse.help_scroll = if down {
                    (y + 1).min(self.mouse.scroll_limit.get())
                } else {
                    y.saturating_sub(1)
                };
                return;
            }
            InputMode::DatePicker(_) => {
                code = if down {
                    KeyCode::PageDown
                } else {
                    KeyCode::PageUp
                }
            }
            InputMode::LabelPicker(s) if s.creating.is_some() => return,
            InputMode::ChecklistEditor(s) if s.editing.is_some() => return,
            InputMode::LabelPicker(_) | InputMode::ChecklistEditor(_) => {
                let (page, last) = self.mouse.pages.get();
                if down && page < last {
                    code = KeyCode::PageDown;
                }
                if !down && page > 0 {
                    code = KeyCode::PageUp;
                }
            }
            _ => return,
        }
        self.press(code);
    }
    fn activate(&mut self, target: Target, column: u16) {
        use Target::*;
        let last = self.mouse.last_card.take();
        match target {
            Button(key) => self.handle_key(key),
            DeleteLine => {
                if let InputMode::TaskEdit(s) = &mut self.input_mode {
                    s.description_pending_d = false;
                }
                self.press(KeyCode::Char('d'));
                self.press(KeyCode::Char('d'));
            }
            Lane(lane) => self.focus_lane(lane),
            Card(_, _, id) | Detail(id) => {
                if let Card(lane, index, _) = target {
                    self.task_lane = lane;
                    self.task_index = index;
                }
                if last.is_some_and(|(prev, time)| {
                    prev == id && time.elapsed() < Duration::from_millis(400)
                }) {
                    self.press(KeyCode::Char('e'));
                } else {
                    self.mouse.last_card = Some((id, Instant::now()));
                }
            }
            Field(field) => {
                if let InputMode::TaskEdit(s) = &mut self.input_mode {
                    s.active_field = field;
                    s.description_pending_d = false;
                    if !matches!(field, TaskField::Title | TaskField::Description) {
                        self.press(KeyCode::Enter);
                    }
                }
            }
            Input(start) => {
                let input = match &mut self.input_mode {
                    InputMode::TaskEdit(s) => {
                        s.active_field = TaskField::Title;
                        s.description_pending_d = false;
                        Some(&mut s.title)
                    }
                    InputMode::LabelPicker(s) => s.creating.as_mut().map(|c| {
                        c.active_field = LabelCreateField::Name;
                        &mut c.name
                    }),
                    InputMode::ChecklistEditor(s) => s.editing.as_mut(),
                    InputMode::Search(s) => Some(&mut s.query),
                    _ => None,
                };
                if let Some(input) = input {
                    input.cursor = cursor(&input.text, start, column);
                }
            }
            Description(start) => {
                if let InputMode::TaskEdit(s) = &mut self.input_mode {
                    s.active_field = TaskField::Description;
                    s.description_pending_d = false;
                    s.description.cursor = cursor(&s.description.text, start, column);
                }
            }
            Date(date) => {
                if let InputMode::DatePicker(s) = &mut self.input_mode {
                    s.selected = date;
                    self.press(KeyCode::Enter);
                }
            }
            Color(i) => {
                if let InputMode::LabelPicker(s) = &mut self.input_mode {
                    if let Some(c) = &mut s.creating {
                        c.active_field = LabelCreateField::Color;
                        c.color_index = i;
                    }
                }
            }
            Label(i) => {
                if let InputMode::LabelPicker(s) = &mut self.input_mode {
                    s.index = i;
                    self.press(KeyCode::Char(' '));
                }
            }
            Item(i, toggle) => {
                if let InputMode::ChecklistEditor(s) = &mut self.input_mode {
                    if i != s.index {
                        s.page = Default::default();
                    }
                    s.index = i;
                    if toggle {
                        self.press(KeyCode::Char(' '));
                    }
                }
            }
            Result(i) => {
                if let InputMode::Search(s) = &mut self.input_mode {
                    s.selected = i;
                    self.press(KeyCode::Enter);
                }
            }
        }
    }
}
