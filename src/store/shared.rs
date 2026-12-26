//! Opt-in folder sync. The active profile, lock, accepted contributions and
//! pending publications are local; only the immutable seed and owned slots sync.
mod disk;
mod merge;
mod migration;
#[cfg(test)]
mod tests;

pub(super) use disk::{active, Shared};
pub(crate) use migration::command;
pub(super) use migration::save_legacy;

use anyhow::{bail, ensure, Context, Result};
use serde::{de, Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const VERSION: u8 = 2;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// serde_json's generic Value accepts duplicate keys (last wins). Check all
// objects first, including unknown legacy fields, then deserialize normally.
fn strict<T: de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    struct Keys(usize);
    impl<'de> de::Visitor<'de> for Keys {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an object with unique keys")
        }
        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
            let mut keys = BTreeSet::new();
            while let Some((key, raw)) = map.next_entry::<String, &RawValue>()? {
                if !keys.insert(key) {
                    return Err(de::Error::custom("duplicate JSON key"));
                }
                check(raw.get(), self.0 + 1).map_err(de::Error::custom)?;
            }
            Ok(())
        }
    }
    fn check(s: &str, depth: usize) -> serde_json::Result<()> {
        if depth > 96 {
            return Err(de::Error::custom("JSON nested too deeply"));
        }
        match s.trim_start().as_bytes().first() {
            Some(b'{') => de::Deserializer::deserialize_map(
                &mut serde_json::Deserializer::from_str(s),
                Keys(depth),
            ),
            Some(b'[') => serde_json::from_str::<Vec<&RawValue>>(s)?
                .into_iter()
                .try_for_each(|v| check(v.get(), depth + 1)),
            _ => Ok(()),
        }
    }
    let raw: &RawValue = serde_json::from_slice(bytes)?;
    check(raw.get(), 0)?;
    Ok(serde_json::from_slice(bytes)?)
}

fn bytes(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "not a regular file: {}",
        path.display()
    );
    fs::read(path).with_context(|| format!("read {}", path.display()))
}

fn read<T: de::DeserializeOwned>(path: &Path) -> Result<T> {
    strict(&bytes(path)?).with_context(|| format!("parse {}", path.display()))
}

fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            ensure!(!m.is_symlink(), "symlink not supported: {}", path.display());
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("inspect {}", path.display())),
    }
}

fn safe_dir(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path)?.is_dir(),
        "not a regular directory: {}",
        path.display()
    );
    Ok(())
}

fn private_dir(path: &Path) -> Result<()> {
    if !exists(path)? {
        let parent = path.parent().context("missing private directory parent")?;
        private_dir(parent)?;
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => sync_dir(parent)?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e).with_context(|| format!("create {}", path.display())),
        }
    }
    safe_dir(path)
}

fn new_dir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .with_context(|| format!("create new directory {}", path.display()))?;
    sync_dir(path.parent().context("missing directory parent")?)
}

fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?
        .sync_all()
        .with_context(|| format!("sync directory {}", path.display()))
}

fn atomic(path: &Path, data: &[u8], exclusive: bool) -> Result<()> {
    let dir = path.parent().context("missing output parent")?;
    safe_dir(dir)?;
    let tmp = dir.join(format!(".crossoff-{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        if exclusive {
            fs::hard_link(&tmp, path)?; // atomic no-clobber publication on local filesystems
            fs::remove_file(&tmp)?;
        } else {
            fs::rename(&tmp, path)?;
        }
        sync_dir(dir)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.with_context(|| format!("write {}", path.display()))
}

fn json<T: Serialize>(path: &Path, value: &T, exclusive: bool) -> Result<()> {
    atomic(path, &serde_json::to_vec(value)?, exclusive)
}

fn existing(path: &Path) -> Result<PathBuf> {
    // Resolve aliases before overlap checks (macOS itself uses /var aliases).
    fs::canonicalize(path).with_context(|| format!("resolve {}", path.display()))
}

fn destination(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let name = path
        .file_name()
        .context("provide a new directory or file name")?;
    Ok(existing(path.parent().context("missing destination parent")?)?.join(name))
}

fn separate(a: &Path, b: &Path) -> Result<()> {
    ensure!(
        !a.starts_with(b) && !b.starts_with(a),
        "paths overlap: {} and {}",
        a.display(),
        b.display()
    );
    Ok(())
}

fn state_dir() -> Result<PathBuf> {
    let path = if let Some(path) = std::env::var_os("XDG_STATE_HOME").filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        ensure!(path.is_absolute(), "XDG_STATE_HOME must be absolute");
        path.join("crossoff")
    } else {
        dirs::home_dir()
            .context("cannot locate home directory")?
            .join(".local/state/crossoff")
    };
    // Canonicalize the existing prefix without creating anything. Check
    // prospective locations before a command creates its lock or backup.
    for prefix in path.ancestors() {
        if prefix.try_exists()? {
            let suffix = path.strip_prefix(prefix)?;
            ensure!(
                suffix
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                "invalid state path"
            );
            return Ok(existing(prefix)?.join(suffix));
        }
    }
    bail!("cannot resolve local state directory")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Seed {
    version: u8,
    id: Uuid,
    source: String,
    // Keep the original JSON values, including unknown historical metadata.
    data: Value,
    tombstones: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    predecessor: Option<Predecessor>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Predecessor {
    board: Uuid,
    inventory: BTreeMap<String, String>,
}

impl Seed {
    fn raw(root: &Path) -> Result<Vec<u8>> {
        safe_dir(root)?;
        let path = root.join("board.json");
        let raw = bytes(&path)
            .with_context(|| format!("shared board unavailable: {}", path.display()))?;
        for entry in fs::read_dir(root)? {
            let name = entry?.file_name();
            let name = name.to_string_lossy();
            if name != "board.json" && name.ends_with(".json") {
                bail!("unexpected board file {name}; check for sync conflict copies");
            }
        }
        Ok(raw)
    }

    fn load(root: &Path) -> Result<(Self, String)> {
        let raw = Self::raw(root)?;
        let seed: Self =
            strict(&raw).with_context(|| format!("parse {}/board.json", root.display()))?;
        ensure!(
            seed.version == VERSION && !seed.id.is_nil(),
            "unsupported shared board"
        );
        Ok((seed, digest(&raw)))
    }
}
