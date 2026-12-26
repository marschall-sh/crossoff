use super::{digest, Seed};
use crate::model::{AppData, ChecklistItem, Label, Task, TaskLane, TimeSession};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(super) enum Field {
    Task,
    DeleteTask,
    Title,
    Description,
    Due,
    Lane,
    Priority,
    Link(Uuid),
    Item(Uuid),
    DeleteItem(Uuid),
    Session(Uuid),
    Label,
    DeleteLabel,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Change {
    Task(Task),
    DeleteTask,
    Title(String),
    Description(String),
    Due(Option<NaiveDate>),
    Lane(TaskLane, bool, Option<DateTime<Utc>>),
    Priority(bool, Option<u32>),
    Link(Uuid, bool),
    Item(u32, ChecklistItem),
    DeleteItem(Uuid),
    Session(Uuid, TimeSession),
    Label(Label),
    DeleteLabel,
}

impl Change {
    pub(super) fn field(&self) -> Field {
        match self {
            Self::Task(_) => Field::Task,
            Self::DeleteTask => Field::DeleteTask,
            Self::Title(_) => Field::Title,
            Self::Description(_) => Field::Description,
            Self::Due(_) => Field::Due,
            Self::Lane(..) => Field::Lane,
            Self::Priority(..) => Field::Priority,
            Self::Link(id, _) => Field::Link(*id),
            Self::Item(_, item) => Field::Item(item.id),
            Self::DeleteItem(id) => Field::DeleteItem(*id),
            Self::Session(id, _) => Field::Session(*id),
            Self::Label(_) => Field::Label,
            Self::DeleteLabel => Field::DeleteLabel,
        }
    }

    pub(super) fn validate(&self, id: Uuid) -> Result<()> {
        match self {
            Self::Task(task) => {
                ensure!(task.id == id, "task ID mismatch");
                validate_task(task)?;
                ensure!(
                    task.time_sessions.iter().all(|s| s.id.is_some()),
                    "session ID missing in new task"
                );
            }
            Self::Label(label) => ensure!(label.id == id, "label ID mismatch"),
            Self::Session(key, session) => {
                ensure!(
                    Some(*key) == session.id && !key.is_nil(),
                    "session ID mismatch"
                );
                ensure!(
                    session.ended_at.is_none_or(|t| t >= session.started_at),
                    "invalid session interval"
                );
            }
            Self::Item(_, item) => ensure!(!item.id.is_nil(), "invalid item ID"),
            Self::Lane(lane, done, _) => {
                ensure!(*done == (*lane == TaskLane::Done), "invalid lane status")
            }
            _ => {}
        }
        Ok(())
    }
}

pub(super) type Key = (Uuid, Field);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub id: Uuid,
    pub seq: u64,
    pub seen: BTreeMap<Uuid, u64>,
    pub at: DateTime<Utc>,
    pub change: Change,
}

impl Record {
    pub(super) fn key(&self) -> Key {
        (self.id, self.change.field())
    }
}

pub(super) type Alternatives = BTreeMap<Key, BTreeMap<Uuid, Record>>;

pub(super) fn alternatives(rows: impl IntoIterator<Item = (Uuid, Record)>) -> Result<Alternatives> {
    let mut result = Alternatives::new();
    let mut dots = BTreeSet::new();
    for (writer, r) in rows {
        ensure!(
            dots.insert((writer, r.seq)),
            "duplicate sequence {} for writer {writer}",
            r.seq
        );
        ensure!(
            result
                .entry(r.key())
                .or_default()
                .insert(writer, r)
                .is_none(),
            "duplicate register for writer {writer}"
        );
    }
    for values in result.values_mut() {
        let mut removed = BTreeSet::new();
        for r in values.values() {
            for (w, seq) in &r.seen {
                if values.get(w).is_some_and(|v| v.seq <= *seq) {
                    removed.insert(*w);
                }
            }
        }
        values.retain(|w, _| !removed.contains(w));
        ensure!(!values.is_empty(), "invalid causal cycle");
    }
    Ok(result)
}

pub(super) fn context(
    values: Option<&BTreeMap<Uuid, Record>>,
    writer: Uuid,
) -> BTreeMap<Uuid, u64> {
    let mut seen: BTreeMap<Uuid, u64> = BTreeMap::new();
    for (w, record) in values.into_iter().flatten() {
        for (w, seq) in record.seen.iter().chain(std::iter::once((w, &record.seq))) {
            if *w != writer {
                seen.entry(*w)
                    .and_modify(|n| *n = (*n).max(*seq))
                    .or_insert(*seq);
            }
        }
    }
    seen
}

fn unique(ids: impl IntoIterator<Item = Uuid>, what: &str) -> Result<BTreeSet<Uuid>> {
    let mut set = BTreeSet::new();
    for id in ids {
        ensure!(
            !id.is_nil() && set.insert(id),
            "invalid or duplicate {what} ID: {id}"
        );
    }
    Ok(set)
}

