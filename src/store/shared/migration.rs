use super::{
    atomic, bytes, destination, digest,
    disk::{self, Local, Profile, ScanCache, Shared},
    existing, exists, json,
    merge::{self, Change},
    new_dir, private_dir, read, safe_dir, separate, state_dir, strict, sync_dir, Predecessor, Seed,
    VERSION,
};
use crate::{
    config::{self, Config, StorageMode},
    model::AppData,
    store,
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json as value, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
struct Source {
    root: PathBuf,
    format: &'static str,
    files: BTreeMap<String, Vec<u8>>,
    data: Value,
    tombstones: Vec<Value>,
}

impl Source {
    fn fingerprint(&self) -> Result<String> {
        // Native object records are already sorted by canonical filename;
        // preserve order in single-file boards (including within checklists).
        Ok(digest(&serde_json::to_vec(&(
            &self.data,
            &self.tombstones,
        ))?))
    }
    fn manifest(&self) -> Result<Backup> {
        Ok(Backup {
            version: VERSION,
            root: self.root.clone(),
            source: self.fingerprint()?,
            format: self.format.into(),
            files: self
                .files
                .iter()
                .map(|(name, data)| (name.clone(), digest(data)))
                .collect(),
        })
    }
    fn describe(&self) -> Result<()> {
        let d = merge::typed(&self.data)?;
        println!("{}: {}\n{} tasks, {} labels, {} timer sessions, {} legacy projects, {} tombstones\nSource fingerprint: {}",
          self.format, self.root.display(),d.tasks.len(),d.labels.len(),d.tasks.iter().map(|t|t.time_sessions.len()).sum::<usize>(),
          self.data.get("projects").and_then(Value::as_array).map_or(0,Vec::len),self.tombstones.len(),self.fingerprint()?);
        println!(
            "{} source bytes to back up; a local scan cannot verify ownCloud catch-up.",
            self.files.values().map(Vec::len).sum::<usize>()
        );
        Ok(())
    }
}

fn optional(files: &mut BTreeMap<String, Vec<u8>>, root: &Path, name: &str) -> Result<()> {
    let p = root.join(name);
    if exists(&p)? {
        files.insert(name.into(), bytes(&p)?);
    }
    Ok(())
}

fn records(
    files: &mut BTreeMap<String, Vec<u8>>,
    root: &Path,
    dir: &str,
    id: &str,
) -> Result<Vec<Value>> {
    let path = root.join(dir);
    if !exists(&path)? {
        return Ok(vec![]);
    }
    safe_dir(&path)?;
    let mut list = BTreeMap::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        let filename = item.file_name();
        let filename = filename
            .to_str()
            .context("invalid filename in object directory")?;
        if filename == ".DS_Store" {
            continue;
        }
        let raw = bytes(&item.path())?;
        let value: Value =
            strict(&raw).with_context(|| format!("parse {}", item.path().display()))?;
        let uuid: Uuid =
            serde_json::from_value(value.get(id).cloned().context("object ID missing")?)?;
        ensure!(
            filename == format!("{uuid}.json"),
            "conflict copy or unexpected name: {}",
            item.path().display()
        );
        files.insert(format!("{dir}/{filename}"), raw);
        ensure!(list.insert(uuid, value).is_none(), "duplicate object UUID");
    }
    Ok(list.into_values().collect())
}

