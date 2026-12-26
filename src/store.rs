mod journal;
mod shared;
pub(crate) use shared::command as shared_command;
#[cfg(test)]
mod tests;

use crate::{
    config::{Config, StorageMode},
    model::{AppData, Label, Task, TaskLane},
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u8,
}
#[derive(Serialize, Deserialize)]
struct Tombstone {
    task_id: Uuid,
    deleted_at: DateTime<Utc>,
}

fn configured(cfg: &Config) -> PathBuf {
    if let Some(path) = cfg.data_dir.as_ref().filter(|p| !p.trim().is_empty()) {
        PathBuf::from(path)
    } else if let Ok(path) = std::env::var("XDG_DATA_HOME") {
        PathBuf::from(path).join("crossoff")
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share/crossoff")
    }
}
fn read<T: for<'a> Deserialize<'a>>(p: &Path) -> Result<T> {
    serde_json::from_str(&fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?)
        .with_context(|| format!("parse {}", p.display()))
}
fn write<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    let d = p.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(d)?;
    let t = d.join(format!(".{}.tmp", Uuid::new_v4()));
    fs::write(&t, serde_json::to_string_pretty(v)?)?;
    fs::rename(t, p)?;
    Ok(())
}
fn backup(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.bak", p.display()))
}

fn load_single(p: &Path) -> Result<AppData> {
    let b = backup(p);
    if p.try_exists()? {
        match read(p) {
            Ok(d) => Ok(d),
            Err(_) if b.try_exists()? => read(&b),
            Err(e) => Err(e),
        }
    } else if b.try_exists()? {
        read(&b)
    } else {
        Ok(AppData::default())
    }
}
fn obj(root: &Path, kind: &str, id: Uuid) -> PathBuf {
    root.join(kind).join(format!("{id}.json"))
}

// A conflict copy must never become a second task with the same identity.
fn all<T: for<'a> Deserialize<'a>>(dir: &Path, id: impl Fn(&T) -> Uuid) -> Result<Vec<T>> {
    let mut values = vec![];
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|s| s == "json") {
                let value = read(&path)?;
                ensure!(
                    path == dir.join(format!("{}.json", id(&value))),
                    "unexpected object or conflict copy: {}; reconcile before opening",
                    path.display()
                );
                values.push(value);
            }
        }
    }
    Ok(values)
}

fn load_objects(root: &Path) -> Result<AppData> {
    ensure!(
        !root.join("board.json").try_exists()?,
        "shared board detected; use crossoff join (or set storage = \"journal\" only for the old prototype)"
    );
    let manifest = root.join("store.json");
    let old = root.join("data.json");
    if manifest.try_exists()? {
        ensure!(
            read::<Manifest>(&manifest)?.version == 1,
            "unsupported object store version"
        );
    } else if old.try_exists()? {
        ensure!(
            !root.join("tasks").try_exists()?
                && !root.join("labels").try_exists()?
                && !root.join("tombstones").try_exists()?,
            "incomplete object store; wait for sync before migration"
        );
        return read(&old);
    }
    let dead: HashSet<Uuid> = all(&root.join("tombstones"), |t: &Tombstone| t.task_id)?
        .into_iter()
        .map(|t| t.task_id)
        .collect();
    let mut tasks = all(&root.join("tasks"), |t: &Task| t.id)?;
    tasks.retain(|t| !dead.contains(&t.id));
    Ok(AppData {
        tasks,
        labels: all(&root.join("labels"), |l: &Label| l.id)?,
    })
}

// Compare only this session's two snapshots. Directory contents are not user intent.
fn changes<'a, T: PartialEq>(
    before: &'a [T],
    after: &'a [T],
    id: impl Fn(&T) -> Uuid,
) -> Vec<(Uuid, Option<&'a T>, Option<&'a T>)> {
    let mut old: HashMap<_, _> = before.iter().map(|v| (id(v), v)).collect();
    let mut result = vec![];
    for value in after {
        let key = id(value);
        let prev = old.remove(&key);
        if prev != Some(value) {
            result.push((key, prev, Some(value)));
        }
    }
    result.extend(old.into_iter().map(|(key, v)| (key, Some(v), None)));
    result
}

