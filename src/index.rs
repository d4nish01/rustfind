//! Build a versioned, local snapshot of paths found by the file walker.

use crate::{Filters, WalkOptions, search};
use serde::Serialize;
use std::ffi::OsStr;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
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

#[derive(Serialize)]
struct Snapshot {
    format: &'static str,
    version: u32,
    path_encoding: &'static str,
    root: NativePath,
    built_at_unix_seconds: u64,
    policy: &'static str,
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
        format: "rustfind-index",
        version: VERSION,
        path_encoding: PATH_ENCODING,
        root: encode(root.as_os_str()),
        built_at_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs(),
        policy: "walk-default-v1",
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
