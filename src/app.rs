use std::cmp::Ordering;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use uuid::Uuid;

use crate::config;
use crate::model::{AppData, ChecklistItem, Label, Task, TaskLane, TimeSession, LABEL_COLOR_NAMES};
use crate::store;
use crate::theme::{self, Theme};

fn selection_bounds(a: usize, b: usize) -> (usize, usize) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn sort_tasks(tasks: &mut Vec<&Task>) {
    tasks.sort_by(|a, b| match (a.done, b.done) {
        (false, true) => Ordering::Less,
        (true, false) => Ordering::Greater,
        (true, true) => b.done_at.cmp(&a.done_at),
        (false, false) => match (a.position, b.position) {
            (Some(ap), Some(bp)) => ap.cmp(&bp),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => match (a.due_date, b.due_date) {
                (Some(ad), Some(bd)) => ad.cmp(&bd),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a.created_at.cmp(&b.created_at),
            },
        },
    });
}

// --- Text Input Helper ---

#[derive(Clone, Debug)]
pub struct TextInput {
    pub text: String,
    pub cursor: usize,
}

impl TextInput {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn empty() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
        }
    }

    pub fn insert_char(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            let new_cursor = self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.text.drain(new_cursor..self.cursor);
            self.cursor = new_cursor;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            let next = self.text[self.cursor..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.cursor + i)
                .unwrap_or(self.text.len());
            self.text.drain(self.cursor..next);
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor > 0 {
            self.cursor = self.text[..self.cursor]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor < self.text.len() {
            self.cursor = self.text[self.cursor..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.cursor + i)
                .unwrap_or(self.text.len());
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }
}

fn apply_text_input(input: &mut TextInput, key: KeyEvent) {
    match key.code {
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            input.insert_char(c);
        }
        KeyCode::Backspace => input.backspace(),
        KeyCode::Delete => input.delete(),
        KeyCode::Left => input.move_left(),
        KeyCode::Right => input.move_right(),
        KeyCode::Home => input.home(),
        KeyCode::End => input.end(),
        _ => {}
    }
}

fn is_save(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL)
}

fn paste_into(input: &mut TextInput, text: &str, allow_newlines: bool) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if matches!(chars.peek(), Some('\n')) {
                    chars.next();
                }
                if allow_newlines {
                    input.insert_char('\n');
                }
            }
            '\n' => {
                if allow_newlines {
                    input.insert_char('\n');
                }
            }
            _ => input.insert_char(c),
        }
    }
}

fn move_cursor_up(input: &mut TextInput) {
    let text = &input.text;
    let cursor = input.cursor;
    let before = &text[..cursor];
    let cur_line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    if cur_line_start == 0 {
        return;
    }
    let col = text[cur_line_start..cursor].chars().count();
    let prev_line_start = text[..cur_line_start - 1]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let prev_line = &text[prev_line_start..cur_line_start - 1];
    let target_col = col.min(prev_line.chars().count());
    let byte_offset = prev_line
        .char_indices()
        .nth(target_col)
        .map(|(i, _)| i)
        .unwrap_or(prev_line.len());
    input.cursor = prev_line_start + byte_offset;
}

fn move_cursor_down(input: &mut TextInput) {
    let text = &input.text;
    let cursor = input.cursor;
    let before = &text[..cursor];
    let cur_line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let col = text[cur_line_start..cursor].chars().count();
    let Some(newline_pos) = text[cursor..].find('\n').map(|i| cursor + i) else {
        return;
    };
    let next_line_start = newline_pos + 1;
    let next_line_end = text[next_line_start..]
        .find('\n')
        .map(|i| next_line_start + i)
        .unwrap_or(text.len());
    let next_line = &text[next_line_start..next_line_end];
    let target_col = col.min(next_line.chars().count());
    let byte_offset = next_line
        .char_indices()
        .nth(target_col)
        .map(|(i, _)| i)
        .unwrap_or(next_line.len());
    input.cursor = next_line_start + byte_offset;
}