fn inspect(cfg: &Config, allow_backup: bool, missing_ok: bool) -> Result<Source> {
    let configured = store::configured(cfg);
    let direct = configured.extension().is_some_and(|ext| ext == "json");
    ensure!(
        cfg.storage != StorageMode::Journal,
        "experimental journal must be exported separately; this command will not convert it"
    );
    let parent = if direct {
        configured
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        &configured
    };
    if missing_ok && !exists(parent)? {
        return Ok(Source {
            root: std::path::absolute(&configured)?,
            format: "no prior board",
            files: BTreeMap::new(),
            data: value!({"tasks":[],"labels":[]}),
            tombstones: vec![],
        });
    }
    let root = existing(parent)?;
    safe_dir(&root)?;
    let file = if direct {
        configured
            .file_name()
            .and_then(|p| p.to_str())
            .context("invalid data filename")?
    } else {
        "data.json"
    };
    let is_objects =
        !direct && cfg.storage == StorageMode::Objects && exists(&root.join("store.json"))?;
    if !direct {
        ensure!(
            !exists(&root.join("board.json"))?
                && !exists(&root.join("writers"))?
                && !exists(&root.join("events"))?,
            "source is already a shared board or journal; refusing to guess"
        );
        if !is_objects {
            for dir in ["tasks", "labels", "tombstones"] {
                ensure!(
                    !exists(&root.join(dir))?,
                    "ambiguous or incomplete object store: {dir}"
                );
            }
            ensure!(
                !exists(&root.join("store.json"))?,
                "single-file config points to an object store; select the source explicitly"
            );
        }
    }
    let bak = format!("{file}.bak");
    let historical = format!("{file}.migrated-backup");
    for entry in fs::read_dir(&root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if [file, &bak, &historical, "store.json"].contains(&name.as_ref()) {
            continue;
        }
        let problem = if direct {
            let stem = file.strip_suffix(".json").unwrap_or(file);
            name.starts_with(stem)
                && (name.ends_with(".json") || name.ends_with(".tmp") || name.contains("conflict"))
        } else {
            name.ends_with(".json") || name.contains("conflicted copy") || name == "data.json.tmp"
        };
        ensure!(
            !problem,
            "unexpected source file {}; reconcile before migration",
            root.join(name.as_ref()).display()
        );
    }
    let mut files = BTreeMap::new();
    for name in [file, &bak, &historical] {
        optional(&mut files, &root, name)?;
    }
    let (format, data, tombstones) = if is_objects {
        ensure!(
            !allow_backup,
            "--from-backup is only for single-file recovery"
        );
        optional(&mut files, &root, "store.json")?;
        let manifest: store::Manifest = strict(
            files
                .get("store.json")
                .context("object manifest disappeared")?,
        )?;
        ensure!(manifest.version == 1, "unsupported object store version");
        let tasks = records(&mut files, &root, "tasks", "id")?;
        let labels = records(&mut files, &root, "labels", "id")?;
        let dead = records(&mut files, &root, "tombstones", "task_id")?;
        ("objects v1", value!({"tasks":tasks,"labels":labels}), dead)
    } else {
        let chosen = if allow_backup { &bak } else { file };
        match files.get(chosen) {
            Some(raw) => (if allow_backup { "single-file backup" } else { "single-file" },strict(raw).with_context(|| format!("invalid {chosen}; select a known-good backup explicitly"))?,vec![]),
            None if files.is_empty() && missing_ok && !allow_backup => ("no prior board",value!({"tasks":[],"labels":[]}),vec![]),
            None => bail!("source {chosen} missing; wait for sync, or use --from-backup for a known-good single-file backup"),
        }
    };
    let source = Source {
        root: if direct { root.join(file) } else { root },
        format,
        files,
        data,
        tombstones,
    };
    validate(&source.data, &source.tombstones)?;
    Ok(source)
}

