//! Build a versioned, local snapshot of paths found by the file walker.

use crate::{Filters, WalkOptions, search};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;

pub const DEFAULT_INDEX: &str = ".rustfind-index.json";
const VERSION: u32 = 1;

#[cfg(unix)]
const PATH_ENCODING: &str = "unix-bytes";
#[cfg(windows)]
const PATH_ENCODING: &str = "windows-utf16";

#[cfg(unix)]
type NativePath = Vec<u8>;
#[cfg(windows)]
type NativePath = Vec<u16>;

#[cfg(unix)]
fn encode(path: &OsStr) -> NativePath {
    use std::os::unix::ffi::OsStrExt;
    path.as_bytes().to_vec()
}

#[cfg(windows)]
fn encode(path: &OsStr) -> NativePath {
    use std::os::windows::ffi::OsStrExt;
    path.encode_wide().collect()
}

#[cfg(unix)]
fn decode(path: NativePath) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(path).into()
}

#[cfg(windows)]
fn decode(path: NativePath) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(&path).into()
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    length: u64,
    modified: SystemTime,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    format: String,
    version: u32,
    path_encoding: String,
    root: NativePath,
    built_at_unix_seconds: u64,
    policy: String,
    paths: Vec<NativePath>,
    #[serde(default)]
    stamps: Option<Vec<Stamp>>,
}

/// Create an index. Refuse existing destinations and incomplete scans.
/// The destination's parent must already exist.
pub fn write_index(root: &Path, destination: &Path) -> io::Result<usize> {
    create_snapshot(root, destination, false)
}

/// Rebuild the recorded root and replace the snapshot only after a successful scan.
pub fn refresh_index(destination: &Path) -> io::Result<usize> {
    let snapshot = read_snapshot(destination)?;
    let root = snapshot_root(snapshot.root)?;
    create_snapshot(&root, destination, true)
}

fn create_snapshot(root: &Path, destination: &Path, replace: bool) -> io::Result<usize> {
    // Don't silently dereference a root symlink, consistent with the walk CLI.
    if !std::fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "index root must be a directory, not a symlink",
        ));
    }
    if destination.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "index destination must name a file",
        ));
    }
    if !replace && destination.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "index destination already exists; choose a new --index-file",
        ));
    }
    let root = root.canonicalize()?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = parent.canonicalize()?;
    if destination
        .file_name()
        .is_some_and(|name| !name.as_encoded_bytes().starts_with(b"."))
        && parent.starts_with(&root)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "put the index outside the tree or use a dot-prefixed filename",
        ));
    }
    let (paths, stamps) = observe(&root)?;
    let count = paths.len();
    let snapshot = Snapshot {
        format: "rustfind-index".into(),
        version: VERSION,
        path_encoding: PATH_ENCODING.into(),
        root: encode(root.as_os_str()),
        built_at_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs(),
        policy: "walk-default-v1".into(),
        paths,
        stamps: Some(stamps),
    };
    let mut temporary = NamedTempFile::new_in(parent)?;
    {
        let mut output = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer(&mut output, &snapshot)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    temporary.as_file().sync_all()?;
    if replace {
        temporary
            .persist(destination)
            .map_err(|error| error.error)?;
    } else {
        temporary
            .persist_noclobber(destination)
            .map_err(|error| error.error)?;
    }
    Ok(count)
}

fn observe(root: &Path) -> io::Result<(Vec<NativePath>, Vec<Stamp>)> {
    let result = search(root, &Filters::default(), &WalkOptions::default())?;
    if let Some((path, error)) = result.errors.first() {
        return Err(io::Error::new(
            error.kind(),
            format!("cannot scan {}: {error}", path.display()),
        ));
    }
    let mut paths = Vec::with_capacity(result.paths.len());
    let mut stamps = Vec::with_capacity(result.paths.len());
    for path in result.paths {
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() {
            return Err(io::Error::other(format!(
                "{} changed type during scan",
                path.display()
            )));
        }
        paths.push(encode(
            path.strip_prefix(root)
                .map_err(io::Error::other)?
                .as_os_str(),
        ));
        stamps.push(Stamp {
            length: metadata.len(),
            modified: metadata.modified()?,
        });
    }
    Ok((paths, stamps))
}

fn snapshot_root(path: NativePath) -> io::Result<PathBuf> {
    let root = decode(path);
    if root.is_absolute() {
        Ok(root)
    } else {
        Err(invalid_index("index root must be absolute"))
    }
}

/// What changed in the tree since the snapshot was written.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct CheckOutcome {
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
}

impl CheckOutcome {
    pub fn is_current(&self) -> bool {
        self.added == 0 && self.removed == 0 && self.modified == 0
    }
}

/// Compare eligible paths, sizes and modification times without reading file contents.
/// Legacy snapshots without metadata must be refreshed before they can be checked.
pub fn check_index(source: &Path) -> io::Result<CheckOutcome> {
    let snapshot = read_snapshot(source)?;
    let prior = snapshot
        .stamps
        .ok_or_else(|| invalid_index("snapshot has no metadata; refresh it first"))?;
    let root = snapshot_root(snapshot.root)?;
    let (paths, stamps) = observe(&root)?;
    let mut seen: HashMap<&NativePath, &Stamp> = snapshot.paths.iter().zip(prior.iter()).collect();
    let mut outcome = CheckOutcome::default();
    for (path, stamp) in paths.iter().zip(stamps.iter()) {
        match seen.remove(path) {
            None => outcome.added += 1,
            Some(previous) if previous != stamp => outcome.modified += 1,
            Some(_) => {}
        }
    }
    outcome.removed = seen.len();
    Ok(outcome)
}

fn invalid_index(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

fn read_snapshot(source: &Path) -> io::Result<Snapshot> {
    let snapshot: Snapshot = serde_json::from_reader(BufReader::new(File::open(source)?))?;
    if snapshot.format != "rustfind-index"
        || snapshot.version != VERSION
        || snapshot.path_encoding != PATH_ENCODING
        || snapshot.policy != "walk-default-v1"
    {
        return Err(invalid_index(
            "unsupported index format, version, path encoding or policy",
        ));
    }
    Ok(snapshot)
}

/// Match recorded paths without opening their files or visiting their directories.
pub fn query_index(
    source: &Path,
    filters: &Filters,
    max_depth: Option<usize>,
) -> io::Result<Vec<PathBuf>> {
    let snapshot = read_snapshot(source)?;
    let root = snapshot_root(snapshot.root)?;
    let mut result = Vec::new();
    for encoded in snapshot.paths {
        let path = decode(encoded);
        let mut depth = 0;
        for component in path.components() {
            if !matches!(component, Component::Normal(_)) {
                return Err(invalid_index("index contains an invalid relative path"));
            }
            depth += 1;
        }
        let name = path
            .file_name()
            .ok_or_else(|| invalid_index("index contains an empty path"))?;
        if max_depth.is_none_or(|limit| depth <= limit) && filters.matches(name) {
            result.push(root.join(path));
        }
    }
    Ok(result)
}
