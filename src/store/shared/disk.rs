use super::merge::{self, Alternatives, Change, Field, Record};
use super::{
    bytes, digest, exists, json, private_dir, read, safe_dir, state_dir, strict, sync_dir, Seed,
    VERSION,
};
use crate::model::AppData;
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions, TryLockError},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub version: u8,
    pub root: PathBuf,
    pub board: Uuid,
    pub seed_digest: String,
    pub writer: Uuid,
    pub backup: PathBuf,
    pub source: String,
}

pub(super) fn profile_path(state: &Path) -> PathBuf {
    state.join("active.json")
}
pub(super) fn lock(state: &Path) -> Result<File> {
    private_dir(state)?;
    let path = state.join("profile.lock");
    let _ = exists(&path)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .mode(0o600)
        .read(true)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            bail!("crossoff shared profile is already open; close the other instance")
        }
        Err(TryLockError::Error(e)) => Err(e).context("lock local crossoff profile"),
    }
}

pub(super) fn active_at(state: &Path) -> Result<Option<Profile>> {
    let path = profile_path(state);
    if !exists(&path)? {
        return Ok(None);
    }
    let p: Profile = read(&path)?;
    ensure!(
        p.version == VERSION && !p.board.is_nil() && !p.writer.is_nil() && p.root.is_absolute(),
        "invalid local shared profile"
    );
    Ok(Some(p))
}

