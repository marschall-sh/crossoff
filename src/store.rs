use crate::{
    config::{self, StorageMode},
    model::{AppData, Label, Task},
};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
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

fn configured() -> PathBuf {
    let cfg = config::load();
    if let Some(path) = cfg.data_dir.filter(|p| !p.trim().is_empty()) {
        PathBuf::from(path)
    } else if let Ok(path) = std::env::var("XDG_DATA_HOME") {
        PathBuf::from(path).join("crossoff")
    } else {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share/crossoff")
    }
}
fn legacy_path() -> PathBuf {
    let p = configured();
    if p.extension().and_then(|e| e.to_str()) == Some("json") {
        p
    } else {
        p.join("data.json")
    }
}
fn root() -> Result<PathBuf> {
    let p = configured();
    if p.extension().and_then(|e| e.to_str()) == Some("json") {
        bail!("storage = \"objects\" requires data_dir to be a directory")
    }
    Ok(p)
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

fn load_single() -> Result<AppData> {
    let p = legacy_path();
    let b = backup(&p);
    if p.exists() {
        match read(&p) {
            Ok(d) => Ok(d),
            Err(_) if b.exists() => read(&b),
            Err(e) => Err(e),
        }
    } else if b.exists() {
        read(&b)
    } else {
        Ok(AppData::default())
    }
}
fn save_single(d: &AppData) -> Result<()> {
    let p = legacy_path();
    if p.exists() {
        fs::copy(&p, backup(&p))?;
    }
    write(&p, d)
}
fn obj(root: &Path, kind: &str, id: Uuid) -> PathBuf {
    root.join(kind).join(format!("{id}.json"))
}
fn all<T: for<'a> Deserialize<'a>>(dir: &Path) -> Result<Vec<T>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|p| read(&p))
        .collect()
}
fn changed<T: Serialize + for<'a> Deserialize<'a>>(p: &Path, v: &T) -> Result<()> {
    if p.exists() && serde_json::to_vec(&read::<T>(p)?)? == serde_json::to_vec(v)? {
        Ok(())
    } else {
        write(p, v)
    }
}

fn save_objects(r: &Path, d: &AppData, removed: bool) -> Result<()> {
    write(&r.join("store.json"), &Manifest { version: 1 })?;
    for t in &d.tasks {
        changed(&obj(r, "tasks", t.id), t)?;
    }
    for l in &d.labels {
        changed(&obj(r, "labels", l.id), l)?;
    }
    if removed {
        let keep: HashSet<Uuid> = d.tasks.iter().map(|t| t.id).collect();
        let dir = r.join("tasks");
        if dir.exists() {
            for p in fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())) {
                let Some(s) = p.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let Ok(id) = Uuid::parse_str(s) else { continue };
                if !keep.contains(&id) {
                    write(
                        &obj(r, "tombstones", id),
                        &Tombstone {
                            task_id: id,
                            deleted_at: Utc::now(),
                        },
                    )?;
                    fs::remove_file(p)?;
                }
            }
        }
    }
    let dir = r.join("tombstones");
    if dir.exists() {
        let cutoff = Utc::now() - Duration::days(7);
        for p in fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())) {
            if read::<Tombstone>(&p)
                .map(|t| t.deleted_at < cutoff)
                .unwrap_or(false)
            {
                fs::remove_file(p)?;
            }
        }
    }
    Ok(())
}
fn load_objects(r: &Path) -> Result<AppData> {
    if !r.join("store.json").exists() {
        let old = r.join("data.json");
        if old.exists() {
            let d: AppData = read(&old)?;
            save_objects(r, &d, false)?;
            fs::copy(&old, r.join("data.json.migrated-backup"))?;
            return Ok(d);
        }
        write(&r.join("store.json"), &Manifest { version: 1 })?;
    }
    let dead: HashSet<Uuid> = all::<Tombstone>(&r.join("tombstones"))?
        .into_iter()
        .map(|t| t.task_id)
        .collect();
    let mut tasks: Vec<Task> = all(&r.join("tasks"))?;
    tasks.retain(|t| !dead.contains(&t.id));
    Ok(AppData {
        tasks,
        labels: all::<Label>(&r.join("labels"))?,
    })
}
pub fn load() -> Result<AppData> {
    match config::load().storage {
        StorageMode::SingleFile => load_single(),
        StorageMode::Objects => load_objects(&root()?),
    }
}
pub fn save(d: &AppData) -> Result<()> {
    match config::load().storage {
        StorageMode::SingleFile => save_single(d),
        StorageMode::Objects => save_objects(&root()?, d, true),
    }
}