fn validate(data: &Value, dead: &[Value]) -> Result<()> {
    let app = merge::typed(data)?;
    let label_ids: BTreeSet<_> = app.labels.iter().map(|l| l.id).collect();
    let mut project_ids = BTreeSet::new();
    if let Some(projects) = data.get("projects") {
        for p in projects.as_array().context("invalid projects array")? {
            let id: Uuid =
                serde_json::from_value(p.get("id").cloned().context("project ID missing")?)?;
            ensure!(
                !id.is_nil() && project_ids.insert(id),
                "invalid or duplicate project ID"
            );
            if let Some(at) = p.get("created_at") {
                let _: chrono::DateTime<chrono::Utc> = serde_json::from_value(at.clone())?;
            }
        }
    }
    for (raw, task) in data["tasks"]
        .as_array()
        .context("invalid tasks array")?
        .iter()
        .zip(&app.tasks)
    {
        ensure!(
            task.label_ids.iter().all(|id| label_ids.contains(id)),
            "task {} refers to a missing label; reconcile source before migrating",
            task.id
        );
        if let Some(id) = raw.get("project_id").filter(|v| !v.is_null()) {
            let id: Uuid = serde_json::from_value(id.clone())?;
            ensure!(
                data.get("projects").is_none() || project_ids.contains(&id),
                "task {} refers to a missing project",
                task.id
            );
        }
    }
    let mut ids = BTreeSet::new();
    for t in dead {
        let t: store::Tombstone = serde_json::from_value(t.clone())?;
        ensure!(
            !t.task_id.is_nil() && ids.insert(t.task_id),
            "invalid or duplicate tombstone"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Backup {
    version: u8,
    root: PathBuf,
    source: String,
    format: String,
    files: BTreeMap<String, String>,
}

fn verify_backup(path: &Path) -> Result<Backup> {
    safe_dir(path)?;
    let b: Backup = read(&path.join("inventory.json"))?;
    ensure!(b.version == VERSION, "unsupported backup version");
    let payload = path.join("files");
    safe_dir(&payload)?;
    for (name, expected) in &b.files {
        ensure!(
            Path::new(name)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "invalid backup inventory path"
        );
        if let Some(dir) = Path::new(name)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            safe_dir(&payload.join(dir))?;
        }
        ensure!(
            digest(&bytes(&payload.join(name))?) == *expected,
            "backup does not verify: {name}"
        );
    }
    Ok(b)
}

fn backup(state: &Path, src: &Source, config: Option<&[u8]>) -> Result<PathBuf> {
    let parent = state.join("backups");
    private_dir(&parent)?;
    sync_dir(state)?;
    let path = parent.join(Uuid::new_v4().to_string());
    new_dir(&path)?;
    let mut inventory = src.manifest()?;
    let payload = path.join("files");
    new_dir(&payload)?;
    for (name, raw) in &src.files {
        let file = payload.join(name);
        let d = file.parent().unwrap();
        if d != payload && !exists(d)? {
            new_dir(d)?;
        }
        atomic(&file, raw, true)?;
    }
    if let Some(raw) = config {
        atomic(&payload.join("config.toml"), raw, true)?;
        inventory.files.insert("config.toml".into(), digest(raw));
    }
    json(&path.join("inventory.json"), &inventory, true)?;
    ensure!(
        verify_backup(&path)? == inventory,
        "backup inventory differs after writing"
    );
    Ok(path)
}

fn load_config() -> Result<(Config, Option<Vec<u8>>)> {
    let path = config::config_dir().join("config.toml");
    if !exists(&path)? {
        return Ok((Config::default(), None));
    }
    let raw = bytes(&path)?;
    let c = toml::from_str(std::str::from_utf8(&raw)?).context("invalid legacy config.toml")?;
    Ok((c, Some(raw)))
}

fn publish_seed(path: &Path, seed: &Seed) -> Result<String> {
    let encoded = serde_json::to_vec(seed)?;
    let roundtrip: Seed = strict(&encoded)?;
    ensure!(
        roundtrip == *seed,
        "seed round trip did not preserve source fields"
    );
    validate(&roundtrip.data, &roundtrip.tombstones)?;
    merge::project(&roundtrip, &Default::default(), false)?;
    new_dir(path)?;
    atomic(&path.join("board.json"), &encoded, true)?;
    let (found, hash) = Seed::load(path)?;
    ensure!(
        found == *seed && hash == digest(&encoded),
        "published seed did not verify"
    );
    Ok(hash)
}

fn activate(
    state: &Path,
    path: PathBuf,
    seed: &Seed,
    seed_digest: String,
    backup: PathBuf,
    source: String,
    replace: bool,
) -> Result<Profile> {
    let p = Profile {
        version: VERSION,
        root: path,
        board: seed.id,
        seed_digest,
        writer: Uuid::new_v4(),
        backup,
        source,
    };
    let empty = Local::blank(p.board, p.writer);
    let (local, issues) = disk::scan(&p.root, &empty, &mut ScanCache::default())?;
    ensure!(
        issues.is_empty(),
        "shared board needs attention: {}",
        issues.join("; ")
    );
    merge::project(seed, &local.registers()?, false)?;
    verify_backup(&p.backup)?;
    let raw = Seed::raw(&p.root)?;
    ensure!(
        digest(&raw) == p.seed_digest && strict::<Seed>(&raw)? == *seed,
        "new board changed before activation"
    );
    atomic(&disk::cached_seed_path(state, &p), &raw, true)?;
    json(&disk::local_path(state, &p), &local, true)?;
    json(&disk::profile_path(state), &p, !replace)?;
    Ok(p)
}

fn path_checks(src: &Source, state: &Path, dest: &Path) -> Result<()> {
    separate(&src.root, dest)?;
    separate(state, dest)?;
    separate(&src.root, state)?;
    Ok(())
}

fn migrate(dest: Option<&Path>, dry: bool, from_backup: bool) -> Result<()> {
    let (config, raw) = load_config()?;
    let src = inspect(&config, from_backup, false)?;
    src.describe()?;
    let path = dest.map(destination).transpose()?;
    let state = state_dir()?;
    if let Some(p) = &path {
        path_checks(&src, &state, p)?;
        ensure!(
            !exists(p)?,
            "destination already exists; use join after verifying it"
        );
    }
    if dry {
        println!("Dry run: no files written.");
        return Ok(());
    }
    let path = path.context("usage: crossoff migrate NEW_DIRECTORY [--from-backup]")?;
    let _guard = disk::lock(&state)?;
    ensure!(
        disk::active_at(&state)?.is_none(),
        "a shared board is already active; use doctor"
    );
    let state = existing(&state)?;
    path_checks(&src, &state, &path)?;
    let copy = backup(&state, &src, raw.as_deref())?;
    ensure!(
        inspect(&config, from_backup, false)? == src && load_config()?.1 == raw,
        "source changed during backup; no board activated"
    );
    let source = src.fingerprint()?;
    let seed = Seed {
        version: VERSION,
        id: Uuid::new_v4(),
        source: source.clone(),
        data: src.data.clone(),
        tombstones: src.tombstones.clone(),
        predecessor: None,
    };
    let hash = publish_seed(&path, &seed)?;
    ensure!(
        inspect(&config, from_backup, false)? == src && load_config()?.1 == raw,
        "source changed before activation; new board is inactive"
    );
    let p = activate(&state, path, &seed, hash, copy, source, false)?;
    println!("Activated {} at {}\nVerified backup: {}\nFinish syncing, then run `crossoff join PATH` on the second device.",p.board,p.root.display(),p.backup.display());
    Ok(())
}

fn join(path: &Path, accept_different: bool, replace: bool) -> Result<()> {
    let root = existing(path)?;
    let (seed, hash) = Seed::load(&root)?;
    validate(&seed.data, &seed.tombstones)?;
    let state = state_dir()?;
    if let Some(p) = disk::active_at(&state)? {
        let _guard = disk::lock(&state)?;
        ensure!(
            disk::active_at(&state)?.as_ref() == Some(&p),
            "active profile changed; retry"
        );
        if p.root == root && p.board == seed.id && p.seed_digest == hash {
            disk::local(&state, &p)?;
            println!("Already joined {}", p.board);
            return Ok(());
        }
        ensure!(
            replace,
            "another shared board is active; use join PATH --replace only for a verified rollover"
        );
        let predecessor = seed
            .predecessor
            .as_ref()
            .context("destination is not a rollover")?;
        ensure!(
            predecessor.board == p.board && seed.source == disk::seed(&p)?.source,
            "rollover is not from this board"
        );
        let state = existing(&state)?;
        separate(&state, &root)?;
        separate(&p.root, &root)?;
        let b = verify_backup(&p.backup)?;
        separate(&b.root, &root)?;
        let v = view(&state)?;
        ensure!(v.issues.is_empty() && v.local.pending_count() == 0 && v.local.inventory()? == predecessor.inventory,
            "old board differs from the rollover checkpoint; finish syncing, or preserve and reconcile your late edits");
        let archive_root = state.join("rollovers");
        private_dir(&archive_root)?;
        let archive = archive_root.join(Uuid::new_v4().to_string());
        write_export(&v, &archive, true)?;
        let latest = view(&state)?;
        ensure!(
            latest.local == v.local && latest.issues.is_empty(),
            "old board changed; retry after sync"
        );
        let new = activate(&state, root, &seed, hash, p.backup, p.source, true)?;
        println!(
            "Joined rollover {}. Archived previous state: {}",
            new.board,
            archive.display()
        );
        return Ok(());
    }
    ensure!(!replace, "--replace requires an active predecessor board");
    let (config, raw) = load_config()?;
    let src = inspect(&config, false, true)?;
    let source = src.fingerprint()?;
    ensure!(src.format == "no prior board" || source == seed.source || accept_different,
        "local board differs from the migration source; finish sync and compare. Use --accept-different only to keep a backup and leave that board separate (does not merge)");
    path_checks(&src, &state, &root)?;
    let _guard = disk::lock(&state)?;
    ensure!(
        disk::active_at(&state)?.is_none(),
        "active profile changed; retry"
    );
    let state = existing(&state)?;
    path_checks(&src, &state, &root)?;
    let copy = backup(&state, &src, raw.as_deref())?;
    ensure!(
        inspect(&config, false, true)? == src && load_config()?.1 == raw,
        "source changed during join; no board activated"
    );
    let p = activate(&state, root, &seed, hash, copy, source, false)?;
    println!(
        "Joined {} with separate writer {}\nVerified backup: {}",
        p.board,
        p.writer,
        p.backup.display()
    );
    Ok(())
}

// Overlay the current known fields on the original JSON by ID. Nested
// checklist/session extension fields survive, as does top-level metadata.
pub(in crate::store) fn save_legacy(path: &Path, before: &AppData, after: &AppData) -> Result<()> {
    let path = std::path::absolute(path)?;
    let parent = path.parent().context("missing legacy data parent")?;
    fs::create_dir_all(parent)?;
    let backup = store::backup(&path);
    let known = if exists(&path)? {
        Some(bytes(&path)?)
    } else {
        ensure!(
            !exists(&backup)?,
            "only a legacy backup exists; use migrate --from-backup"
        );
        None
    };
    let base: Value = match &known {
        Some(raw) => {
            strict(raw).context("legacy file is invalid; refusing to replace it or its backup")?
        }
        None => value!({"tasks":[],"labels":[]}),
    };
    let mut disk = merge::typed(&base)?;
    for task in &mut disk.tasks {
        if task.done {
            task.lane = crate::model::TaskLane::Done;
        }
    }
    fn patch<T: Clone + PartialEq>(
        current: &mut Vec<T>,
        before: &[T],
        after: &[T],
        id: impl Fn(&T) -> Uuid + Copy,
    ) -> Result<()> {
        for (key, old, new) in store::changes(before, after, id) {
            let at = current.iter().position(|v| id(v) == key);
            let existing = at.map(|i| &current[i]);
            if existing == new {
                continue;
            }
            ensure!(
                existing == old,
                "legacy item {key} changed on disk; not saved"
            );
            match (at, new) {
                (Some(i), Some(v)) => current[i] = v.clone(),
                (None, Some(v)) => current.push(v.clone()),
                (Some(i), None) => {
                    current.remove(i);
                }
                (None, None) => (),
            }
        }
        Ok(())
    }
    patch(&mut disk.tasks, &before.tasks, &after.tasks, |t| t.id)?;
    patch(&mut disk.labels, &before.labels, &after.labels, |l| l.id)?;
    let output = export_data(&base, disk)?;
    let unchanged = || -> Result<bool> {
        match &known {
            Some(data) => Ok(bytes(&path)? == *data),
            None => Ok(!exists(&path)?),
        }
    };
    ensure!(unchanged()?, "legacy file changed during save; not saved");
    if let Some(raw) = &known {
        atomic(&backup, raw, false)?;
    }
    ensure!(unchanged()?, "legacy file changed during save; not saved");
    json(&path, &output, known.is_none())
}

fn export_data(base: &Value, app: AppData) -> Result<Value> {
    fn overlay(raw: &Value, update: Value) -> Value {
        let mut raw = raw.as_object().cloned().unwrap_or_default();
        if let Value::Object(new) = update {
            raw.extend(new);
        }
        Value::Object(raw)
    }
    fn by_id(slice: &Value, id: Uuid) -> &Value {
        slice
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|r| r["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(id))
            })
            .unwrap_or(&Value::Null)
    }
    let mut tasks = vec![];
    for mut task in app.tasks {
        let raw = by_id(&base["tasks"], task.id);
        let items: Vec<_> = task
            .checklist
            .iter()
            .map(|item| {
                Ok(overlay(
                    by_id(&raw["checklist"], item.id),
                    serde_json::to_value(item)?,
                ))
            })
            .collect::<Result<_>>()?;
        let mut seen = BTreeMap::<_, usize>::new();
        let mut sessions = vec![];
        for session in &task.time_sessions {
            let raw_s = session
                .id
                .map(|id| by_id(&raw["time_sessions"], id))
                .unwrap_or(&Value::Null);
            let number = seen.entry(session.started_at).or_default();
            let older = raw["time_sessions"].as_array().and_then(|list| {
                let mut same_start = list.iter().filter(|s| {
                    s.get("started_at")
                        .and_then(Value::as_str)
                        .and_then(|x| x.parse::<chrono::DateTime<chrono::Utc>>().ok())
                        == Some(session.started_at)
                });
                if let Some(id) = session.id {
                    same_start.enumerate().find_map(|(ordinal, s)| {
                        (s.get("id").is_none()
                            && merge::session_id(task.id, session.started_at, ordinal) == id)
                            .then_some(s)
                    })
                } else {
                    same_start.nth(*number)
                }
            });
            *number += 1;
            sessions.push(overlay(
                if raw_s.is_null() {
                    older.unwrap_or(&Value::Null)
                } else {
                    raw_s
                },
                serde_json::to_value(session)?,
            ));
        }
        task.checklist.clear();
        task.time_sessions.clear();
        let mut task = overlay(raw, serde_json::to_value(task)?);
        task["checklist"] = Value::Array(items);
        task["time_sessions"] = Value::Array(sessions);
        tasks.push(task);
    }
    let labels: Vec<_> = app
        .labels
        .into_iter()
        .map(|l| {
            Ok(overlay(
                by_id(&base["labels"], l.id),
                serde_json::to_value(l)?,
            ))
        })
        .collect::<Result<_>>()?;
    Ok(overlay(base, value!({"tasks":tasks,"labels":labels})))
}

struct View {
    profile: Profile,
    seed: Seed,
    local: Local,
    issues: Vec<String>,
}

fn view(state: &Path) -> Result<View> {
    let profile = disk::active_at(state)?.context("no active shared board")?;
    let seed = disk::cached_seed(state, &profile)?;
    let local = disk::local(state, &profile)?;
    let (local, issues) = match disk::verify_seed(&profile) {
        Ok(()) => disk::scan(&profile.root, &local, &mut ScanCache::default())?,
        Err(e) => (local, vec![format!("{e:#}")]),
    };
    Ok(View {
        profile,
        seed,
        local,
        issues,
    })
}

fn write_export(view: &View, dest: &Path, private_archive: bool) -> Result<()> {
    separate(dest, &view.profile.root)?;
    if !private_archive {
        separate(dest, &existing(&state_dir()?)?)?;
    }
    separate(dest, &verify_backup(&view.profile.backup)?.root)?;
    ensure!(
        view.issues.is_empty(),
        "cannot export a questionable view; run crossoff doctor"
    );
    let regs = view.local.registers()?;
    ensure!(
        merge::conflicts(&regs).next().is_none(),
        "resolve alternatives before exporting to a single-file board"
    );
    let app = merge::project(&view.seed, &regs, true)?;
    let projected = export_data(&view.seed.data, app.clone())?;
    ensure!(merge::typed(&projected)? == app, "export lost board values");
    new_dir(dest)?;
    // Recovery metadata is outside the legacy directory so it cannot be
    // misinterpreted as legacy source data on a later migration.
    let legacy = dest.join("legacy");
    new_dir(&legacy)?;
    json(&legacy.join("data.json"), &projected, true)?;
    json(&dest.join("starting-board.json"), &view.seed, true)?;
    json(&dest.join("replica.json"), &view.local, true)?;
    let check: Value = read(&legacy.join("data.json"))?;
    ensure!(check == projected, "export did not verify");
    println!(
        "Exported current board to {} (originals untouched)",
        legacy.join("data.json").display()
    );
    Ok(())
}

fn recover(state: &Path, dest: &Path) -> Result<()> {
    let _guard = disk::lock(state)?;
    let p = disk::active_at(state)?.context("no active shared board")?;
    separate(&p.root, dest)?;
    separate(&existing(state)?, dest)?;
    if let Ok(backup) = verify_backup(&p.backup) {
        separate(&backup.root, dest)?;
    }
    if let Ok((cfg, _)) = load_config() {
        let path = store::configured(&cfg);
        let source = if path.try_exists()? {
            existing(&path)?
        } else {
            std::path::absolute(path)?
        };
        separate(&source, dest)?;
    }
    let seed = disk::cached_seed(state, &p)?;
    let local = disk::local(state, &p)?;
    // Recovery prefers the last validated local copy. Don't ingest untrusted
    // replacements in order to make a local backup of pending edits.
    new_dir(dest)?;
    json(&dest.join("starting-board.json"), &seed, true)?;
    json(&dest.join("replica.json"), &local, true)?;
    let regs = local.registers()?;
    if merge::conflicts(&regs).next().is_none() {
        let projected = export_data(&seed.data, merge::project(&seed, &regs, true)?)?;
        let legacy = dest.join("legacy");
        new_dir(&legacy)?;
        json(&legacy.join("data.json"), &projected, true)?;
    }
    println!("Preserved last known local board, including pending edits, at {}. No shared or legacy files modified.",dest.display());
    Ok(())
}

fn rollback(state: &Path, dest: Option<&Path>) -> Result<()> {
    let _guard = disk::lock(state)?;
    let v = view(state)?;
    let b = verify_backup(&v.profile.backup)?;
    let (cfg, raw) = load_config()?;
    let src = inspect(&cfg, b.format == "single-file backup", true)?;
    let mut current = src.manifest()?;
    if let Some(raw) = &raw {
        current.files.insert("config.toml".into(), digest(raw));
    }
    ensure!(current == b,"legacy source changed or moved; no profile switched. Export and review with `crossoff doctor`");
    ensure!(
        v.issues.is_empty() && v.local.pending_count() == 0,
        "cannot roll back while storage needs attention"
    );
    if let Some(dest) = dest {
        write_export(&v, &destination(dest)?, false)?;
    } else {
        ensure!(
            v.local.count().0 == 0,
            "shared board has changes; use rollback --export NEW_DIRECTORY to preserve them"
        );
    }
    let path = disk::profile_path(state);
    let archived = state.join(format!(
        "inactive-{}-{}.json",
        v.profile.board,
        Uuid::new_v4()
    ));
    fs::rename(path, &archived)?;
    sync_dir(state)?;
    println!(
        "Shared profile deactivated; original config and data untouched. Archived profile: {}",
        archived.display()
    );
    Ok(())
}

fn doctor(state: &Path) -> Result<()> {
    let Some(p) = disk::active_at(state)? else {
        println!("No active shared board.");
        return Ok(());
    };
    println!(
        "Board: {}\nWriter: {}\nFolder: {}\nBackup: {}",
        p.board,
        p.writer,
        p.root.display(),
        p.backup.display()
    );
    match verify_backup(&p.backup) {
        Ok(b) => {
            println!("Backup: verified");
            let compared = load_config().and_then(|(cfg, raw)| {
                let mut m = inspect(&cfg, b.format == "single-file backup", true)?.manifest()?;
                if let Some(raw) = raw {
                    m.files.insert("config.toml".into(), digest(&raw));
                }
                Ok(m == b)
            });
            match compared {
                Ok(true) => println!("Legacy source: unchanged"),
                Ok(false) => println!("Legacy source: drift detected; compare before rollback"),
                Err(e) => println!("Legacy source: cannot verify ({e:#})"),
            }
        }
        Err(e) => println!("Backup: needs attention ({e:#})"),
    }
    let local = disk::local(state, &p)?;
    println!("Pending local slots: {}", local.pending_count());
    let v = view(state)?;
    let (slots, writers) = v.local.count();
    println!(
        "Accepted/available slots: {slots} across {writers} writers\nUnresolved fields: {}",
        merge::conflicts(&v.local.registers()?).count()
    );
    for e in &v.issues {
        println!("Attention: {e}");
    }
    println!("This check does not verify remote sync completeness.");
    ensure!(v.issues.is_empty(), "shared folder needs attention");
    Ok(())
}

fn rollover(state: &Path, dest: &Path) -> Result<()> {
    let _guard = disk::lock(state)?;
    let v = view(state)?;
    let dest = destination(dest)?;
    let state = existing(state)?;
    ensure!(
        v.local.pending_count() == 0 && v.issues.is_empty(),
        "board needs attention; run doctor"
    );
    let b = verify_backup(&v.profile.backup)?;
    path_checks(
        &Source {
            root: b.root,
            format: "",
            files: BTreeMap::new(),
            data: Value::Null,
            tombstones: vec![],
        },
        &state,
        &dest,
    )?;
    separate(&v.profile.root, &dest)?;
    ensure!(!exists(&dest)?, "rollover destination already exists");
    let archive_root = state.join("rollovers");
    private_dir(&archive_root)?;
    let archive = archive_root.join(Uuid::new_v4().to_string());
    write_export(&v, &archive, true)?;
    let regs = v.local.registers()?;
    let mut tombstones = v.seed.tombstones.clone();
    let old = merge::tombstones(&v.seed)?;
    for ((id, _), versions) in &regs {
        if let Some(r) = versions.values().next_back() {
            if r.change == Change::DeleteTask && !old.contains(id) {
                tombstones.push(value!({"task_id":id,"deleted_at":r.at}));
            }
        }
    }
    let seed = Seed {
        version: VERSION,
        id: Uuid::new_v4(),
        source: v.seed.source.clone(),
        data: export_data(&v.seed.data, merge::project(&v.seed, &regs, true)?)?,
        tombstones,
        predecessor: Some(Predecessor {
            board: v.profile.board,
            inventory: v.local.inventory()?,
        }),
    };
    let hash = publish_seed(&dest, &seed)?;
    let current = view(&state)?;
    ensure!(
        current.local == v.local && current.issues.is_empty(),
        "old board changed during rollover; no profile switched"
    );
    let next = activate(
        &state,
        dest,
        &seed,
        hash,
        v.profile.backup.clone(),
        v.profile.source.clone(),
        true,
    )?;
    println!("Activated replacement {}. Old board remains at {}. Recovery export: {}\nAfter sync, on the second device run `crossoff join PATH --replace`.",next.board,v.profile.root.display(),archive.display());
    Ok(())
}

pub(crate) fn command(args: Vec<OsString>) -> Result<()> {
    let usage = "usage: crossoff [--version | migrate [--dry-run] [NEW_DIRECTORY] [--from-backup] | join DIRECTORY [--accept-different | --replace] | doctor | conflicts | resolve WRITER SEQUENCE | export NEW_DIRECTORY | recover NEW_DIRECTORY | rollback [--export NEW_DIRECTORY] | rollover NEW_DIRECTORY]";
    let (cmd, args) = args.split_first().context(usage)?;
    match cmd.to_str() {
        Some("migrate") => {
            let (mut dest, mut dry, mut from_backup) = (None, false, false);
            for a in args {
                if a == "--dry-run" && !dry {
                    dry = true;
                } else if a == "--from-backup" && !from_backup {
                    from_backup = true;
                } else if dest.is_none() && !a.to_string_lossy().starts_with('-') {
                    dest = Some(Path::new(a));
                } else {
                    bail!("{usage}");
                }
            }
            migrate(dest, dry, from_backup)
        }
        Some("join")
            if args.len() == 1
                || (args.len() == 2
                    && (args[1] == "--accept-different" || args[1] == "--replace")) =>
        {
            join(
                Path::new(&args[0]),
                args.get(1).is_some_and(|a| a == "--accept-different"),
                args.get(1).is_some_and(|a| a == "--replace"),
            )
        }
        Some("doctor") if args.is_empty() => doctor(&state_dir()?),
        Some("conflicts") if args.is_empty() => {
            let v = view(&state_dir()?)?;
            ensure!(
                v.issues.is_empty(),
                "board needs attention; run crossoff doctor"
            );
            let regs = v.local.registers()?;
            for ((id, field), versions) in merge::conflicts(&regs) {
                println!("{id} {field:?}:");
                for (writer, r) in versions {
                    println!("  {writer} {} {}", r.seq, serde_json::to_string(&r.change)?);
                }
            }
            println!("{} unresolved fields", merge::conflicts(&regs).count());
            Ok(())
        }
        Some("resolve") if args.len() == 2 => {
            let writer = Uuid::parse_str(args[0].to_str().context(usage)?)?;
            let seq = args[1].to_str().context(usage)?.parse()?;
            let state = state_dir()?;
            let p = disk::active_at(&state)?.context("no active shared board")?;
            Shared::open(state, p)?.resolve(writer, seq)
        }
        Some("export") if args.len() == 1 => {
            let state = state_dir()?;
            let _guard = disk::lock(&state)?;
            write_export(&view(&state)?, &destination(Path::new(&args[0]))?, false)
        }
        Some("recover") if args.len() == 1 => {
            recover(&state_dir()?, &destination(Path::new(&args[0]))?)
        }
        Some("rollback") if args.is_empty() || (args.len() == 2 && args[0] == "--export") => {
            rollback(&state_dir()?, args.get(1).map(Path::new))
        }
        Some("rollover") if args.len() == 1 => rollover(&state_dir()?, Path::new(&args[0])),
        Some("--help" | "-h") if args.is_empty() => {
            println!("{usage}");
            Ok(())
        }
        _ => bail!("{usage}"),
    }
}
