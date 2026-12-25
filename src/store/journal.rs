//! Immutable events transported by a folder synchronizer. Only the initial
//! snapshot has a shared name; it is created once, never updated.
use super::{changes, read, write};
use crate::model::{AppData, ChecklistItem, Label, Task, TaskLane, TimeSession};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Board {
    version: u8,
    id: Uuid,
    data: AppData,
}

// Validate the destination before appending, without allocating the whole board.
#[derive(Deserialize)]
struct Header {
    version: u8,
    id: Uuid,
}

#[derive(Serialize, Deserialize)]
struct Event {
    board: Uuid,
    clock: u64,
    changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
enum Change {
    Create(Task),
    Edit {
        id: Uuid,
        updated_at: DateTime<Utc>,
        fields: Vec<Field>,
    },
    Delete(Uuid),
    Label(Label),
    RemoveLabel(Uuid),
}

// Coupled fields are registers, not independent values (e.g. lane and done).
#[derive(Serialize, Deserialize)]
enum Field {
    Title(String),
    Description(String),
    Due(Option<NaiveDate>),
    Lane(TaskLane, Option<DateTime<Utc>>),
    Priority(bool, Option<u32>),
    Sessions(Vec<TimeSession>),
    Assign(Uuid),
    Unassign(Uuid),
    AddItem(ChecklistItem),
    EditItem(ChecklistItem),
    RemoveItem(Uuid),
}

fn diff(old: &Task, new: &Task) -> Vec<Field> {
    let mut fields = vec![];
    if old.title != new.title {
        fields.push(Field::Title(new.title.clone()));
    }
    if old.description != new.description {
        fields.push(Field::Description(new.description.clone()));
    }
    if old.due_date != new.due_date {
        fields.push(Field::Due(new.due_date));
    }
    if (old.lane, old.done_at) != (new.lane, new.done_at) {
        fields.push(Field::Lane(new.lane, new.done_at));
    }
    if (old.pinned, old.position) != (new.pinned, new.position) {
        fields.push(Field::Priority(new.pinned, new.position));
    }
    if old.time_sessions != new.time_sessions {
        fields.push(Field::Sessions(new.time_sessions.clone()));
    }
    for &id in &old.label_ids {
        if !new.label_ids.contains(&id) {
            fields.push(Field::Unassign(id));
        }
    }
    for &id in &new.label_ids {
        if !old.label_ids.contains(&id) {
            fields.push(Field::Assign(id));
        }
    }
    for (id, prev, next) in changes(&old.checklist, &new.checklist, |i| i.id) {
        fields.push(match (prev, next) {
            (None, Some(item)) => Field::AddItem(item.clone()),
            (Some(_), Some(item)) => Field::EditItem(item.clone()),
            (_, None) => Field::RemoveItem(id),
        });
    }
    fields
}

impl Field {
    fn apply(self, t: &mut Task) {
        match self {
            Self::Title(v) => t.title = v,
            Self::Description(v) => t.description = v,
            Self::Due(v) => t.due_date = v,
            Self::Lane(lane, at) => {
                t.lane = lane;
                t.done = lane == TaskLane::Done;
                t.done_at = at;
            }
            Self::Priority(pinned, pos) => {
                t.pinned = pinned;
                t.position = pos;
            }
            Self::Sessions(v) => t.time_sessions = v,
            Self::Assign(id) => {
                if !t.label_ids.contains(&id) {
                    t.label_ids.push(id);
                }
            }
            Self::Unassign(id) => t.label_ids.retain(|&x| x != id),
            Self::AddItem(item) => t.checklist.push(item),
            Self::EditItem(item) => {
                if let Some(slot) = t.checklist.iter_mut().find(|i| i.id == item.id) {
                    *slot = item;
                }
            }
            Self::RemoveItem(id) => t.checklist.retain(|i| i.id != id),
        }
    }
}

pub(super) fn init(root: &Path, data: &AppData) -> Result<()> {
    // Never initialize independently on a second device or reuse an old folder.
    fs::create_dir(root)
        .with_context(|| format!("create new journal directory {}", root.display()))?;
    write(
        &root.join("board.json"),
        &Board {
            version: 1,
            id: Uuid::new_v4(),
            data: data.clone(),
        },
    )
}

pub(super) struct Journal {
    root: PathBuf,
    board: Uuid,
    seen: HashSet<Uuid>,
    clock: u64,
}

impl Journal {
    pub(super) fn open(root: PathBuf) -> Result<(Self, AppData)> {
        let base: Board = read(&root.join("board.json"))
            .context("cannot open journal; wait for sync or initialize once with --init-journal")?;
        ensure!(base.version == 1, "unsupported journal version");
        let mut j = Self {
            root,
            board: base.id,
            seen: HashSet::new(),
            clock: 0,
        };
        let ids = j.ids()?;
        let data = j.replay(base.data, ids)?;
        Ok((j, data))
    }