fn save_objects(root: &Path, before: &AppData, after: &AppData) -> Result<()> {
    let manifest = root.join("store.json");
    for (id, prev, next) in changes(&before.tasks, &after.tasks, |t| t.id) {
        let path = obj(root, "tasks", id);
        let tomb = obj(root, "tombstones", id);
        if tomb.try_exists()? {
            ensure!(
                next.is_none(),
                "task {id} deleted elsewhere; edit not saved"
            );
            continue;
        }
        let mut disk = path
            .try_exists()?
            .then(|| read::<Task>(&path))
            .transpose()?;
        if let Some(task) = &mut disk {
            if task.done {
                task.lane = TaskLane::Done;
            }
        }
        if disk.as_ref() == next && next.is_some() {
            continue;
        }
        ensure!(
            disk.as_ref() == prev,
            "task {id} changed elsewhere; edit not saved"
        );
        if let Some(task) = next {
            write(&path, task)?;
        } else {
            write(
                &tomb,
                &Tombstone {
                    task_id: id,
                    deleted_at: Utc::now(),
                },
            )?;
            fs::remove_file(path)?;
        }
    }
    for (id, prev, next) in changes(&before.labels, &after.labels, |l| l.id) {
        let path = obj(root, "labels", id);
        let disk = path
            .try_exists()?
            .then(|| read::<Label>(&path))
            .transpose()?;
        if disk.as_ref() == next {
            continue;
        }
        ensure!(
            disk.as_ref() == prev,
            "label {id} changed elsewhere; edit not saved"
        );
        if let Some(label) = next {
            write(&path, label)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    // Publish the manifest last: interrupted migrations must not be mistaken
    // for complete stores on the next launch.
    if !manifest.try_exists()? {
        write(&manifest, &Manifest { version: 1 })?;
    }
    Ok(())
}

enum Backend {
    Single(PathBuf),
    Objects(PathBuf),
    Journal(journal::Journal),
    Shared(Box<shared::Shared>),
    #[cfg(test)]
    Memory,
}

pub struct Store {
    backend: Backend,
    saved: AppData,
}

pub fn init_journal(cfg: &Config, dest: &Path) -> Result<()> {
    let store = Store::load(cfg)?;
    journal::init(dest, &store.saved)?;
    println!("Initialized {} with {} tasks and {} labels. Sync it, then set storage = \"journal\" and data_dir on each device.", dest.display(), store.saved.tasks.len(), store.saved.labels.len());
    Ok(())
}

impl Store {
    #[cfg(test)]
    pub fn memory() -> Self {
        Self {
            backend: Backend::Memory,
            saved: AppData::default(),
        }
    }

    pub fn open(cfg: &Config) -> Result<(Self, AppData)> {
        let store = Self::load(cfg)?;
        let data = store.saved.clone();
        Ok((store, data))
    }

    pub fn open_active(cfg: &Config) -> Result<(Self, AppData)> {
        if let Some(shared) = shared::active()? {
            let saved = shared.initial()?;
            return Ok((
                Self {
                    backend: Backend::Shared(Box::new(shared)),
                    saved: saved.clone(),
                },
                saved,
            ));
        }
        Self::open(cfg)
    }

    pub fn refreshing(&self) -> bool {
        matches!(&self.backend, Backend::Shared(s) if s.refreshing())
    }

    pub fn status(&self) -> Option<String> {
        match &self.backend {
            Backend::Shared(s) => s.status(),
            _ => None,
        }
    }

    fn load(cfg: &Config) -> Result<Self> {
        let path = configured(cfg);
        let is_json = path.extension().is_some_and(|e| e == "json");
        let (backend, mut saved) = match cfg.storage {
            StorageMode::SingleFile => {
                let p = if is_json {
                    path
                } else {
                    path.join("data.json")
                };
                let data = load_single(&p)?;
                (Backend::Single(p), data)
            }
            StorageMode::Objects => {
                if is_json {
                    ensure!(
                        path.try_exists()? || backup(&path).try_exists()?,
                        "legacy file not found; configure single-file to create it"
                    );
                    let data = load_single(&path)?;
                    (Backend::Single(path), data)
                } else {
                    let legacy = path.join("data.json");
                    if !path.join("store.json").try_exists()?
                        && !legacy.try_exists()?
                        && backup(&legacy).try_exists()?
                    {
                        anyhow::bail!("only data.json.bak exists; recover explicitly with migrate --from-backup");
                    }
                    let data = load_objects(&path)?;
                    let backend =
                        if !path.join("store.json").try_exists()? && legacy.try_exists()? {
                            Backend::Single(legacy)
                        } else {
                            Backend::Objects(path)
                        };
                    (backend, data)
                }
            }
            StorageMode::Journal => {
                let (journal, data) = journal::Journal::open(path)?;
                (Backend::Journal(journal), data)
            }
        };
        for task in &mut saved.tasks {
            if task.done {
                task.lane = TaskLane::Done;
            }
        }
        Ok(Self { backend, saved })
    }

    pub fn save(&mut self, data: &AppData) -> Result<()> {
        if data == &self.saved {
            return Ok(());
        }
        match &mut self.backend {
            Backend::Single(path) => shared::save_legacy(path, &self.saved, data)?,
            Backend::Objects(root) => save_objects(root, &self.saved, data)?,
            Backend::Journal(j) => j.append(&self.saved, data)?,
            Backend::Shared(s) => s.save(&self.saved, data)?,
            #[cfg(test)]
            Backend::Memory => (),
        }
        self.saved = data.clone();
        Ok(())
    }

    pub fn refresh(&mut self, data: &AppData) -> Result<Option<AppData>> {
        if *data != self.saved {
            return Ok(None);
        }
        let next = match &mut self.backend {
            Backend::Journal(j) => j.refresh()?,
            Backend::Shared(s) => s.refresh_background()?,
            _ => return Ok(None),
        };
        if let Some(board) = &next {
            self.saved = board.clone();
        }
        Ok(next)
    }

    // Expiration is a view filter in a shared folder. A stale Done task may
    // already be reopened on another device; never publish an automatic delete.
    pub fn expire(&mut self, data: &mut AppData, now: DateTime<Utc>) {
        let visible = |t: &Task| {
            t.done_at
                .is_none_or(|at| now - at < chrono::Duration::days(1))
        };
        data.tasks.retain(visible);
        self.saved.tasks.retain(visible);
    }
}
