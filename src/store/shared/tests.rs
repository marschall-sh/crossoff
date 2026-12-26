use super::{
    disk::{self, Local, Profile, Shared},
    merge, *,
};
use crate::model::{AppData, ChecklistItem, Task, TimeSession};
use chrono::Duration;

struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crossoff-shared-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn make(&self, name: &str, seed: &Seed) -> Result<(PathBuf, Profile)> {
        let root = self.0.join(format!("{name}-shared"));
        let private = self.0.join(name);
        new_dir(&root)?;
        new_dir(&private)?;
        json(&root.join("board.json"), seed, true)?;
        let profile = Profile {
            version: VERSION,
            root: root.clone(),
            board: seed.id,
            seed_digest: digest(&bytes(&root.join("board.json"))?),
            writer: Uuid::new_v4(),
            backup: private.join("backup"),
            source: seed.source.clone(),
        };
        json(&disk::profile_path(&private), &profile, true)?;
        atomic(
            &disk::cached_seed_path(&private, &profile),
            &bytes(&root.join("board.json"))?,
            true,
        )?;
        json(
            &disk::local_path(&private, &profile),
            &Local::blank(seed.id, profile.writer),
            true,
        )?;
        Ok((private, profile))
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn fixture() -> Seed {
    let t = Task::new("original".into());
    Seed {
        version: VERSION,
        id: Uuid::new_v4(),
        source: "fixture".into(),
        data: serde_json::json!({"tasks":[t],"labels":[]}),
        tombstones: vec![],
        predecessor: None,
    }
}
fn copy(path: &Path, dest: &Path) -> Result<()> {
    if path.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            copy(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else {
        fs::copy(path, dest)?;
    }
    Ok(())
}
fn sync(from: &Profile, to: &Profile) -> Result<()> {
    let writer = from.writer.to_string();
    copy(
        &from.root.join("writers").join(&writer),
        &to.root.join("writers").join(writer),
    )
}
fn own_slot(p: &Profile, id: Uuid) -> PathBuf {
    p.root
        .join("writers")
        .join(p.writer.to_string())
        .join(format!("{:02x}.json", id.as_bytes()[0]))
}

#[test]
fn no_writes_on_idle_and_local_lock_blocks_second_writer() -> Result<()> {
    let lab = Lab::new();
    let (a, p) = lab.make("mac", &fixture())?;
    let raw = bytes(&disk::local_path(&a, &p))?;
    let mut shared = Shared::open(a.clone(), p.clone())?;
    assert!(Shared::open(a.clone(), p.clone()).is_err());
    let initial = shared.initial()?;
    shared.save(&initial, &initial)?;
    shared.refresh()?;
    drop(shared);
    assert!(!p.root.join("writers").exists());
    assert_eq!(bytes(&disk::local_path(&a, &p))?, raw);
    assert!(Shared::open(a, p).is_ok());
    Ok(())
}

#[test]
fn offline_fields_and_conflicts_converge_then_explicitly_resolve() -> Result<()> {
    let lab = Lab::new();
    let seed = fixture();
    let (a, p) = lab.make("mac", &seed)?;
    let (b, q) = lab.make("linux", &seed)?;
    let mut x = Shared::open(a, p.clone())?;
    let mut y = Shared::open(b, q.clone())?;
    let before = x.initial()?;
    let mut after = before.clone();
    after.tasks[0].title = "mac".into();
    after.tasks[0].due_date = Some("2030-01-02".parse()?);
    x.save(&before, &after)?;
    after = before.clone();
    after.tasks[0].title = "linux".into();
    after.tasks[0].description = "offline note".into();
    y.save(&before, &after)?;
    sync(&p, &q)?;
    sync(&q, &p)?;
    let merged = y.refresh()?.unwrap();
    assert_eq!(x.refresh()?.unwrap(), merged);
    assert_eq!(merged.tasks[0].description, "offline note");
    assert!(merged.tasks[0].due_date.is_some());
    let regs = y.local.registers()?;
    let (_, values) = merge::conflicts(&regs).next().unwrap();
    assert_eq!(values.len(), 2);
    y.resolve(p.writer, values[&p.writer].seq)?;
    sync(&q, &p)?;
    let resolved = x.refresh()?.unwrap();
    assert_eq!(resolved.tasks[0].title, "mac");
    assert_eq!(merge::conflicts(&x.local.registers()?).count(), 0);
    assert_eq!(
        fs::read_dir(q.root.join("writers").join(q.writer.to_string()))?.count(),
        1
    );
    Ok(())
}

#[test]
fn durable_pending_survives_restart_and_partial_publication() -> Result<()> {
    let lab = Lab::new();
    let mut seed = fixture();
    let first = serde_json::from_value::<Task>(seed.data["tasks"][0].clone())?;
    let mut other = Task::new("second".into());
    while other.id.as_bytes()[0] == first.id.as_bytes()[0] {
        other.id = Uuid::new_v4();
    }
    seed.data["tasks"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::to_value(&other)?);
    let (a, p) = lab.make("mac", &seed)?;
    let mut shared = Shared::open(a.clone(), p.clone())?;
    let before = shared.initial()?;
    let mut next = before.clone();
    // Block the second slot in BTree order without blocking the first. The
    // path is a canonical filename, but it's a directory; pending survives.
    let blocked = before.tasks[1].id;
    let path = own_slot(&p, blocked);
    fs::create_dir_all(&path)?;
    for t in &mut next.tasks {
        t.title.push_str(" edited");
    }
    shared.save(&before, &next)?;
    assert_eq!(shared.local.pending_count(), 1);
    assert!(shared.status().unwrap().contains("pending"));
    drop(shared);
    fs::remove_dir(&path)?;
    let mut resumed = Shared::open(a.clone(), p.clone())?;
    assert_eq!(resumed.local.pending_count(), 0);
    assert_eq!(
        resumed
            .initial()?
            .tasks
            .iter()
            .map(|t| &t.title)
            .collect::<Vec<_>>(),
        next.tasks.iter().map(|t| &t.title).collect::<Vec<_>>()
    );
    let current = resumed.initial()?;
    // Simulated crash after a slot rename, before recording the ack locally.
    let mut changed = current.clone();
    changed.tasks[0].title = "crash window".into();
    fs::rename(p.root.join("board.json"), p.root.join("missing"))?;
    resumed.save(&current, &changed)?;
    fs::rename(p.root.join("missing"), p.root.join("board.json"))?;
    let pending = bytes(&disk::local_path(&a, &p))?;
    resumed.refresh()?;
    assert_eq!(resumed.local.pending_count(), 0);
    drop(resumed);
    atomic(&disk::local_path(&a, &p), &pending, false)?;
    let restarted = Shared::open(a, p)?;
    assert_eq!(restarted.local.pending_count(), 0);
    assert_eq!(restarted.initial()?.tasks[0].title, "crash window");
    Ok(())
}

#[test]
fn old_missing_and_forked_slots_preserve_last_known_data_even_after_restart() -> Result<()> {
    let lab = Lab::new();
    let seed = fixture();
    let (a, p) = lab.make("mac", &seed)?;
    let (b, q) = lab.make("linux", &seed)?;
    let mut x = Shared::open(a, p.clone())?;
    let mut y = Shared::open(b.clone(), q.clone())?;
    let mut before = x.initial()?;
    let id = before.tasks[0].id;
    let from = own_slot(&p, id);
    let to = q
        .root
        .join("writers")
        .join(p.writer.to_string())
        .join(from.file_name().unwrap());
    let mut versions = vec![];
    for title in ["v1", "v2"] {
        let mut next = before.clone();
        next.tasks[0].title = title.into();
        x.save(&before, &next)?;
        versions.push(bytes(&from)?);
        before = next;
    }
    sync(&p, &q)?;
    assert_eq!(y.refresh()?.unwrap().tasks[0].title, "v2");
    fs::write(&to, &versions[0])?;
    assert!(y.refresh()?.is_none());
    assert!(y.status().is_some());
    fs::remove_file(&to)?;
    drop(y);
    let mut y = Shared::open(b, q)?;
    assert_eq!(y.initial()?.tasks[0].title, "v2");
    assert!(y.status().is_some());
    let mut fork: Value = strict(&versions[1])?;
    fork["rows"][0]["change"]["title"] = Value::String("fork".into());
    json(&to, &fork, true)?;
    assert!(y.refresh()?.is_none());
    assert!(y.status().is_some());
    fs::write(&to, &versions[1])?;
    y.refresh()?;
    assert!(y.status().is_none());
    Ok(())
}

#[test]
fn timer_sessions_checklist_and_delete_vs_edit_merge_without_resurrection() -> Result<()> {
    let lab = Lab::new();
    let seed = fixture();
    let (a, p) = lab.make("mac", &seed)?;
    let (b, q) = lab.make("linux", &seed)?;
    let mut x = Shared::open(a, p.clone())?;
    let mut y = Shared::open(b, q.clone())?;
    let before = x.initial()?;
    let mut mac = before.clone();
    let mut linux = before.clone();
    mac.tasks[0].time_sessions.push(TimeSession::new_started());
    linux.tasks[0]
        .time_sessions
        .push(TimeSession::new_started());
    linux.tasks[0].time_sessions[0].started_at += Duration::seconds(1);
    mac.tasks[0].checklist.push(ChecklistItem::new("a".into()));
    linux.tasks[0]
        .checklist
        .push(ChecklistItem::new("b".into()));
    x.save(&before, &mac)?;
    y.save(&before, &linux)?;
    sync(&p, &q)?;
    sync(&q, &p)?;
    let merged = y.refresh()?.unwrap();
    assert_eq!(x.refresh()?.unwrap(), merged);
    let t = &merged.tasks[0];
    assert_eq!(t.checklist.len(), 2);
    assert_eq!(t.time_sessions.len(), 2);
    assert_eq!(
        t.time_sessions
            .iter()
            .filter(|s| s.ended_at.is_none())
            .count(),
        1
    );
    let mut stop = merged.clone();
    let timer = stop.tasks[0].time_sessions.last_mut().unwrap();
    timer.ended_at = Some(timer.started_at + Duration::seconds(10));
    y.save(&merged, &stop)?;
    sync(&q, &p)?;
    let latest = x.refresh()?.unwrap();
    assert!(latest.tasks[0]
        .time_sessions
        .iter()
        .all(|s| s.ended_at.is_some()));
    x.save(&latest, &AppData::default())?;
    stop.tasks[0].title = "edited offline".into();
    y.save(&merged, &stop)?;
    sync(&p, &q)?;
    assert!(y.refresh()?.unwrap().tasks.is_empty());
    Ok(())
}

#[test]
fn field_context_ignores_an_unseen_earlier_slot_and_carries_transitive_observation() -> Result<()> {
    use merge::{alternatives, context, Change, Field, Record};
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (task, other) = (Uuid::new_v4(), Uuid::new_v4());
    let at = chrono::Utc::now();
    let record = |id, seq, title: &str, seen| Record {
        id,
        seq,
        at,
        change: Change::Title(title.into()),
        seen,
    };
    let missed = record(task, 1, "mac", Default::default());
    let received = record(other, 2, "different slot", Default::default());
    let before = alternatives([(a, received.clone())])?;
    let linux = record(
        task,
        1,
        "linux",
        context(before.get(&(task, Field::Title)), b),
    );
    let merged = alternatives([
        (a, missed.clone()),
        (a, received.clone()),
        (b, linux.clone()),
    ])?;
    assert_eq!(merge::conflicts(&merged).count(), 1);
    let resolve = record(
        task,
        2,
        "resolved",
        context(merged.get(&(task, Field::Title)), b),
    );
    let only_resolution = alternatives([(b, resolve.clone())])?;
    let next = record(
        task,
        1,
        "later",
        context(only_resolution.get(&(task, Field::Title)), c),
    );
    for order in [
        [(c, next.clone()), (b, resolve.clone()), (a, missed.clone())],
        [(a, missed), (c, next.clone()), (b, resolve)],
    ] {
        let v = alternatives(order)?;
        assert_eq!(
            v[&(task, Field::Title)],
            BTreeMap::from([(c, next.clone())])
        );
    }
    Ok(())
}

#[test]
#[ignore = "local filesystem timing; writes 512 shared slots"]
fn shared_storage_cost() -> Result<()> {
    use std::time::Instant;
    let lab = Lab::new();
    let mut seed = fixture();
    let tasks: Vec<_> = (0..1000)
        .map(|i| {
            let mut t = Task::new(format!("task {i}"));
            let mut id = *t.id.as_bytes();
            id[0] = i as u8; // populate exactly 256 slots for each writer
            t.id = Uuid::from_bytes(id);
            t
        })
        .collect();
    seed.data["tasks"] = serde_json::to_value(tasks)?;
    let (a, p) = lab.make("mac", &seed)?;
    let (b, q) = lab.make("linux", &seed)?;
    let (c, r) = lab.make("reader", &seed)?;
    let mut x = Shared::open(a, p.clone())?;
    let mut y = Shared::open(b, q.clone())?;
    let initial = x.initial()?;
    let mut board = initial.clone();
    for t in &mut board.tasks {
        t.title.push_str(" edited");
    }
    x.save(&initial, &board)?;
    let mut peer = initial.clone();
    for t in &mut peer.tasks {
        t.description = "peer description ".repeat(10);
    }
    y.save(&initial, &peer)?;
    sync(&p, &r)?;
    sync(&q, &r)?;
    let start = Instant::now();
    let mut reader = Shared::open(c, r)?;
    println!(
        "1000 tasks / 512 slots, initial open: {:?}",
        start.elapsed()
    );
    assert_eq!(reader.local.count().0, 512);
    let mut idle = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        assert!(reader.refresh()?.is_none());
        idle.push(start.elapsed());
    }
    idle.sort();
    println!("median warm folder scan: {:?}", idle[3]);
    let mut prior = reader.initial()?;
    let mut writes = Vec::new();
    for i in 0..7 {
        let mut next = prior.clone();
        next.tasks[0].title = format!("bench {i}");
        let start = Instant::now();
        reader.save(&prior, &next)?;
        writes.push(start.elapsed());
        prior = next;
    }
    writes.sort();
    println!("median durable edit: {:?}", writes[3]);
    assert_eq!(reader.local.pending_count(), 0);
    Ok(())
}

#[test]
fn strict_json_rejects_nested_duplicate_keys_and_preserves_large_numeric_fields() -> Result<()> {
    assert!(strict::<Value>(br#"{"x":[{"id":1,"id":2}]}"#).is_err());
    let raw = br#"{"x":921123988111111287749021.000000000000000000000000003}"#;
    assert_eq!(serde_json::to_vec(&strict::<Value>(raw)?)?, raw);
    Ok(())
}
