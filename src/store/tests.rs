use super::*;
use crate::model::{ChecklistItem, TimeSession};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crossoff-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn config(&self, name: &str, storage: StorageMode) -> Config {
        Config {
            data_dir: Some(self.0.join(name).to_str().unwrap().into()),
            storage,
            ..Config::default()
        }
    }
    fn pair(&self, seed: AppData) -> (Config, Config) {
        let mac = self.config("mac", StorageMode::Journal);
        let linux = self.config("linux", StorageMode::Journal);
        journal::init(&configured(&mac), &seed).unwrap();
        fs::create_dir(configured(&linux)).unwrap();
        fs::copy(
            configured(&mac).join("board.json"),
            configured(&linux).join("board.json"),
        )
        .unwrap();
        (mac, linux)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn seed() -> AppData {
    AppData {
        tasks: vec![Task::new("original".into())],
        ..Default::default()
    }
}

// Model the only property required of the sync client: eventually deliver
// each new file. A different payload at an existing path is a sync conflict.
fn sync(from: &Config, to: &Config) {
    let dest = configured(to).join("events");
    fs::create_dir_all(&dest).unwrap();
    for file in fs::read_dir(configured(from).join("events")).unwrap() {
        let file = file.unwrap();
        let target = dest.join(file.file_name());
        if target.exists() {
            assert_eq!(fs::read(target).unwrap(), fs::read(file.path()).unwrap());
        } else {
            fs::copy(file.path(), target).unwrap();
        }
    }
}

#[test]
#[ignore = "local filesystem timing; creates 10,000 files"]
fn journal_replay_cost() -> Result<()> {
    use std::time::Instant;
    let dir = Temp::new();
    let (cfg, _) = dir.pair(seed());
    let (mut store, mut data) = Store::open(&cfg)?;
    for n in 1..=10_000 {
        data.tasks[0].title = format!("Title {n}");
        store.save(&data)?;
        if [100, 1_000, 10_000].contains(&n) {
            let mut opens = Vec::new();
            let mut polls = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                assert_eq!(Store::open(&cfg)?.1, data);
                opens.push(start.elapsed());
                let start = Instant::now();
                assert!(store.refresh(&data)?.is_none());
                polls.push(start.elapsed());
            }
            opens.sort();
            polls.sort();
            println!(
                "{n} edits: open {:?}, unchanged poll {:?}",
                opens[3], polls[3]
            );
        }
    }
    Ok(())
}

