//! Build a versioned, local snapshot of paths found by the file walker.

use crate::{Filters, WalkOptions, search};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs::File;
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

#[derive(Serialize, Deserialize)]
struct Snapshot {
    format: String,
    version: u32,
    path_encoding: String,
    root: NativePath,
    built_at_unix_seconds: u64,
    policy: String,
    paths: Vec<NativePath>,
}

/// Create an index. Refuse existing destinations and incomplete scans.
/// The destination's parent must already exist.
pub fn write_index(root: &Path, destination: &Path) -> io::Result<usize> {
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
    if destination.symlink_metadata().is_ok() {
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
    let result = search(&root, &Filters::default(), &WalkOptions::default())?;
    if let Some((path, error)) = result.errors.first() {
        return Err(io::Error::new(
            error.kind(),
            format!("index not written: cannot scan {}: {error}", path.display()),
        ));
    }
    let paths = result
        .paths
        .iter()
        .map(|path: &PathBuf| {
            path.strip_prefix(&root)
                .map(|path| encode(path.as_os_str()))
                .map_err(io::Error::other)
        })
        .collect::<io::Result<Vec<_>>>()?;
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
    };
    let mut temporary = NamedTempFile::new_in(parent)?;
    {
        let mut output = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer(&mut output, &snapshot)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(destination)
        .map_err(|error| error.error)?;
    Ok(count)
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
    let root = decode(snapshot.root);
    if !root.is_absolute() {
        return Err(invalid_index("index root must be absolute"));
    }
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