    fn ids(&self) -> Result<HashSet<Uuid>> {
        let dir = self.root.join("events");
        let mut ids = HashSet::new();
        if dir.try_exists()? {
            for entry in fs::read_dir(&dir)? {
                let path = entry?.path();
                if path.extension().is_none_or(|s| s != "json") {
                    continue;
                }
                let id = Uuid::parse_str(&path.file_stem().unwrap().to_string_lossy())
                    .with_context(|| format!("unexpected journal file {}", path.display()))?;
                ensure!(
                    path == dir.join(format!("{id}.json")),
                    "invalid event name {}",
                    path.display()
                );
                ids.insert(id);
            }
        }
        Ok(ids)
    }

    pub(super) fn refresh(&mut self) -> Result<Option<AppData>> {
        let ids = self.ids()?;
        if self.seen == ids {
            return Ok(None);
        }
        ensure!(
            self.seen.is_subset(&ids),
            "journal events disappeared; check sync"
        );
        let base: Board = read(&self.root.join("board.json"))?;
        ensure!(
            base.id == self.board && base.version == 1,
            "journal replaced; restart"
        );
        self.replay(base.data, ids).map(Some)
    }

    fn event_path(&self, id: Uuid) -> PathBuf {
        self.root.join("events").join(format!("{id}.json"))
    }

    pub(super) fn append(&mut self, before: &AppData, after: &AppData) -> Result<()> {
        let mut edits = vec![];
        for (id, prev, next) in changes(&before.tasks, &after.tasks, |t| t.id) {
            match (prev, next) {
                (None, Some(t)) => edits.push(Change::Create(t.clone())),
                (Some(old), Some(t)) => {
                    let fields = diff(old, t);
                    if !fields.is_empty() {
                        edits.push(Change::Edit {
                            id,
                            updated_at: t.updated_at,
                            fields,
                        });
                    }
                }
                (_, None) => edits.push(Change::Delete(id)),
            }
        }
        for (id, _, next) in changes(&before.labels, &after.labels, |l| l.id) {
            edits.push(match next {
                Some(l) => Change::Label(l.clone()),
                None => Change::RemoveLabel(id),
            });
        }
        if edits.is_empty() {
            return Ok(());
        }
        let header: Header = read(&self.root.join("board.json"))?;
        ensure!(
            header.version == 1 && header.id == self.board,
            "journal replaced; restart"
        );
        let id = Uuid::new_v4();
        let clock = self
            .clock
            .checked_add(1)
            .context("journal clock exhausted")?;
        write(
            &self.event_path(id),
            &Event {
                board: self.board,
                clock,
                changes: edits,
            },
        )?;
        self.seen.insert(id);
        self.clock = clock;
        Ok(())
    }

    fn replay(&mut self, base: AppData, ids: HashSet<Uuid>) -> Result<AppData> {
        // A higher logical clock follows all events its writer observed. For
        // simultaneous edits use UUID order, never filesystem times or wall clocks.
        let mut events = BTreeMap::new();
        for &id in &ids {
            let event: Event = read(&self.event_path(id))?;
            ensure!(
                event.board == self.board,
                "event {id} belongs to another journal"
            );
            events.insert((event.clock, id), event.changes);
        }
        let mut tasks: BTreeMap<_, _> = base.tasks.into_iter().map(|t| (t.id, t)).collect();
        let mut labels: BTreeMap<_, _> = base.labels.into_iter().map(|l| (l.id, l)).collect();
        let mut clock = 0;
        for ((n, _), edits) in events {
            clock = n;
            for edit in edits {
                match edit {
                    Change::Create(t) => {
                        tasks.insert(t.id, t);
                    }
                    Change::Delete(id) => {
                        tasks.remove(&id);
                    }
                    Change::Edit {
                        id,
                        updated_at,
                        fields,
                    } => {
                        // Updates never upsert. If creation hasn't synced yet,
                        // a subsequent replay will apply it before this edit.
                        if let Some(t) = tasks.get_mut(&id) {
                            for f in fields {
                                f.apply(t);
                            }
                            t.updated_at = updated_at;
                        }
                    }
                    Change::Label(l) => {
                        labels.insert(l.id, l);
                    }
                    Change::RemoveLabel(id) => {
                        labels.remove(&id);
                    }
                }
            }
        }
        // Offline devices can both start timers. Keep only the latest start
        // running; close older intervals deterministically, without writing back.
        let running = tasks
            .values()
            .filter(|t| !t.done)
            .flat_map(|t| {
                t.time_sessions
                    .iter()
                    .filter(|s| s.ended_at.is_none())
                    .map(|s| (s.started_at, t.id))
            })
            .max();
        for task in tasks.values_mut() {
            task.label_ids.retain(|id| labels.contains_key(id));
            if task.done {
                task.pinned = false;
                task.position = None;
            }
            for s in &mut task.time_sessions {
                if s.ended_at.is_none() && running != Some((s.started_at, task.id)) {
                    let end = if task.done {
                        task.done_at
                    } else {
                        running.map(|r| r.0)
                    };
                    s.ended_at = Some(end.unwrap_or(s.started_at).max(s.started_at));
                }
            }
        }
        self.clock = clock;
        self.seen = ids;
        Ok(AppData {
            tasks: tasks.into_values().collect(),
            labels: labels.into_values().collect(),
        })
    }
}