fn validate_task(task: &Task) -> Result<()> {
    unique(task.checklist.iter().map(|i| i.id), "checklist item")?;
    unique(task.label_ids.iter().copied(), "label link")?;
    unique(task.time_sessions.iter().filter_map(|s| s.id), "session")?;
    for s in &task.time_sessions {
        ensure!(
            s.ended_at.is_none_or(|end| end >= s.started_at),
            "invalid timer interval in {}",
            task.id
        );
    }
    Ok(())
}

pub(super) fn typed(data: &Value) -> Result<AppData> {
    let data: AppData = serde_json::from_value(data.clone()).context("invalid board data")?;
    unique(data.tasks.iter().map(|t| t.id), "task")?;
    unique(data.labels.iter().map(|l| l.id), "label")?;
    for task in &data.tasks {
        validate_task(task)?;
    }
    Ok(data)
}

pub(super) fn session_id(task: Uuid, at: DateTime<Utc>, ordinal: usize) -> Uuid {
    // Stable across installations for historical sessions without IDs. These
    // values occupy the version-8 UUID space, distinct from new random IDs.
    let hash = digest(format!("crossoff/session/{task}/{at}/{ordinal}").as_bytes());
    let mut id = *Uuid::parse_str(&hash[..32]).expect("hex UUID").as_bytes();
    id[6] = (id[6] & 15) | 0x80;
    id[8] = (id[8] & 63) | 0x80;
    Uuid::from_bytes(id)
}

fn prepare_task(task: &mut Task) {
    if task.done {
        task.lane = TaskLane::Done;
    }
    let mut ordinals = BTreeMap::new();
    for s in &mut task.time_sessions {
        let ordinal = ordinals.entry(s.started_at).or_insert(0);
        s.id.get_or_insert_with(|| session_id(task.id, s.started_at, *ordinal));
        *ordinal += 1;
    }
}

pub(super) fn tombstones(seed: &Seed) -> Result<BTreeSet<Uuid>> {
    let mut ids = Vec::new();
    for v in &seed.tombstones {
        let t: crate::store::Tombstone =
            serde_json::from_value(v.clone()).context("invalid tombstone")?;
        ids.push(t.task_id);
    }
    unique(ids, "tombstone")
}