pub(in crate::store) fn active() -> Result<Option<Shared>> {
    let state = state_dir()?;
    let Some(profile) = active_at(&state)? else {
        return Ok(None);
    };
    Shared::open(state, profile).map(Some)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Slot {
    version: u8,
    board: Uuid,
    writer: Uuid,
    slot: u8,
    revision: u64,
    rows: Vec<Record>,
}

impl Slot {
    fn validate(&self, board: Uuid, writer: Uuid, slot: u8) -> Result<()> {
        ensure!(
            self.version == VERSION
                && self.board == board
                && self.writer == writer
                && self.slot == slot,
            "foreign board, writer, or slot"
        );
        ensure!(
            !self.rows.is_empty() && self.rows.iter().map(|r| r.seq).max() == Some(self.revision),
            "invalid slot revision"
        );
        let mut keys = BTreeSet::new();
        let mut seqs = BTreeSet::new();
        for r in &self.rows {
            ensure!(
                !r.id.is_nil()
                    && r.id.as_bytes()[0] == slot
                    && r.seq > 0
                    && seqs.insert(r.seq)
                    && keys.insert(r.key()),
                "bad record identity"
            );
            ensure!(
                !r.seen.contains_key(&writer) && r.seen.iter().all(|(w, s)| !w.is_nil() && *s > 0),
                "invalid causal context"
            );
            r.change.validate(r.id)?;
        }
        Ok(())
    }

    fn advances(&self, old: &Self) -> Result<()> {
        ensure!(
            self.revision > old.revision,
            "older or divergent slot revision"
        );
        let next: BTreeMap<_, _> = self.rows.iter().map(|r| (r.key(), r)).collect();
        for r in &old.rows {
            let new = next
                .get(&r.key())
                .context("slot dropped a previously accepted field")?;
            if *new != r {
                ensure!(new.seq > old.revision, "slot rewrote an existing sequence");
                ensure!(
                    r.seen
                        .iter()
                        .all(|(w, n)| new.seen.get(w).is_some_and(|new| new >= n)),
                    "slot lost causal history"
                );
            }
        }
        let old_keys: BTreeSet<_> = old.rows.iter().map(|r| r.key()).collect();
        ensure!(
            self.rows
                .iter()
                .all(|r| old_keys.contains(&r.key()) || r.seq > old.revision),
            "slot inserted an older sequence"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Local {
    version: u8,
    board: Uuid,
    writer: Uuid,
    sequence: u64,
    slots: Vec<Slot>,
    // Last known shared payload, or absence on the first write. The target
    // payload is in slots. This makes crash recovery idempotent per slot.
    pending: BTreeMap<u8, Option<Slot>>,
}

impl Local {
    pub(super) fn blank(board: Uuid, writer: Uuid) -> Self {
        Self {
            version: VERSION,
            board,
            writer,
            sequence: 0,
            slots: vec![],
            pending: BTreeMap::new(),
        }
    }
    fn find(&self, writer: Uuid, slot: u8) -> Option<&Slot> {
        self.slots
            .iter()
            .find(|f| f.writer == writer && f.slot == slot)
    }
    fn put(&mut self, slot: Slot) {
        let k = (slot.writer, slot.slot);
        match self.slots.binary_search_by_key(&k, |s| (s.writer, s.slot)) {
            Ok(i) => self.slots[i] = slot,
            Err(i) => self.slots.insert(i, slot),
        }
    }
    pub(super) fn registers(&self) -> Result<Alternatives> {
        merge::alternatives(
            self.slots
                .iter()
                .flat_map(|s| s.rows.iter().cloned().map(move |r| (s.writer, r))),
        )
    }
    pub(super) fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub(super) fn inventory(&self) -> Result<BTreeMap<String, String>> {
        self.slots
            .iter()
            .map(|s| {
                Ok((
                    format!("{}/{:02x}", s.writer, s.slot),
                    digest(&serde_json::to_vec(s)?),
                ))
            })
            .collect()
    }
    pub(super) fn count(&self) -> (usize, usize) {
        (
            self.slots.len(),
            self.slots
                .iter()
                .map(|s| s.writer)
                .collect::<BTreeSet<_>>()
                .len(),
        )
    }
    pub(super) fn validate(&self, p: &Profile) -> Result<()> {
        ensure!(
            self.version == VERSION && self.board == p.board && self.writer == p.writer,
            "invalid local shared state"
        );
        ensure!(
            self.slots
                .windows(2)
                .all(|s| (s[0].writer, s[0].slot) < (s[1].writer, s[1].slot)),
            "duplicate or unsorted local slots"
        );
        for s in &self.slots {
            s.validate(self.board, s.writer, s.slot)?;
            ensure!(
                s.writer != self.writer || s.revision <= self.sequence,
                "invalid local sequence"
            );
        }
        for (&slot, prev) in &self.pending {
            let latest = self
                .find(self.writer, slot)
                .context("pending slot missing from local state")?;
            if let Some(prev) = prev {
                prev.validate(self.board, self.writer, slot)?;
                latest.advances(prev)?;
            }
        }
        Ok(())
    }
}

pub(super) fn local_path(state: &Path, p: &Profile) -> PathBuf {
    state.join(format!("{}-{}.json", p.board, p.writer))
}

pub(super) fn local(state: &Path, profile: &Profile) -> Result<Local> {
    let local: Local = read(&local_path(state, profile))
        .context("local writer state unavailable; do not reuse this writer ID")?;
    local.validate(profile)?;
    Ok(local)
}

pub(super) fn cached_seed_path(state: &Path, p: &Profile) -> PathBuf {
    state.join(format!("{}-{}.seed.json", p.board, p.writer))
}

pub(super) fn cached_seed(state: &Path, p: &Profile) -> Result<Seed> {
    let raw = bytes(&cached_seed_path(state, p))
        .context("private seed missing; restore state backup before using this writer")?;
    ensure!(
        digest(&raw) == p.seed_digest,
        "private seed does not verify"
    );
    let seed: Seed = strict(&raw)?;
    ensure!(
        seed.id == p.board && seed.version == VERSION,
        "invalid private seed"
    );
    Ok(seed)
}

pub(super) fn seed(profile: &Profile) -> Result<Seed> {
    let (seed, fingerprint) = Seed::load(&profile.root)?;
    ensure!(
        seed.id == profile.board && fingerprint == profile.seed_digest,
        "starting board changed; refusing to switch boards"
    );
    Ok(seed)
}
pub(super) fn verify_seed(p: &Profile) -> Result<()> {
    ensure!(
        digest(&Seed::raw(&p.root)?) == p.seed_digest,
        "starting board changed; refusing to publish"
    );
    Ok(())
}

fn owner_dirs(root: &Path) -> Result<BTreeMap<Uuid, PathBuf>> {
    let writers = root.join("writers");
    let mut owners = BTreeMap::new();
    if !exists(&writers)? {
        return Ok(owners);
    }
    safe_dir(&writers)?;
    for entry in fs::read_dir(writers)? {
        let entry = entry?;
        let name = entry.file_name();
        if ignored(&name.to_string_lossy()) {
            continue;
        }
        let w = Uuid::parse_str(&name.to_string_lossy()).context("unexpected writer directory")?;
        ensure!(
            !w.is_nil() && name.to_string_lossy() == w.to_string(),
            "invalid writer directory name"
        );
        safe_dir(&entry.path())?;
        owners.insert(w, entry.path());
    }
    Ok(owners)
}

fn ignored(name: &str) -> bool {
    name == ".DS_Store"
        || name == "Thumbs.db"
        || (name.starts_with(".crossoff-") && name.ends_with(".tmp"))
        || name.ends_with(".owncloudtmp")
}

fn slots(dir: &Path) -> Result<BTreeMap<u8, PathBuf>> {
    let mut paths = BTreeMap::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if ignored(&name) {
            continue;
        }
        let slot = name
            .strip_suffix(".json")
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .filter(|s| name == format!("{s:02x}.json"));
        ensure!(
            slot.is_some(),
            "unexpected file {}; check for conflict copies",
            entry.path().display()
        );
        paths.insert(slot.unwrap(), entry.path());
    }
    Ok(paths)
}

// Read and hash current bytes, rather than trusting timestamps (cloud clients
// can preserve mtimes and deliver same-size replacements). Decode only new bytes.
#[derive(Default, Clone)]
pub(super) struct ScanCache(BTreeMap<(Uuid, u8), String>);

pub(super) fn scan(
    root: &Path,
    current: &Local,
    cache: &mut ScanCache,
) -> Result<(Local, Vec<String>)> {
    let mut next = current.clone();
    let mut issues = Vec::new();
    let mut present = BTreeSet::new();
    for (writer, dir) in owner_dirs(root)? {
        let paths = match slots(&dir) {
            Ok(p) => p,
            Err(e) => {
                issues.push(format!("{e:#}"));
                continue;
            }
        };
        for (number, path) in paths {
            present.insert((writer, number));
            let result = (|| {
                let raw = bytes(&path)?;
                let hash = digest(&raw);
                if writer != current.writer && cache.0.get(&(writer, number)) == Some(&hash) {
                    return Ok(());
                }
                let s: Slot = strict(&raw)?;
                s.validate(current.board, writer, number)?;
                let old = current.find(writer, number);
                if writer == current.writer {
                    ensure!(
                        old == Some(&s) || current.pending.get(&number) == Some(&Some(s.clone())),
                        "own slot differs from local state; preserve both copies"
                    );
                } else if old != Some(&s) {
                    if let Some(old) = old {
                        s.advances(old)?;
                    }
                    next.put(s);
                }
                cache.0.insert((writer, number), hash);
                Ok::<_, anyhow::Error>(())
            })();
            if let Err(e) = result {
                issues.push(format!("{}: {e:#}", path.display()));
            }
        }
    }
    for f in &current.slots {
        let first_pending =
            f.writer == current.writer && current.pending.get(&f.slot) == Some(&None);
        if !first_pending && !present.contains(&(f.writer, f.slot)) {
            issues.push(format!(
                "missing slot {}/{:02x}; keeping last accepted data",
                f.writer, f.slot
            ));
        }
    }
    next.registers()?;
    Ok((next, issues))
}

struct RefreshResult {
    sequence: u64,
    cache: ScanCache,
    scan: Result<(Local, Vec<String>)>,
}

pub(in crate::store) struct Shared {
    state: PathBuf,
    pub(super) profile: Profile,
    pub(super) seed: Seed,
    pub(super) local: Local,
    // The versions on which the UI's baseline was based; never advance this
    // to remote versions until the UI accepts the refreshed projection.
    observed: Alternatives,
    cache: ScanCache,
    dirty_view: bool,
    poisoned: bool,
    issues: Vec<String>,
    worker: Option<std::thread::JoinHandle<RefreshResult>>,
    _lock: File,
}

impl Shared {
    pub(super) fn open(state: PathBuf, profile: Profile) -> Result<Self> {
        let lock = lock(&state)?;
        ensure!(
            active_at(&state)?.as_ref() == Some(&profile),
            "active profile changed; retry"
        );
        let local = local(&state, &profile)?;
        let seed = cached_seed(&state, &profile)?;
        let mut s = Self {
            state,
            profile,
            seed,
            local,
            observed: Alternatives::new(),
            cache: ScanCache::default(),
            dirty_view: true,
            poisoned: false,
            issues: vec![],
            worker: None,
            _lock: lock,
        };
        let _ = s.refresh()?;
        Ok(s)
    }

    pub(in crate::store) fn initial(&self) -> Result<AppData> {
        merge::project(&self.seed, &self.observed, true)
    }

    fn commit(&mut self, local: Local) -> Result<()> {
        ensure!(
            !self.poisoned,
            "local write outcome uncertain; restart crossoff"
        );
        if local != self.local {
            if let Err(e) = json(&local_path(&self.state, &self.profile), &local, false) {
                self.poisoned = true;
                return Err(e.context("local write failed; restart to recover any pending edits"));
            }
            self.local = local;
        }
        Ok(())
    }

    fn publish(&mut self) -> Result<()> {
        if self.local.pending.is_empty() {
            return Ok(());
        }
        verify_seed(&self.profile)?; // fence replacement before creating directories
        let writers = self.profile.root.join("writers");
        let owner = writers.join(self.profile.writer.to_string());
        for dir in [&writers, &owner] {
            if !exists(dir)? {
                // Other writers can create the common parent simultaneously.
                match fs::create_dir(dir) {
                    Ok(()) => sync_dir(dir.parent().unwrap())?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e.into()),
                }
            }
            safe_dir(dir)?;
        }
        // Detect conflict-copy siblings. Validate only the slots about to
        // change; the background scan handles the remaining files.
        slots(&owner)?;
        let pending = self.local.pending.clone();
        for (number, old) in pending {
            let new = self
                .local
                .find(self.profile.writer, number)
                .context("pending slot missing")?;
            let path = owner.join(format!("{number:02x}.json"));
            let found = if exists(&path)? {
                let slot: Slot = read(&path)?;
                slot.validate(self.profile.board, self.profile.writer, number)?;
                Some(slot)
            } else {
                None
            };
            if found.as_ref() == Some(new) {
                sync_dir(&owner)?;
            } else {
                ensure!(
                    found.as_ref() == old.as_ref(),
                    "own slot missing or changed: {}; pending edits retained",
                    path.display()
                );
                json(&path, new, found.is_none())?;
            }
            let mut next = self.local.clone();
            next.pending.remove(&number);
            self.commit(next)?;
        }
        Ok(())
    }

    fn poll_folder(profile: &Profile, local: &Local, mut cache: ScanCache) -> RefreshResult {
        let scan = verify_seed(profile).and_then(|_| scan(&profile.root, local, &mut cache));
        RefreshResult {
            sequence: local.sequence,
            cache,
            scan,
        }
    }

    pub(super) fn refresh(&mut self) -> Result<Option<AppData>> {
        let result = Self::poll_folder(&self.profile, &self.local, self.cache.clone());
        self.apply_refresh(result)
    }

    pub(in crate::store) fn refreshing(&self) -> bool {
        self.worker.is_some()
    }

    pub(in crate::store) fn refresh_background(&mut self) -> Result<Option<AppData>> {
        ensure!(
            !self.poisoned,
            "local write outcome uncertain; restart crossoff"
        );
        if self.worker.as_ref().is_some_and(|job| job.is_finished()) {
            let result = self
                .worker
                .take()
                .unwrap()
                .join()
                .map_err(|_| anyhow::anyhow!("storage refresh worker failed"))?;
            if result.sequence == self.local.sequence {
                return self.apply_refresh(result);
            }
            // A save happened during the scan. Drop the result, not the
            // newly committed writes or their causal context.
        }
        if self.worker.is_none() {
            let (p, l, c) = (self.profile.clone(), self.local.clone(), self.cache.clone());
            self.worker = Some(
                std::thread::Builder::new()
                    .name("crossoff-sync".into())
                    .spawn(move || Self::poll_folder(&p, &l, c))?,
            );
        }
        Ok(None)
    }

    fn apply_refresh(&mut self, result: RefreshResult) -> Result<Option<AppData>> {
        ensure!(
            !self.poisoned,
            "local write outcome uncertain; restart crossoff"
        );
        self.issues.clear();
        match result.scan {
            Ok((next, issues)) => {
                self.cache = result.cache;
                self.issues = issues;
                if next != self.local {
                    self.commit(next)?;
                    self.dirty_view = true;
                }
                if let Err(e) = self.publish() {
                    self.issues.push(format!("{e:#}"));
                }
            }
            Err(e) => {
                self.cache = ScanCache::default();
                self.issues.push(format!("{e:#}"));
            }
        }
        if !self.dirty_view {
            return Ok(None);
        }
        let observed = self.local.registers()?;
        let board = merge::project(&self.seed, &observed, true)?;
        self.observed = observed;
        self.dirty_view = false;
        Ok(Some(board))
    }

    pub(in crate::store) fn save(&mut self, before: &AppData, after: &AppData) -> Result<()> {
        let changes = merge::diff(before, after)?;
        if changes.is_empty() {
            return Ok(());
        }
        if !self.local.pending.is_empty() {
            // Complete any already-visible writes before replacing their
            // pending target with a newer value.
            let _ = self.publish();
        }
        self.stage(changes)?;
        if let Err(e) = self.publish() {
            self.issues.push(format!("{e:#}"));
        }
        // If publication is interrupted after the intent was committed, the
        // user's edits are durable. Keep them pending instead of treating them
        // as a new edit at the next save.
        Ok(())
    }

    fn stage(&mut self, changes: Vec<(Uuid, DateTime<Utc>, Change)>) -> Result<()> {
        let mut next = self.local.clone();
        for (id, at, mut change) in changes {
            if let Change::Item(rank, item) = &mut change {
                // A removal shifts vector indices, not the stable rank of
                // surviving entries. New IDs go after the last known rank.
                let base_rank = |needle| -> Option<u32> {
                    let created = self
                        .observed
                        .get(&(id, Field::Task))
                        .and_then(|v| v.values().next_back())
                        .and_then(|r| match &r.change {
                            Change::Task(t) => Some(&t.checklist),
                            _ => None,
                        });
                    if let Some(items) = created {
                        return items.iter().position(|i| i.id == needle).map(|i| i as u32);
                    }
                    self.seed.data["tasks"].as_array()?.iter().find(|t| {
                        t["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(id)
                    })?["checklist"]
                        .as_array()?
                        .iter()
                        .position(|i| {
                            i["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(needle)
                        })
                        .map(|i| i as u32)
                };
                let n = id.as_bytes()[0];
                let prior = next
                    .find(next.writer, n)
                    .and_then(|s| {
                        s.rows
                            .iter()
                            .find(|r| r.key() == (id, Field::Item(item.id)))
                    })
                    .or_else(|| {
                        self.observed
                            .get(&(id, Field::Item(item.id)))
                            .and_then(|v| v.values().next_back())
                    });
                if let Some(Record {
                    change: Change::Item(old, _),
                    ..
                }) = prior
                {
                    *rank = *old;
                } else if let Some(old) = base_rank(item.id) {
                    *rank = old;
                } else {
                    let merged = self
                        .observed
                        .iter()
                        .filter(|((task, _), _)| *task == id)
                        .flat_map(|(_, v)| v.values());
                    let local = next
                        .find(next.writer, n)
                        .into_iter()
                        .flat_map(|s| &s.rows)
                        .filter(|r| r.id == id);
                    *rank = merged
                        .chain(local)
                        .filter_map(|r| match r.change {
                            Change::Item(pos, _) => Some(pos.saturating_add(1)),
                            _ => None,
                        })
                        .fold(*rank, u32::max);
                }
            }
            change.validate(id)?;
            let n = id.as_bytes()[0];
            let previous = next.find(next.writer, n).cloned();
            next.pending.entry(n).or_insert_with(|| previous.clone());
            let mut slot = previous.unwrap_or_else(|| Slot {
                version: VERSION,
                board: next.board,
                writer: next.writer,
                slot: n,
                revision: 0,
                rows: vec![],
            });
            next.sequence = next
                .sequence
                .checked_add(1)
                .context("writer sequence exhausted")?;
            slot.revision = next.sequence;
            let key = (id, change.field());
            let mut seen = merge::context(self.observed.get(&key), next.writer);
            if let Some(prev) = slot.rows.iter().find(|r| r.key() == key) {
                for (&w, &seq) in &prev.seen {
                    seen.entry(w)
                        .and_modify(|n| *n = (*n).max(seq))
                        .or_insert(seq);
                }
            }
            slot.rows.retain(|r| r.key() != key);
            slot.rows.push(Record {
                id,
                seq: next.sequence,
                seen,
                at,
                change,
            });
            slot.rows.sort_by_key(Record::key);
            next.put(slot);
        }
        self.commit(next)?;
        self.dirty_view = true;
        Ok(())
    }

    pub(in crate::store) fn status(&self) -> Option<String> {
        if self.poisoned {
            return Some("Storage: local write failed; restart crossoff".into());
        }
        if self.local.pending_count() != 0 {
            return Some("Saved locally; publication pending (crossoff doctor)".into());
        }
        if !self.issues.is_empty() {
            return Some("Storage: check crossoff doctor".into());
        }
        let n = merge::conflicts(&self.observed).count();
        (n > 0).then(|| format!("{n} shared conflict(s); run crossoff conflicts"))
    }

    pub(super) fn resolve(&mut self, writer: Uuid, seq: u64) -> Result<()> {
        self.refresh()?;
        ensure!(
            self.issues.is_empty() && self.local.pending_count() == 0,
            "board needs attention; run crossoff doctor"
        );
        let r = merge::conflicts(&self.observed)
            .find_map(|(_, values)| values.get(&writer).filter(|r| r.seq == seq))
            .context("alternative no longer present; run crossoff conflicts")?
            .clone();
        self.stage(vec![(r.id, Utc::now(), r.change)])?;
        self.publish()
            .context("resolution saved locally; publication pending")
    }
}