#[test]
fn stale_object_session_cannot_delete_arrivals_or_overwrite_remote_edits() -> Result<()> {
    let dir = Temp::new();
    let cfg = dir.config("objects", StorageMode::Objects);
    let root = configured(&cfg);
    let (mut store, _) = Store::open(&cfg)?;
    assert!(!root.exists());
    let mut stale = seed();
    store.save(&stale)?;
    let (mut other, mut remote) = Store::open(&cfg)?;
    remote.tasks[0].title = "remote".into();
    remote.tasks.push(Task::new("arrived".into()));
    other.save(&remote)?;
    fs::write(root.join("store.json"), r#"{"version":1}"#)?;
    store.save(&stale)?;
    stale.tasks.push(Task::new("local".into()));
    store.save(&stale)?;
    assert_eq!(
        fs::read_to_string(root.join("store.json"))?,
        r#"{"version":1}"#
    );
    let (_, actual) = Store::open(&cfg)?;
    assert_eq!(actual.tasks.len(), 3);
    assert!(actual.tasks.contains(&remote.tasks[0]));
    assert!(!root.join("tombstones").exists());
    stale.tasks[0].title = "collision".into();
    assert!(store.save(&stale).is_err());
    assert!(Store::open(&cfg)?.1.tasks.contains(&remote.tasks[0]));
    Ok(())
}

#[test]
fn migration_is_explicit_non_destructive_and_rejects_conflict_copies() -> Result<()> {
    let dir = Temp::new();
    let source = dir.config("source", StorageMode::Objects);
    let root = configured(&source);
    let target = dir.config("shared", StorageMode::Journal);
    let data = seed();
    write(&root.join("data.json"), &data)?;
    init_journal(&source, &configured(&target))?;
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    assert!(init_journal(&source, &configured(&target)).is_err());
    let (mut s, board) = Store::open(&target)?;
    assert_eq!(board, data);
    s.save(&board)?;
    assert_eq!(fs::read_dir(configured(&target))?.count(), 1);
    assert_eq!(Store::open(&source)?.1, data);
    assert!(!root.join("data.json.migrated-backup").exists());
    assert!(!root.join("store.json").exists());
    write(
        &root.join("tasks/other (conflicted copy).json"),
        &data.tasks[0],
    )?;
    assert!(init_journal(&source, &dir.0.join("another")).is_err());
    Ok(())
}

#[test]
fn offline_devices_merge_fields_additions_and_checklist_items_while_open() -> Result<()> {
    let dir = Temp::new();
    let (mac, linux) = dir.pair(seed());
    let (mut a, mut x) = Store::open(&mac)?;
    x.tasks[0].title = "new laptop title".into();
    x.tasks[0].checklist.push(ChecklistItem::new("mac".into()));
    x.tasks.push(Task::new("laptop".into()));
    a.save(&x)?;
    let (mut b, mut y) = Store::open(&linux)?;
    y.tasks[0].description = "stale machine edit".into();
    y.tasks[0]
        .checklist
        .push(ChecklistItem::new("linux".into()));
    y.tasks.push(Task::new("desktop".into()));
    b.save(&y)?;
    sync(&mac, &linux);
    sync(&linux, &mac);
    sync(&mac, &linux);
    let merged = b.refresh(&y)?.unwrap();
    assert_eq!(a.refresh(&x)?.unwrap(), merged);
    assert_eq!(merged.tasks.len(), 3);
    let t = merged.tasks.iter().find(|t| t.id == x.tasks[0].id).unwrap();
    assert_eq!(t.title, "new laptop title");
    assert_eq!(t.description, "stale machine edit");
    assert_eq!(t.checklist.len(), 2);
    assert!(b.refresh(&merged)?.is_none());
    b.save(&merged)?;
    assert_eq!(fs::read_dir(configured(&linux).join("events"))?.count(), 2);
    assert_eq!(Store::open(&mac)?.1, merged);
    Ok(())
}

#[test]
fn replaced_board_refuses_a_stale_append_and_failed_save_can_retry() -> Result<()> {
    let dir = Temp::new();
    let (mac, linux) = dir.pair(seed());
    let (mut store, mut data) = Store::open(&mac)?;
    data.tasks[0].title = "local edit".into();
    let root = configured(&mac);
    fs::remove_dir_all(&root)?;
    journal::init(&root, &seed())?;
    assert!(store.save(&data).is_err());
    assert!(!root.join("events").exists());
    fs::copy(
        configured(&linux).join("board.json"),
        root.join("board.json"),
    )?;
    store.save(&data)?;
    assert_eq!(Store::open(&mac)?.1, data);
    Ok(())
}

#[test]
fn same_field_converges_then_observed_edit_wins_even_with_clock_skew() -> Result<()> {
    let dir = Temp::new();
    let (mac, linux) = dir.pair(seed());
    for (cfg, name) in [(&mac, "mac"), (&linux, "linux")] {
        let (mut s, mut d) = Store::open(cfg)?;
        d.tasks[0].title = name.into();
        s.save(&d)?;
    }
    sync(&mac, &linux);
    sync(&linux, &mac);
    let (mut a, mut x) = Store::open(&mac)?;
    assert_eq!(x, Store::open(&linux)?.1);
    x.tasks[0].title = "resolved".into();
    x.tasks[0].updated_at -= chrono::Duration::days(100);
    a.save(&x)?;
    sync(&mac, &linux);
    assert_eq!(Store::open(&linux)?.1, x);
    Ok(())
}

#[test]
fn stale_expiry_is_read_only_but_explicit_deletion_beats_late_edits() -> Result<()> {
    let dir = Temp::new();
    let mut old = seed();
    old.tasks[0].done = true;
    old.tasks[0].lane = TaskLane::Done;
    old.tasks[0].done_at = Some(Utc::now() - chrono::Duration::days(10));
    let (mac, linux) = dir.pair(old);
    let (mut a, mut x) = Store::open(&mac)?;
    x.tasks[0].lane = TaskLane::Todo;
    x.tasks[0].done = false;
    x.tasks[0].done_at = None;
    a.save(&x)?;
    let (mut b, mut y) = Store::open(&linux)?;
    b.expire(&mut y, Utc::now());
    b.save(&y)?;
    assert!(y.tasks.is_empty());
    assert!(!configured(&linux).join("events").exists());
    sync(&mac, &linux);
    y = b.refresh(&y)?.unwrap();
    assert_eq!(y, x);
    x.tasks.clear();
    a.save(&x)?;
    for title in ["first", "late"] {
        y.tasks[0].title = title.into();
        b.save(&y)?;
    }
    sync(&linux, &mac);
    sync(&mac, &linux);
    assert_eq!(Store::open(&mac)?.1, x);
    assert_eq!(Store::open(&linux)?.1, x);
    Ok(())
}

#[test]
fn out_of_order_arrival_replays_and_malformed_files_do_not_replace_memory() -> Result<()> {
    let dir = Temp::new();
    let (mac, linux) = dir.pair(AppData::default());
    let (mut a, mut x) = Store::open(&mac)?;
    let (mut b, y) = Store::open(&linux)?;
    x.tasks.push(Task::new("first".into()));
    a.save(&x)?;
    let events = configured(&mac).join("events");
    let create = fs::read_dir(&events)?.next().unwrap()?.path();
    x.tasks[0].title = "second".into();
    a.save(&x)?;
    let edit = fs::read_dir(events)?
        .map(|e| e.unwrap().path())
        .find(|p| p != &create)
        .unwrap();
    let incoming = configured(&linux).join("events");
    fs::create_dir(&incoming)?;
    let dest = incoming.join(edit.file_name().unwrap());
    fs::write(&dest, "{")?;
    assert!(b.refresh(&y).is_err());
    fs::copy(edit, &dest)?;
    assert_eq!(b.refresh(&y)?.unwrap(), y);
    sync(&mac, &linux);
    assert_eq!(b.refresh(&y)?.unwrap(), x);
    fs::remove_file(dest)?;
    assert!(b.refresh(&x).is_err());
    Ok(())
}

#[test]
fn concurrent_timers_and_label_deletion_keep_board_consistent() -> Result<()> {
    let dir = Temp::new();
    let mut board = seed();
    board.tasks.push(Task::new("other".into()));
    board.labels.push(Label::new("label".into(), "red".into()));
    let (mac, linux) = dir.pair(board);
    let (mut a, mut x) = Store::open(&mac)?;
    let (mut b, mut y) = Store::open(&linux)?;
    x.labels.clear();
    x.tasks[0].time_sessions.push(TimeSession::new_started());
    y.tasks[1].label_ids.push(y.labels[0].id);
    y.tasks[1].time_sessions.push(TimeSession::new_started());
    a.save(&x)?;
    b.save(&y)?;
    sync(&mac, &linux);
    let merged = Store::open(&linux)?.1;
    assert!(merged.labels.is_empty());
    assert!(merged.tasks.iter().all(|t| t.label_ids.is_empty()));
    assert_eq!(
        merged
            .tasks
            .iter()
            .flat_map(|t| &t.time_sessions)
            .filter(|s| s.ended_at.is_none())
            .count(),
        1
    );
    Ok(())
}