pub(super) fn project(seed: &Seed, registers: &Alternatives, view: bool) -> Result<AppData> {
    let base = typed(&seed.data)?;
    let mut tasks: BTreeMap<_, _> = base
        .tasks
        .into_iter()
        .map(|mut t| {
            prepare_task(&mut t);
            (t.id, t)
        })
        .collect();
    let mut labels: BTreeMap<_, _> = base.labels.into_iter().map(|l| (l.id, l)).collect();
    let mut dead_tasks = tombstones(seed)?;
    let mut dead_labels = BTreeSet::new();
    let mut items = BTreeMap::new();
    let mut removed_items = BTreeSet::new();
    for ((id, _), vals) in registers {
        let r = vals.values().next_back().context("missing field version")?;
        match &r.change {
            Change::Task(t) => {
                tasks.entry(*id).or_insert_with(|| t.clone());
            }
            Change::Label(l) => {
                labels.insert(*id, l.clone());
            }
            Change::DeleteTask => {
                dead_tasks.insert(*id);
            }
            Change::DeleteLabel => {
                dead_labels.insert(*id);
            }
            Change::Item(position, item) => {
                items.insert((*id, item.id), (*position, item.clone()));
            }
            Change::DeleteItem(item) => {
                removed_items.insert((*id, *item));
            }
            change => {
                let Some(t) = tasks.get_mut(id) else { continue };
                t.updated_at = t.updated_at.max(r.at);
                match change {
                    Change::Title(s) => t.title.clone_from(s),
                    Change::Description(s) => t.description.clone_from(s),
                    Change::Due(d) => t.due_date = *d,
                    Change::Lane(l, done, at) => {
                        t.lane = *l;
                        t.done = *done;
                        t.done_at = *at;
                    }
                    Change::Priority(pin, pos) => {
                        t.pinned = *pin;
                        t.position = *pos;
                    }
                    Change::Link(l, true) => {
                        if !t.label_ids.contains(l) {
                            t.label_ids.push(*l);
                        }
                    }
                    Change::Link(l, false) => t.label_ids.retain(|other| other != l),
                    Change::Session(sid, session) => {
                        if let Some(s) = t.time_sessions.iter_mut().find(|s| s.id == Some(*sid)) {
                            *s = session.clone();
                        } else {
                            t.time_sessions.push(session.clone());
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    labels.retain(|id, _| !dead_labels.contains(id));
    for (id, task) in &mut tasks {
        let mut list: BTreeMap<_, _> = std::mem::take(&mut task.checklist)
            .into_iter()
            .enumerate()
            .map(|(i, item)| (item.id, (i as u32, item)))
            .collect();
        for ((_, key), item) in items.range((*id, Uuid::nil())..=(*id, Uuid::max())) {
            list.insert(*key, item.clone());
        }
        list.retain(|key, _| !removed_items.contains(&(*id, *key)));
        let mut list: Vec<_> = list.into_values().collect();
        list.sort_by_key(|(pos, item)| (*pos, item.id));
        task.checklist = list.into_iter().map(|(_, i)| i).collect();
        task.label_ids.retain(|l| !dead_labels.contains(l));
        task.time_sessions.sort_by_key(|s| (s.started_at, s.id));
    }
    if view {
        // Treat every later start, even one no longer running, as a cutoff.
        // Otherwise stopping the most recent timer could revive an older one.
        let mut times: Vec<_> = tasks
            .values()
            .flat_map(|t| {
                t.time_sessions
                    .iter()
                    .map(move |s| (s.started_at, t.id, s.id))
            })
            .collect();
        times.sort_unstable();
        for t in tasks.values_mut() {
            for s in &mut t.time_sessions {
                if s.ended_at.is_some() {
                    continue;
                }
                let i = times.partition_point(|entry| *entry <= (s.started_at, t.id, s.id));
                let next = times.get(i).map(|p| p.0);
                let end = if t.done {
                    t.done_at.or(next).or(Some(s.started_at))
                } else {
                    next
                };
                s.ended_at = end.map(|at| at.max(s.started_at));
            }
        }
    }
    tasks.retain(|id, _| !dead_tasks.contains(id));
    Ok(AppData {
        tasks: tasks.into_values().collect(),
        labels: labels.into_values().collect(),
    })
}

pub(super) fn diff(
    before: &AppData,
    after: &AppData,
) -> Result<Vec<(Uuid, DateTime<Utc>, Change)>> {
    use crate::store::changes;
    let mut out = vec![];
    for (id, prev, next) in changes(&before.tasks, &after.tasks, |t| t.id) {
        let Some(n) = next else {
            out.push((id, Utc::now(), Change::DeleteTask));
            continue;
        };
        let mut add = |change| out.push((id, n.updated_at, change));
        let Some(old) = prev else {
            let mut t = n.clone();
            prepare_task(&mut t);
            add(Change::Task(t));
            continue;
        };
        if old.title != n.title {
            add(Change::Title(n.title.clone()));
        }
        if old.description != n.description {
            add(Change::Description(n.description.clone()));
        }
        if old.due_date != n.due_date {
            add(Change::Due(n.due_date));
        }
        if (old.lane, old.done, old.done_at) != (n.lane, n.done, n.done_at) {
            add(Change::Lane(n.lane, n.done, n.done_at));
        }
        if (old.pinned, old.position) != (n.pinned, n.position) {
            add(Change::Priority(n.pinned, n.position));
        }
        for (links, other, assigned) in [
            (&old.label_ids, &n.label_ids, false),
            (&n.label_ids, &old.label_ids, true),
        ] {
            for l in links {
                if !other.contains(l) {
                    add(Change::Link(*l, assigned));
                }
            }
        }
        for item in &old.checklist {
            if !n.checklist.iter().any(|i| i.id == item.id) {
                add(Change::DeleteItem(item.id));
            }
        }
        // Edits to text/status preserve rank. Deleting a row doesn't rewrite
        // later items just because their vector indices have shifted.
        for (i, item) in n.checklist.iter().enumerate() {
            let prior = old.checklist.iter().find(|a| a.id == item.id);
            if prior != Some(item) {
                add(Change::Item(i.try_into()?, item.clone()));
            }
        }
        for s in &n.time_sessions {
            let sid = s.id.context("shared timer missing its ID")?;
            if old.time_sessions.iter().find(|a| a.id == s.id) != Some(s) {
                add(Change::Session(sid, s.clone()));
            }
        }
    }
    for (id, _, next) in changes(&before.labels, &after.labels, |l| l.id) {
        out.push((
            id,
            Utc::now(),
            next.map(|l| Change::Label(l.clone()))
                .unwrap_or(Change::DeleteLabel),
        ));
    }
    Ok(out)
}

pub(super) fn conflicts(
    registers: &Alternatives,
) -> impl Iterator<Item = (&Key, &BTreeMap<Uuid, Record>)> {
    registers.iter().filter(|((id, field), versions)| {
        let first = &versions.first_key_value().expect("nonempty").1.change;
        let different = versions.values().any(|r| r.change != *first);
        let removed = match field {
            Field::Label => registers.contains_key(&(*id, Field::DeleteLabel)),
            Field::Item(item) => {
                registers.contains_key(&(*id, Field::DeleteItem(*item)))
                    || registers.contains_key(&(*id, Field::DeleteTask))
            }
            _ => registers.contains_key(&(*id, Field::DeleteTask)),
        };
        different && !removed
    })
}