fn line_start(text: &str, cursor: usize) -> usize {
    text[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, cursor: usize) -> usize {
    text[cursor..]
        .find('\n')
        .map(|i| cursor + i)
        .unwrap_or(text.len())
}

fn move_cursor_line_start(input: &mut TextInput) {
    input.cursor = line_start(&input.text, input.cursor);
}

fn move_cursor_line_end(input: &mut TextInput) {
    input.cursor = line_end(&input.text, input.cursor);
}

fn line_selection_bounds(text: &str, a: usize, b: usize) -> (usize, usize) {
    let (start, end) = selection_bounds(a, b);
    (line_start(text, start), line_end(text, end))
}

fn delete_range(input: &mut TextInput, start: usize, end: usize) {
    let (start, end) = selection_bounds(start, end);
    if start < end {
        input.text.drain(start..end);
        input.cursor = start;
    }
}

fn insert_text(input: &mut TextInput, text: &str) {
    for c in text.chars() {
        input.insert_char(c);
    }
}

// --- App State Enums ---

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ActivePane {
    Tasks,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TaskField {
    Title,
    Description,
    DueDate,
    Labels,
    Checklist,
}

#[derive(Clone, Debug)]
pub enum DescriptionMode {
    Insert,
    Normal,
    VisualChar { anchor: usize },
    VisualLine { anchor: usize },
}

#[derive(Clone, Debug)]
pub struct TaskEditState {
    pub title: TextInput,
    pub description: TextInput,
    pub description_mode: DescriptionMode,
    pub description_pending_d: bool,
    pub due_date: Option<NaiveDate>,
    pub label_ids: Vec<Uuid>,
    pub checklist: Vec<ChecklistItem>,
    pub active_field: TaskField,
    pub editing_id: Option<Uuid>,
    pub save_error: Option<&'static str>,
}

impl TaskEditState {
    fn differs_from(&self, task: &Task) -> bool {
        self.title.text != task.title
            || self.description.text != task.description
            || self.due_date != task.due_date
            || self.label_ids != task.label_ids
            || self.checklist != task.checklist
    }
}

pub struct DatePickerState {
    pub selected: NaiveDate,
    pub year: i32,
    pub month: u32,
    pub task_state: TaskEditState,
}

// The number of pages in a wrapped row is only known at render time.
#[derive(Default)]
pub struct RowPage(std::cell::Cell<usize>);

impl RowPage {
    pub fn clamp_to(&self, last: usize) -> usize {
        let page = self.0.get().min(last);
        self.0.set(page);
        page
    }

    fn navigate(&self, code: KeyCode) -> bool {
        let page = self.0.get();
        match code {
            KeyCode::PageUp => self.0.set(page.saturating_sub(1)),
            KeyCode::PageDown => self.0.set(page.saturating_add(1)),
            _ => {
                self.0.set(0);
                return false;
            }
        }
        true
    }
}

pub struct LabelPickerState {
    pub index: usize,
    pub page: RowPage,
    pub assigned: Vec<Uuid>,
    pub task_state: TaskEditState,
    pub creating: Option<LabelCreateState>,
}

pub struct LabelCreateState {
    pub name: TextInput,
    pub color_index: usize,
    pub active_field: LabelCreateField,
}

#[derive(PartialEq)]
pub enum LabelCreateField {
    Name,
    Color,
}

pub struct ChecklistEditorState {
    pub index: usize,
    pub page: RowPage,
    pub items: Vec<ChecklistItem>,
    pub task_state: TaskEditState,
    pub editing: Option<TextInput>,
}

pub struct SearchState {
    pub query: TextInput,
    pub results: Vec<SearchResult>,
    pub selected: usize,
}

pub struct SearchResult {
    pub task_id: Uuid,
    pub title: String,
    pub project_name: String,
    pub due_date: Option<NaiveDate>,
    pub done: bool,
    pub label_ids: Vec<Uuid>,
    pub matched_indices: Vec<usize>,
}

pub enum DeleteTarget {
    Task { id: Uuid, title: String },
}

pub enum InputMode {
    Normal,
    TaskEdit(TaskEditState),
    ConfirmDiscard(TaskEditState),
    DatePicker(DatePickerState),
    LabelPicker(LabelPickerState),
    ChecklistEditor(ChecklistEditorState),
    Search(SearchState),
    ConfirmDelete(DeleteTarget),
    Help,
}

// --- App ---

pub struct App {
    pub(crate) store: store::Store,
    pub(crate) last_check: Instant,
    pub storage_error: Option<String>,
    pub mouse: crate::mouse::Mouse,
    pub mouse_enabled: bool,
    pub data: AppData,
    pub active_pane: ActivePane,
    pub task_index: usize,
    pub task_lane: TaskLane,
    pub detail_scroll: u16,
    pub input_mode: InputMode,
    pub theme: &'static Theme,
    pub yank_buffer: String,
    pub should_quit: bool,
    pub(crate) clipboard: Option<arboard::Clipboard>,
    pub(crate) copy_feedback: Option<(Instant, &'static str)>,
}

impl App {
    pub fn new() -> anyhow::Result<Self> {
        let config = config::load()?;
        let theme = theme::by_name(&config.theme);
        let (store, data) = store::Store::open_active(&config)?;
        let storage_error = store.status();

        let app = Self {
            store,
            last_check: Instant::now(),
            storage_error,
            mouse: Default::default(),
            mouse_enabled: config.mouse,
            data,
            active_pane: ActivePane::Tasks,
            task_index: 0,
            task_lane: TaskLane::Inbox,
            input_mode: InputMode::Normal,
            theme,
            detail_scroll: 0,
            yank_buffer: String::new(),
            should_quit: false,
            clipboard: None,
            copy_feedback: None,
        };
        Ok(app)
    }

    pub fn save(&mut self) -> anyhow::Result<()> {
        let result = self.store.save(&self.data);
        self.storage_error = result
            .as_ref()
            .err()
            .map(|e| format!("Not saved: {e:#}"))
            .or_else(|| self.store.status());
        result
    }

    pub fn tick(&mut self) {
        // Never replace a draft, a delete confirmation or a drag target.
        let due = self.last_check.elapsed() >= Duration::from_secs(3);
        if (due || self.store.refreshing())
            && matches!(self.input_mode, InputMode::Normal)
            && self.active_pane == ActivePane::Tasks
            && self.mouse.dragged_card().is_none()
        {
            if due {
                self.last_check = Instant::now();
            }
            match self.store.refresh(&self.data) {
                Ok(Some(data)) => {
                    let selected = self.selected_task_id();
                    self.mouse.cancel();
                    self.data = data;
                    self.task_index = self
                        .tasks_for_lane(self.task_lane)
                        .iter()
                        .position(|t| Some(t.id) == selected)
                        .unwrap_or(0);
                    self.storage_error = self.store.status();
                }
                Ok(None)
                    if self
                        .storage_error
                        .as_ref()
                        .is_none_or(|s| !s.starts_with("Not saved:")) =>
                {
                    self.storage_error = self.store.status()
                }
                Ok(None) => {}
                Err(e) => self.storage_error = Some(format!("Sync: {e:#}")),
            }
        }
        let before = self.data.tasks.len();
        self.store.expire(&mut self.data, Utc::now());
        if self.data.tasks.len() != before {
            self.clamp_task_index();
        }
    }

    pub fn tasks_for_selected_project(&self) -> Vec<&Task> {
        let mut tasks: Vec<&Task> = self.data.tasks.iter().collect();
        sort_tasks(&mut tasks);
        tasks
    }

    pub fn tasks_for_lane(&self, lane: TaskLane) -> Vec<&Task> {
        let mut tasks: Vec<&Task> = self.data.tasks.iter().filter(|t| t.lane == lane).collect();
        sort_tasks(&mut tasks);
        tasks
    }

    pub fn selected_task(&self) -> Option<&Task> {
        let tasks = self.tasks_for_lane(self.task_lane);
        tasks.get(self.task_index).copied()
    }

    fn selected_task_id(&self) -> Option<Uuid> {
        self.selected_task().map(|t| t.id)
    }

    pub fn clipboard_message(&self) -> Option<&'static str> {
        self.copy_feedback
            .filter(|(until, _)| Instant::now() < *until)
            .map(|(_, message)| message)
    }

    fn copy_yank_buffer(&mut self) {
        // On Linux the clipboard owner must remain alive to serve paste requests.
        let message = if self.yank_buffer.is_empty() {
            "Nothing to copy"
        } else {
            if self.clipboard.is_none() {
                self.clipboard = arboard::Clipboard::new().ok();
            }
            if self
                .clipboard
                .as_mut()
                .is_some_and(|clipboard| clipboard.set_text(self.yank_buffer.clone()).is_ok())
            {
                "Copied to clipboard"
            } else {
                "Clipboard unavailable (yanked in app)"
            }
        };
        self.copy_feedback = Some((Instant::now() + Duration::from_secs(3), message));
    }

    fn copy_selected_description(&mut self) {
        let Some(task) = self.selected_task() else {
            return;
        };
        self.yank_buffer = task.description.clone();
        self.copy_yank_buffer();
    }

    fn copy_selected_task(&mut self, markdown: bool) {
        let Some(task) = self.selected_task() else {
            return;
        };
        let labels = task
            .label_ids
            .iter()
            .filter_map(|id| self.data.labels.iter().find(|label| label.id == *id))
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>();
        let status = if task.done { "Done" } else { "Open" };
        let due = task
            .due_date
            .map(|date| date.format("%b %d, %Y").to_string());
        let mut text = if markdown {
            format!("# {}\n\n", task.title)
        } else {
            format!("{}\n\n", task.title)
        };
        if markdown {
            text.push_str(&format!("- Status: {}\n", status));
            if task.pinned {
                text.push_str("- Priority: Yes\n");
            }
            if let Some(due) = &due {
                text.push_str(&format!("- Due: {}\n", due));
            }
            if !labels.is_empty() {
                text.push_str(&format!("- Labels: {}\n", labels.join(", ")));
            }
            if !task.description.is_empty() {
                text.push_str(&format!("\n## Description\n\n{}\n", task.description));
            }
            if !task.checklist.is_empty() {
                text.push_str("\n## Checklist\n\n");
                for item in &task.checklist {
                    text.push_str(&format!(
                        "- [{}] {}\n",
                        if item.done { "x" } else { " " },
                        item.text
                    ));
                }
            }
        } else {
            text.push_str(&format!("Status: {}\n", status));
            if task.pinned {
                text.push_str("Priority: Yes\n");
            }
            if let Some(due) = &due {
                text.push_str(&format!("Due: {}\n", due));
            }
            if !labels.is_empty() {
                text.push_str(&format!("Labels: {}\n", labels.join(", ")));
            }
            if !task.description.is_empty() {
                text.push_str(&format!("\n{}\n", task.description));
            }
            if !task.checklist.is_empty() {
                text.push_str("\nChecklist:\n");
                for item in &task.checklist {
                    text.push_str(&format!(
                        "[{}] {}\n",
                        if item.done { "x" } else { " " },
                        item.text
                    ));
                }
            }
        }
        self.yank_buffer = text;
        self.copy_yank_buffer();
    }

    fn clamp_task_index(&mut self) {
        let count = self.tasks_for_lane(self.task_lane).len();
        if self.task_index >= count {
            self.task_index = count.saturating_sub(1);
        }
    }

    fn move_lane_focus(&mut self, next: bool) {
        self.task_lane = match (self.task_lane, next) {
            (TaskLane::Inbox, true) => TaskLane::Todo,
            (TaskLane::Todo, true) => TaskLane::Done,
            (TaskLane::Done, true) => TaskLane::Done,
            (TaskLane::Done, false) => TaskLane::Todo,
            (TaskLane::Todo, false) => TaskLane::Inbox,
            (TaskLane::Inbox, false) => TaskLane::Inbox,
        };
        self.task_index = 0;
        self.detail_scroll = 0;
    }

    pub fn lane_title(lane: TaskLane) -> &'static str {
        match lane {
            TaskLane::Inbox => "ToDo",
            TaskLane::Todo => "In Progress",
            TaskLane::Done => "Done",
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.mouse.cancel();
        self.mouse.help_scroll = 0;
        match &self.input_mode {
            InputMode::Normal => self.handle_normal_key(key),
            InputMode::TaskEdit(_) => self.handle_task_edit_key(key),
            InputMode::ConfirmDiscard(_) => self.handle_confirm_discard_key(key),
            InputMode::DatePicker(_) => self.handle_date_picker_key(key),
            InputMode::LabelPicker(_) => self.handle_label_picker_key(key),
            InputMode::ChecklistEditor(_) => self.handle_checklist_editor_key(key),
            InputMode::Search(_) => self.handle_search_key(key),
            InputMode::ConfirmDelete(_) => self.handle_confirm_delete_key(key),
            InputMode::Help => self.handle_help_key(key),
        }
    }

    // --- Normal Mode ---

    fn handle_normal_key(&mut self, key: KeyEvent) {
        // Detail pane: only scroll and navigate
        if self.active_pane == ActivePane::Detail {
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.detail_scroll = self.detail_scroll.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.detail_scroll = self
                        .detail_scroll
                        .saturating_add(1)
                        .min(self.mouse.scroll_limit.get() as u16);
                }
                KeyCode::Tab => self.cycle_pane(false),
                KeyCode::BackTab => self.cycle_pane(true),
                KeyCode::Char('q') | KeyCode::Esc => {
                    self.active_pane = ActivePane::Tasks;
                }
                KeyCode::Char('e') => {
                    self.active_pane = ActivePane::Tasks;
                    self.start_edit();
                }
                KeyCode::Char('y') => self.copy_selected_task(false),
                KeyCode::Char('Y') => self.copy_selected_task(true),
                KeyCode::Char('c') => self.copy_selected_description(),
                KeyCode::Char('?') => self.input_mode = InputMode::Help,
                KeyCode::Char('/') => self.open_search(),
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.input_mode = InputMode::Help,
            KeyCode::Tab => self.cycle_pane(false),
            KeyCode::BackTab => self.cycle_pane(true),
            KeyCode::Up | KeyCode::Char('k') => self.move_up(),
            KeyCode::Down | KeyCode::Char('j') => self.move_down(),
            KeyCode::Left | KeyCode::Char('h') if self.active_pane == ActivePane::Tasks => {
                self.move_lane_focus(false);
            }
            KeyCode::Right | KeyCode::Char('l') if self.active_pane == ActivePane::Tasks => {
                self.move_lane_focus(true);
            }
            KeyCode::Char('H') if self.active_pane == ActivePane::Tasks => {
                self.move_task_lane(false)
            }
            KeyCode::Char('L') if self.active_pane == ActivePane::Tasks => {
                self.move_task_lane(true)
            }
            KeyCode::Char('p') if self.active_pane == ActivePane::Tasks => {
                self.toggle_task_priority();
            }
            KeyCode::Char('t') if self.active_pane == ActivePane::Tasks => {
                self.toggle_task_timer();
            }
            KeyCode::Char('n') => self.start_new(),
            KeyCode::Char('e') => self.start_edit(),
            KeyCode::Char('d') => self.start_delete(),
            KeyCode::Char('/') => self.open_search(),
            KeyCode::Enter => self.action_enter(),
            KeyCode::Char(' ') if self.active_pane == ActivePane::Tasks => {
                self.mark_selected_done()
            }
            _ => {}
        }
    }

    fn cycle_pane(&mut self, reverse: bool) {
        match self.active_pane {
            ActivePane::Tasks => self.move_lane_focus(!reverse),
            ActivePane::Detail => self.active_pane = ActivePane::Tasks,
        }
    }

    fn move_up(&mut self) {
        if self.active_pane == ActivePane::Tasks && self.task_index > 0 {
            self.task_index -= 1;
            self.detail_scroll = 0;
        }
    }

    fn move_down(&mut self) {
        if self.active_pane == ActivePane::Tasks {
            let count = self.tasks_for_lane(self.task_lane).len();
            if self.task_index < count.saturating_sub(1) {
                self.task_index += 1;
                self.detail_scroll = 0;
            }
        }
    }

    fn action_enter(&mut self) {
        if self.active_pane == ActivePane::Tasks && self.selected_task().is_some() {
            self.active_pane = ActivePane::Detail;
            self.detail_scroll = 0;
        }
    }

    fn start_new(&mut self) {
        if self.active_pane == ActivePane::Tasks {
            self.input_mode = InputMode::TaskEdit(TaskEditState {
                title: TextInput::empty(),
                description: TextInput::empty(),
                description_mode: DescriptionMode::Insert,
                description_pending_d: false,
                due_date: None,
                label_ids: vec![],
                checklist: vec![],
                active_field: TaskField::Title,
                editing_id: None,
                save_error: None,
            });
        }
    }

    fn start_edit(&mut self) {
        if self.active_pane != ActivePane::Tasks {
            return;
        }
        let task_data = self.selected_task().map(|t| {
            (
                t.id,
                t.title.clone(),
                t.description.clone(),
                t.due_date,
                t.label_ids.clone(),
                t.checklist.clone(),
            )
        });
        if let Some((id, title, description, due_date, label_ids, checklist)) = task_data {
            self.input_mode = InputMode::TaskEdit(TaskEditState {
                title: TextInput::new(title),
                description: TextInput::new(description),
                description_mode: DescriptionMode::Insert,
                description_pending_d: false,
                due_date,
                label_ids,
                checklist,
                active_field: TaskField::Title,
                editing_id: Some(id),
                save_error: None,
            });
        }
    }

    fn start_delete(&mut self) {
        if self.active_pane != ActivePane::Tasks {
            return;
        }
        let task_info = self.selected_task().map(|t| (t.id, t.title.clone()));
        if let Some((id, title)) = task_info {
            self.input_mode = InputMode::ConfirmDelete(DeleteTarget::Task { id, title });
        }
    }

    fn mark_selected_done(&mut self) {
        let Some(id) = self.selected_task_id() else {
            return;
        };
        let now = Utc::now();
        if let Some(task) = self.data.tasks.iter_mut().find(|t| t.id == id) {
            if task.lane == TaskLane::Done {
                task.lane = TaskLane::Todo;
                task.done = false;
                task.done_at = None;
            } else {
                task.lane = TaskLane::Done;
                task.done = true;
                task.done_at = Some(now);
                task.pinned = false;
                task.position = None;
                stop_running_session(task, now);
            }
            task.updated_at = now;
        }
        self.clamp_task_index();
        let _ = self.save();
    }

    fn move_task_lane(&mut self, next: bool) {
        let Some(id) = self.selected_task_id() else {
            return;
        };
        let dest = match (self.task_lane, next) {
            (TaskLane::Inbox, true) => TaskLane::Todo,
            (TaskLane::Todo, false) => TaskLane::Inbox,
            (TaskLane::Done, false) => TaskLane::Todo,
            (TaskLane::Todo, true) => TaskLane::Done,
            _ => return,
        };
        self.move_task_to(id, dest);
    }

    pub(crate) fn move_task_to(&mut self, id: Uuid, dest: TaskLane) {
        let now = Utc::now();
        if let Some(task) = self.data.tasks.iter_mut().find(|t| t.id == id) {
            if task.lane == dest {
                return;
            }
            task.lane = dest;
            task.done = dest == TaskLane::Done;
            task.done_at = if task.done { Some(now) } else { None };
            if task.done {
                task.pinned = false;
                task.position = None;
                stop_running_session(task, now);
            }
            task.updated_at = now;
        } else {
            // A completed task can expire during a drag.
            return;
        }
        self.task_lane = dest;
        self.task_index = self
            .tasks_for_lane(dest)
            .iter()
            .position(|t| t.id == id)
            .unwrap_or(0);
        self.detail_scroll = 0;
        let _ = self.save();
    }

    fn toggle_task_timer(&mut self) {
        let task_id = self.selected_task().filter(|t| !t.done).map(|t| t.id);
        let Some(id) = task_id else {
            return;
        };

        let now = Utc::now();
        let is_running = self.is_task_running(id);

        for task in &mut self.data.tasks {
            if task.id == id {
                if is_running {
                    stop_running_session(task, now);
                } else {
                    stop_running_session(task, now);
                    task.time_sessions.push(TimeSession::new_started());
                }
            } else if task.time_sessions.iter().any(|s| s.ended_at.is_none()) {
                stop_running_session(task, now);
            } else {
                continue;
            }
            task.updated_at = now;
        }

        let _ = self.save();
    }

    fn toggle_task_priority(&mut self) {
        let task_info = self
            .selected_task()
            .filter(|t| !t.done)
            .map(|t| (t.id, t.pinned));
        let Some((id, currently_pinned)) = task_info else {
            return;
        };

        if currently_pinned {
            // Remove priority: return to auto-sort
            if let Some(task) = self.data.tasks.iter_mut().find(|t| t.id == id) {
                task.pinned = false;
                task.position = None;
                task.updated_at = Utc::now();
            }
        } else {
            // Prioritize to top: find lowest existing position, go one lower
            let min_pos = self
                .data
                .tasks
                .iter()
                .filter(|t| !t.done && t.pinned && t.lane == self.task_lane)
                .filter_map(|t| t.position)
                .min()
                .unwrap_or(1001);
            let new_pos = min_pos.saturating_sub(1);
            if let Some(task) = self.data.tasks.iter_mut().find(|t| t.id == id) {
                task.pinned = true;
                task.position = Some(new_pos);
                task.updated_at = Utc::now();
            }
        }
        // Follow the task to its new position in the sorted list
        if let Some(new_idx) = self
            .tasks_for_lane(self.task_lane)
            .iter()
            .position(|t| t.id == id)
        {
            self.task_index = new_idx;
        }
        let _ = self.save();
    }

    // --- Task Edit Mode ---

    fn handle_task_edit_key(&mut self, key: KeyEvent) {
        if is_save(key) {
            self.save_task();
            return;
        }
        let intercept_esc = matches!(
            &self.input_mode,
            InputMode::TaskEdit(state)
                if state.active_field == TaskField::Description
                    && (state.description_pending_d
                        || !matches!(state.description_mode, DescriptionMode::Normal))
        );
        let active_field = match &self.input_mode {
            InputMode::TaskEdit(state) => state.active_field,
            _ => return,
        };
        match key.code {
            KeyCode::Esc if intercept_esc => {
                self.handle_description_key(key);
            }
            KeyCode::Esc => self.request_close_task(),
            KeyCode::Enter if active_field == TaskField::Description => {
                self.handle_description_key(key);
            }
            KeyCode::Enter => {
                self.task_edit_enter();
            }
            KeyCode::Tab => {
                self.task_edit_cycle_field(false);
            }
            KeyCode::BackTab => {
                self.task_edit_cycle_field(true);
            }
            KeyCode::Down if active_field != TaskField::Description => {
                self.task_edit_cycle_field(false);
            }
            KeyCode::Up if active_field != TaskField::Description => {
                self.task_edit_cycle_field(true);
            }
            _ => {
                if let InputMode::TaskEdit(ref mut state) = self.input_mode {
                    match state.active_field {
                        TaskField::Title => apply_text_input(&mut state.title, key),
                        TaskField::Description => {
                            self.handle_description_key(key);
                        }
                        TaskField::DueDate => {
                            if matches!(key.code, KeyCode::Backspace | KeyCode::Delete) {
                                state.due_date = None;
                            }
                        }
                        TaskField::Labels | TaskField::Checklist => {}
                    }
                }
            }
        }
    }

    fn handle_description_key(&mut self, key: KeyEvent) {
        let InputMode::TaskEdit(state) = &mut self.input_mode else {
            return;
        };

        let visual = state.description_mode.clone();
        match visual {
            DescriptionMode::Insert => match key.code {
                KeyCode::Esc => {
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Up => move_cursor_up(&mut state.description),
                KeyCode::Down => move_cursor_down(&mut state.description),
                KeyCode::Enter => state.description.insert_char('\n'),
                _ => {
                    state.description_pending_d = false;
                    apply_text_input(&mut state.description, key)
                }
            },
            DescriptionMode::Normal => match key.code {
                KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                }
                KeyCode::Char('i') => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                }
                KeyCode::Char('v') => {
                    state.description_pending_d = false;
                    state.description_mode = DescriptionMode::VisualChar {
                        anchor: state.description.cursor,
                    };
                }
                KeyCode::Char('V') => {
                    state.description_pending_d = false;
                    state.description_mode = DescriptionMode::VisualLine {
                        anchor: state.description.cursor,
                    };
                }
                KeyCode::Char('d') => {
                    if state.description_pending_d {
                        let start = line_start(&state.description.text, state.description.cursor);
                        let mut end = line_end(&state.description.text, state.description.cursor);
                        if end < state.description.text.len() {
                            end += 1;
                        }
                        delete_range(&mut state.description, start, end);
                        state.description_pending_d = false;
                    } else {
                        state.description_pending_d = true;
                    }
                }
                KeyCode::Char('p') => {
                    state.description_pending_d = false;
                    insert_text(&mut state.description, &self.yank_buffer)
                }
                KeyCode::Char('h') | KeyCode::Left => {
                    state.description_pending_d = false;
                    state.description.move_left()
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    state.description_pending_d = false;
                    state.description.move_right()
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    state.description_pending_d = false;
                    move_cursor_up(&mut state.description)
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    state.description_pending_d = false;
                    move_cursor_down(&mut state.description)
                }
                KeyCode::Char('0') | KeyCode::Home => {
                    state.description_pending_d = false;
                    move_cursor_line_start(&mut state.description)
                }
                KeyCode::Char('$') | KeyCode::End => {
                    state.description_pending_d = false;
                    move_cursor_line_end(&mut state.description)
                }
                KeyCode::Esc => state.description_pending_d = false,
                KeyCode::Enter => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                    state.description.insert_char('\n');
                }
                _ => state.description_pending_d = false,
            },
            DescriptionMode::VisualChar { anchor } => match key.code {
                KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                }
                KeyCode::Esc => {
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Enter => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                    state.description.insert_char('\n');
                }
                KeyCode::Char('y') => {
                    let (start, end) = selection_bounds(anchor, state.description.cursor);
                    self.yank_buffer = state.description.text[start..end].to_string();
                    state.description.cursor = start;
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                    self.copy_yank_buffer();
                }
                KeyCode::Char('d') | KeyCode::Char('p') => {
                    let (start, end) = selection_bounds(anchor, state.description.cursor);
                    delete_range(&mut state.description, start, end);
                    if matches!(key.code, KeyCode::Char('p')) {
                        insert_text(&mut state.description, &self.yank_buffer);
                    }
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Char('h') | KeyCode::Left => state.description.move_left(),
                KeyCode::Char('l') | KeyCode::Right => state.description.move_right(),
                KeyCode::Char('k') | KeyCode::Up => move_cursor_up(&mut state.description),
                KeyCode::Char('j') | KeyCode::Down => move_cursor_down(&mut state.description),
                KeyCode::Char('0') | KeyCode::Home => {
                    move_cursor_line_start(&mut state.description)
                }
                KeyCode::Char('$') | KeyCode::End => move_cursor_line_end(&mut state.description),
                _ => {}
            },
            DescriptionMode::VisualLine { anchor } => match key.code {
                KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                }
                KeyCode::Esc => {
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Enter => {
                    state.description_mode = DescriptionMode::Insert;
                    state.description_pending_d = false;
                    state.description.insert_char('\n');
                }
                KeyCode::Char('y') => {
                    let (start, end) = line_selection_bounds(
                        &state.description.text,
                        anchor,
                        state.description.cursor,
                    );
                    self.yank_buffer = state.description.text[start..end].to_string();
                    state.description.cursor = start;
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                    self.copy_yank_buffer();
                }
                KeyCode::Char('d') | KeyCode::Char('p') => {
                    let (start, end) = line_selection_bounds(
                        &state.description.text,
                        anchor,
                        state.description.cursor,
                    );
                    delete_range(&mut state.description, start, end);
                    if matches!(key.code, KeyCode::Char('p')) {
                        insert_text(&mut state.description, &self.yank_buffer);
                    }
                    state.description_mode = DescriptionMode::Normal;
                    state.description_pending_d = false;
                }
                KeyCode::Char('h') | KeyCode::Left => state.description.move_left(),
                KeyCode::Char('l') | KeyCode::Right => state.description.move_right(),
                KeyCode::Char('k') | KeyCode::Up => move_cursor_up(&mut state.description),
                KeyCode::Char('j') | KeyCode::Down => move_cursor_down(&mut state.description),
                KeyCode::Char('0') | KeyCode::Home => {
                    move_cursor_line_start(&mut state.description)
                }
                KeyCode::Char('$') | KeyCode::End => move_cursor_line_end(&mut state.description),
                _ => {}
            },
        }
    }

    fn task_edit_enter(&mut self) {
        let field = match &self.input_mode {
            InputMode::TaskEdit(s) => s.active_field,
            _ => return,
        };

        // Description: Enter inserts a newline only in insert mode
        if field == TaskField::Description {
            if let InputMode::TaskEdit(ref mut state) = self.input_mode {
                if matches!(state.description_mode, DescriptionMode::Insert) {
                    state.description.insert_char('\n');
                }
            }
            return;
        }

        match field {
            TaskField::DueDate => {
                if let InputMode::TaskEdit(task_state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    let date = task_state
                        .due_date
                        .unwrap_or_else(|| Local::now().date_naive());
                    self.input_mode = InputMode::DatePicker(DatePickerState {
                        selected: date,
                        year: date.year(),
                        month: date.month(),
                        task_state,
                    });
                }
            }
            TaskField::Labels => {
                if let InputMode::TaskEdit(task_state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    let assigned = task_state.label_ids.clone();
                    self.input_mode = InputMode::LabelPicker(LabelPickerState {
                        index: 0,
                        page: RowPage::default(),
                        assigned,
                        task_state,
                        creating: None,
                    });
                }
            }
            TaskField::Checklist => {
                if let InputMode::TaskEdit(task_state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    let items = task_state.checklist.clone();
                    self.input_mode = InputMode::ChecklistEditor(ChecklistEditorState {
                        index: 0,
                        page: RowPage::default(),
                        items,
                        task_state,
                        editing: None,
                    });
                }
            }
            _ => {
                self.save_task();
            }
        }
    }

    fn task_edit_cycle_field(&mut self, reverse: bool) {
        if let InputMode::TaskEdit(ref mut state) = self.input_mode {
            state.active_field = if reverse {
                match state.active_field {
                    TaskField::Title => TaskField::Checklist,
                    TaskField::Description => TaskField::Title,
                    TaskField::DueDate => TaskField::Description,
                    TaskField::Labels => TaskField::DueDate,
                    TaskField::Checklist => TaskField::Labels,
                }
            } else {
                match state.active_field {
                    TaskField::Title => TaskField::Description,
                    TaskField::Description => TaskField::DueDate,
                    TaskField::DueDate => TaskField::Labels,
                    TaskField::Labels => TaskField::Checklist,
                    TaskField::Checklist => TaskField::Title,
                }
            };
        }
    }

    pub fn task_draft_dirty(&self, state: &TaskEditState) -> bool {
        if let Some(id) = state.editing_id {
            self.data
                .tasks
                .iter()
                .find(|t| t.id == id)
                .is_none_or(|task| state.differs_from(task))
        } else {
            !state.title.text.is_empty()
                || !state.description.text.is_empty()
                || state.due_date.is_some()
                || !state.label_ids.is_empty()
                || !state.checklist.is_empty()
        }
    }

    fn request_close_task(&mut self) {
        let InputMode::TaskEdit(state) = std::mem::replace(&mut self.input_mode, InputMode::Normal)
        else {
            return;
        };
        if self.task_draft_dirty(&state) {
            self.input_mode = InputMode::ConfirmDiscard(state);
        } else {
            self.leave_task_editor(state.editing_id);
        }
    }

    fn handle_confirm_discard_key(&mut self, key: KeyEvent) {
        if !is_save(key) && !matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'y')) {
            return;
        }
        let InputMode::ConfirmDiscard(state) =
            std::mem::replace(&mut self.input_mode, InputMode::Normal)
        else {
            return;
        };
        if key.code == KeyCode::Char('y') {
            self.leave_task_editor(state.editing_id);
        } else {
            self.input_mode = InputMode::TaskEdit(state);
            if is_save(key) {
                self.save_task();
            }
        }
    }

    fn leave_task_editor(&mut self, id: Option<Uuid>) {
        self.active_pane = ActivePane::Tasks;
        if let Some(id) = id {
            if let Some(lane) = self.data.tasks.iter().find(|t| t.id == id).map(|t| t.lane) {
                if let Some(index) = self.tasks_for_lane(lane).iter().position(|t| t.id == id) {
                    self.task_lane = lane;
                    self.task_index = index;
                    self.detail_scroll = 0;
                    self.active_pane = ActivePane::Detail;
                }
            }
        }
    }

    fn save_task(&mut self) {
        let InputMode::TaskEdit(state) = &mut self.input_mode else {
            return;
        };
        let title = state.title.text.trim();
        if title.is_empty() {
            state.save_error = Some("A task title is required");
            return;
        }
        let index = if let Some(id) = state.editing_id {
            let Some(index) = self.data.tasks.iter().position(|t| t.id == id) else {
                state.save_error = Some("Task no longer available; edits kept");
                return;
            };
            index
        } else {
            self.data.tasks.len()
        };
        let previous = self.data.tasks.get(index).cloned();
        let mut task = previous
            .clone()
            .unwrap_or_else(|| Task::new(title.to_owned()));
        if state.differs_from(&task) {
            task.title = title.to_owned();
            task.description = state.description.text.clone();
            task.due_date = state.due_date;
            task.label_ids = state.label_ids.clone();
            task.checklist = state.checklist.clone();
            task.updated_at = Utc::now();
        }
        let id = task.id;
        let saved_title = task.title.clone();
        if previous.is_some() {
            self.data.tasks[index] = task;
        } else {
            self.data.tasks.push(task);
        }
        let saved = self.save().is_ok();
        let InputMode::TaskEdit(state) = &mut self.input_mode else {
            unreachable!("saving does not change modes");
        };
        if saved {
            state.editing_id = Some(id);
            if state.title.text != saved_title {
                state.title = TextInput::new(saved_title);
            }
            state.save_error = None;
        } else {
            // Keep the draft dirty so closing it still requires confirmation.
            if let Some(task) = previous {
                self.data.tasks[index] = task;
            } else {
                self.data.tasks.pop();
            }
            state.save_error = Some("Not saved; Ctrl+S to retry");
        }
    }

    // --- Date Picker Mode ---

    fn handle_date_picker_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                if let InputMode::DatePicker(state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    self.input_mode = InputMode::TaskEdit(state.task_state);
                }
            }
            KeyCode::Enter => {
                if let InputMode::DatePicker(mut state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    state.task_state.due_date = Some(state.selected);
                    self.input_mode = InputMode::TaskEdit(state.task_state);
                }
            }
            KeyCode::Backspace => {
                if let InputMode::DatePicker(mut state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    state.task_state.due_date = None;
                    self.input_mode = InputMode::TaskEdit(state.task_state);
                }
            }
            _ => {
                if let InputMode::DatePicker(ref mut state) = self.input_mode {
                    match key.code {
                        KeyCode::Left => {
                            if let Some(d) = state.selected.pred_opt() {
                                state.selected = d;
                                state.year = d.year();
                                state.month = d.month();
                            }
                        }
                        KeyCode::Right => {
                            if let Some(d) = state.selected.succ_opt() {
                                state.selected = d;
                                state.year = d.year();
                                state.month = d.month();
                            }
                        }
                        KeyCode::Up => {
                            if let Some(d) =
                                state.selected.checked_sub_signed(chrono::Duration::days(7))
                            {
                                state.selected = d;
                                state.year = d.year();
                                state.month = d.month();
                            }
                        }
                        KeyCode::Down => {
                            if let Some(d) =
                                state.selected.checked_add_signed(chrono::Duration::days(7))
                            {
                                state.selected = d;
                                state.year = d.year();
                                state.month = d.month();
                            }
                        }
                        KeyCode::Char('<') | KeyCode::PageUp => {
                            if state.month == 1 {
                                state.month = 12;
                                state.year -= 1;
                            } else {
                                state.month -= 1;
                            }
                            let max_day = days_in_month(state.year, state.month);
                            let day = state.selected.day().min(max_day);
                            if let Some(d) = NaiveDate::from_ymd_opt(state.year, state.month, day) {
                                state.selected = d;
                            }
                        }
                        KeyCode::Char('>') | KeyCode::PageDown => {
                            if state.month == 12 {
                                state.month = 1;
                                state.year += 1;
                            } else {
                                state.month += 1;
                            }
                            let max_day = days_in_month(state.year, state.month);
                            let day = state.selected.day().min(max_day);
                            if let Some(d) = NaiveDate::from_ymd_opt(state.year, state.month, day) {
                                state.selected = d;
                            }
                        }
                        KeyCode::Char('t') => {
                            state.selected = Local::now().date_naive();
                            state.year = state.selected.year();
                            state.month = state.selected.month();
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // --- Label Picker Mode ---

    fn handle_label_picker_key(&mut self, key: KeyEvent) {
        let is_creating = matches!(
            &self.input_mode,
            InputMode::LabelPicker(s) if s.creating.is_some()
        );
        if is_creating {
            self.handle_label_create_key(key);
            return;
        }

        if is_save(key) || key.code == KeyCode::Enter {
            if let InputMode::LabelPicker(mut state) =
                std::mem::replace(&mut self.input_mode, InputMode::Normal)
            {
                state.task_state.label_ids = state.assigned;
                self.input_mode = InputMode::TaskEdit(state.task_state);
            }
            return;
        }

        match key.code {
            KeyCode::Esc => {
                if let InputMode::LabelPicker(state) =
                    std::mem::replace(&mut self.input_mode, InputMode::Normal)
                {
                    self.input_mode = InputMode::TaskEdit(state.task_state);
                }
            }
            _ => {
                if let InputMode::LabelPicker(ref mut state) = self.input_mode {
                    let label_count = self.data.labels.len();
                    if state.page.navigate(key.code) {
                        return;
                    }
                    match key.code {
                        KeyCode::Up | KeyCode::Char('k') => {
                            if state.index > 0 {
                                state.index -= 1;
                            }
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            if state.index < label_count.saturating_sub(1) {
                                state.index += 1;
                            }
                        }
                        KeyCode::Char(' ') => {
                            if let Some(label) = self.data.labels.get(state.index) {
                                let id = label.id;
                                if state.assigned.contains(&id) {
                                    state.assigned.retain(|&x| x != id);
                                } else {
                                    state.assigned.push(id);
                                }
                            }
                        }
                        KeyCode::Char('n') => {
                            state.creating = Some(LabelCreateState {
                                name: TextInput::empty(),
                                color_index: 0,
                                active_field: LabelCreateField::Name,
                            });
                        }
                        KeyCode::Char('d') => {
                            if let Some(label) = self.data.labels.get(state.index) {
                                let id = label.id;
                                self.data.labels.remove(state.index);
                                state.assigned.retain(|&x| x != id);
                                for task in &mut self.data.tasks {
                                    task.label_ids.retain(|&x| x != id);
                                }
                                if state.index >= self.data.labels.len() && state.index > 0 {
                                    state.index -= 1;
                                }
                                let _ = self.save();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn handle_label_create_key(&mut self, key: KeyEvent) {
        if is_save(key) || key.code == KeyCode::Enter {
            let new_label = if let InputMode::LabelPicker(ref state) = self.input_mode {
                state.creating.as_ref().and_then(|c| {
                    let name = c.name.text.trim().to_string();
                    if name.is_empty() {
                        None
                    } else {
                        Some(Label::new(
                            name,
                            LABEL_COLOR_NAMES[c.color_index].to_string(),
                        ))
                    }
                })
            } else {
                None
            };
            if let Some(label) = new_label {
                self.data.labels.push(label);
                let _ = self.save();
            }
            if let InputMode::LabelPicker(ref mut state) = self.input_mode {
                state.creating = None;
                state.index = self.data.labels.len().saturating_sub(1);
            }
            return;
        }
        match key.code {
            KeyCode::Esc => {
                if let InputMode::LabelPicker(ref mut state) = self.input_mode {
                    state.creating = None;
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if let InputMode::LabelPicker(ref mut state) = self.input_mode {
                    if let Some(ref mut creating) = state.creating {
                        creating.active_field = match creating.active_field {
                            LabelCreateField::Name => LabelCreateField::Color,
                            LabelCreateField::Color => LabelCreateField::Name,
                        };
                    }
                }
            }
            _ => {
                if let InputMode::LabelPicker(ref mut state) = self.input_mode {
                    if let Some(ref mut creating) = state.creating {
                        match creating.active_field {
                            LabelCreateField::Name => {
                                apply_text_input(&mut creating.name, key);
                            }
                            LabelCreateField::Color => match key.code {
                                KeyCode::Left => {
                                    if creating.color_index > 0 {
                                        creating.color_index -= 1;
                                    }
                                }
                                KeyCode::Right => {
                                    if creating.color_index < LABEL_COLOR_NAMES.len() - 1 {
                                        creating.color_index += 1;
                                    }
                                }
                                _ => {}
                            },
                        }
                    }
                }
            }
        }
    }

    // --- Checklist Editor Mode ---

    fn handle_checklist_editor_key(&mut self, key: KeyEvent) {
        let InputMode::ChecklistEditor(state) = &mut self.input_mode else {
            return;
        };
        if state.editing.is_some() {
            Self::handle_checklist_text_key(state, key);
            if !is_save(key) {
                return;
            }
        }
        if state.page.navigate(key.code) {
            return;
        }
        if is_save(key) || key.code == KeyCode::Esc {
            if let InputMode::ChecklistEditor(mut state) =
                std::mem::replace(&mut self.input_mode, InputMode::Normal)
            {
                state.task_state.checklist = state.items;
                self.input_mode = InputMode::TaskEdit(state.task_state);
            }
            return;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                state.index = state.index.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if state.index < state.items.len().saturating_sub(1) {
                    state.index += 1;
                }
            }
            KeyCode::Char(' ') => {
                if let Some(item) = state.items.get_mut(state.index) {
                    item.done = !item.done;
                }
            }
            KeyCode::Char('n') => {
                // A draft lives past the last item until it is confirmed.
                state.index = state.items.len();
                state.editing = Some(TextInput::empty());
            }
            KeyCode::Char('e') => {
                if let Some(item) = state.items.get(state.index) {
                    state.editing = Some(TextInput::new(item.text.clone()));
                }
            }
            KeyCode::Char('d') => {
                if !state.items.is_empty() {
                    state.items.remove(state.index);
                    if state.index >= state.items.len() && state.index > 0 {
                        state.index -= 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_checklist_text_key(state: &mut ChecklistEditorState, key: KeyEvent) {
        let Some(input) = &mut state.editing else {
            return;
        };
        if !matches!(key.code, KeyCode::Enter | KeyCode::Esc) && !is_save(key) {
            apply_text_input(input, key);
            return;
        }
        let text = input.text.trim();
        if key.code != KeyCode::Esc && !text.is_empty() {
            if let Some(item) = state.items.get_mut(state.index) {
                item.text = text.to_owned();
            } else {
                state.items.push(ChecklistItem::new(text.to_owned()));
                if key.code == KeyCode::Enter {
                    state.index = state.items.len();
                    state.editing = Some(TextInput::empty());
                    return;
                }
            }
        }
        state.editing = None;
        state.index = state.index.min(state.items.len().saturating_sub(1));
    }

    // --- Confirm Delete Mode ---

    fn handle_confirm_delete_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => {
                self.confirm_delete();
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
            }
            _ => {}
        }
    }

    fn confirm_delete(&mut self) {
        let task_id = match &self.input_mode {
            InputMode::ConfirmDelete(DeleteTarget::Task { id, .. }) => Some(*id),
            _ => None,
        };
        if let Some(id) = task_id {
            self.data.tasks.retain(|t| t.id != id);
            self.clamp_task_index();
            let _ = self.save();
        }
        self.input_mode = InputMode::Normal;
    }

    // --- Search Mode ---

    fn open_search(&mut self) {
        let results = self.compute_search_results("");
        self.input_mode = InputMode::Search(SearchState {
            query: TextInput::empty(),
            results,
            selected: 0,
        });
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
            }
            KeyCode::Enter => {
                self.jump_to_search_result();
            }
            KeyCode::Up => {
                if let InputMode::Search(ref mut state) = self.input_mode {
                    if state.selected > 0 {
                        state.selected -= 1;
                    }
                }
            }
            KeyCode::Down => {
                if let InputMode::Search(ref mut state) = self.input_mode {
                    if state.selected < state.results.len().saturating_sub(1) {
                        state.selected += 1;
                    }
                }
            }
            _ => {
                if let InputMode::Search(ref mut state) = self.input_mode {
                    apply_text_input(&mut state.query, key);
                }
                let query = match &self.input_mode {
                    InputMode::Search(s) => s.query.text.clone(),
                    _ => return,
                };
                let results = self.compute_search_results(&query);
                if let InputMode::Search(ref mut state) = self.input_mode {
                    state.results = results;
                    state.selected = 0;
                }
            }
        }
    }

    fn compute_search_results(&self, query: &str) -> Vec<SearchResult> {
        let mut results = Vec::new();

        for task in &self.data.tasks {
            let project_name = Self::lane_title(task.lane).to_string();

            if query.is_empty() {
                results.push(SearchResult {
                    task_id: task.id,
                    title: task.title.clone(),
                    project_name,
                    due_date: task.due_date,
                    done: task.done,
                    label_ids: task.label_ids.clone(),
                    matched_indices: vec![],
                });
            } else {
                let title_match = fuzzy_match(query, &task.title);
                let desc_match = if query.len() >= 2 {
                    fuzzy_match(query, &task.description)
                } else {
                    None
                };

                if let Some(m) = title_match {
                    results.push(SearchResult {
                        task_id: task.id,
                        title: task.title.clone(),
                        project_name,
                        due_date: task.due_date,
                        done: task.done,
                        label_ids: task.label_ids.clone(),
                        matched_indices: m.matched_indices,
                    });
                } else if let Some(_m) = desc_match {
                    results.push(SearchResult {
                        task_id: task.id,
                        title: task.title.clone(),
                        project_name,
                        due_date: task.due_date,
                        done: task.done,
                        label_ids: task.label_ids.clone(),
                        matched_indices: vec![],
                    });
                }
            }
        }

        if query.is_empty() {
            // Sort undone first, then by due date
            results.sort_by(|a, b| {
                a.done
                    .cmp(&b.done)
                    .then_with(|| a.due_date.cmp(&b.due_date))
            });
        } else {
            // Sort by match quality (more matched_indices chars = better, prefer shorter titles)
            results.sort_by(|a, b| {
                let sa = a.matched_indices.len() as i32 * 10 - a.title.len() as i32
                    + if a.done { -50 } else { 0 };
                let sb = b.matched_indices.len() as i32 * 10 - b.title.len() as i32
                    + if b.done { -50 } else { 0 };
                sb.cmp(&sa)
            });
        }

        results.truncate(15);
        results
    }

    fn jump_to_search_result(&mut self) {
        let target = match &self.input_mode {
            InputMode::Search(s) => s.results.get(s.selected).map(|r| r.task_id),
            _ => None,
        };

        let Some(task_id) = target else {
            self.input_mode = InputMode::Normal;
            return;
        };

        self.task_lane = self
            .data
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .map(|t| t.lane)
            .unwrap_or(TaskLane::Inbox);
        let tasks = self.tasks_for_lane(self.task_lane);
        if let Some(ti) = tasks.iter().position(|t| t.id == task_id) {
            self.task_index = ti;
        }

        self.active_pane = ActivePane::Tasks;
        self.input_mode = InputMode::Normal;
    }

    pub fn is_task_running(&self, task_id: Uuid) -> bool {
        self.data
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .map(|t| t.time_sessions.iter().any(|s| s.ended_at.is_none()))
            .unwrap_or(false)
    }

    pub fn task_tracked_seconds(&self, task_id: Uuid) -> i64 {
        let now = Utc::now();
        self.data
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .map(|t| {
                t.time_sessions
                    .iter()
                    .map(|s| {
                        let end = s.ended_at.unwrap_or(now);
                        (end - s.started_at).num_seconds().max(0)
                    })
                    .sum()
            })
            .unwrap_or(0)
    }

    pub fn running_task_summary(&self) -> Option<(String, i64)> {
        let now = Utc::now();
        self.data.tasks.iter().find_map(|task| {
            task.time_sessions
                .iter()
                .any(|s| s.ended_at.is_none())
                .then(|| {
                    let seconds = task
                        .time_sessions
                        .iter()
                        .map(|s| {
                            let end = s.ended_at.unwrap_or(now);
                            (end - s.started_at).num_seconds().max(0)
                        })
                        .sum();
                    (task.title.clone(), seconds)
                })
        })
    }

    // --- Help Mode ---

    fn handle_help_key(&mut self, _key: KeyEvent) {
        self.input_mode = InputMode::Normal;
    }

    // --- Paste ---

    pub fn handle_paste(&mut self, text: &str) {
        match &mut self.input_mode {
            InputMode::TaskEdit(state) => match state.active_field {
                TaskField::Title => paste_into(&mut state.title, text, false),
                TaskField::Description => paste_into(&mut state.description, text, true),
                _ => {}
            },
            InputMode::Search(state) => {
                paste_into(&mut state.query, text, false);
            }
            InputMode::LabelPicker(state) => {
                if let Some(ref mut creating) = state.creating {
                    if creating.active_field == LabelCreateField::Name {
                        paste_into(&mut creating.name, text, false);
                    }
                }
            }
            InputMode::ChecklistEditor(state) => {
                if let Some(ref mut input) = state.editing {
                    paste_into(input, text, false);
                }
            }
            _ => {}
        }
        // Recompute search results after paste
        if let InputMode::Search(_) = &self.input_mode {
            let query = match &self.input_mode {
                InputMode::Search(s) => s.query.text.clone(),
                _ => return,
            };
            let results = self.compute_search_results(&query);
            if let InputMode::Search(ref mut s) = self.input_mode {
                s.results = results;
                s.selected = 0;
            }
        }
    }
}

// --- Utility ---

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    next.unwrap().pred_opt().unwrap().day()
}

pub struct FuzzyMatch {
    pub matched_indices: Vec<usize>,
}

pub fn stop_running_session(task: &mut Task, now: chrono::DateTime<Utc>) {
    if let Some(session) = task
        .time_sessions
        .iter_mut()
        .rev()
        .find(|s| s.ended_at.is_none())
    {
        session.ended_at = Some(now.max(session.started_at));
    }
}

pub fn format_duration_compact(total_seconds: i64) -> String {
    let total_seconds = total_seconds.max(0);
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;

    if hours > 0 {
        format!("{}h {:02}m", hours, minutes)
    } else {
        format!("{}m", minutes)
    }
}

fn fuzzy_match(query: &str, target: &str) -> Option<FuzzyMatch> {
    let query_chars: Vec<char> = query.to_lowercase().chars().collect();
    let target_chars: Vec<char> = target.to_lowercase().chars().collect();

    if query_chars.is_empty() {
        return Some(FuzzyMatch {
            matched_indices: vec![],
        });
    }

    let mut matched = Vec::new();
    let mut qi = 0;

    for (ti, &tc) in target_chars.iter().enumerate() {
        if qi < query_chars.len() && tc == query_chars[qi] {
            matched.push(ti);
            qi += 1;
        }
    }

    if qi == query_chars.len() {
        Some(FuzzyMatch {
            matched_indices: matched,
        })
    } else {
        None
    }
}
