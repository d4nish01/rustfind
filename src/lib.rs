pub mod index;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use rayon::prelude::*;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
pub struct Filters {
    pub name: Option<String>,
    pub extension: Option<String>,
}

impl Filters {
    pub(crate) fn matches(&self, file_name: &OsStr) -> bool {
        self.name
            .as_deref()
            .is_none_or(|needle| file_name.to_string_lossy().contains(needle))
            && self.extension.as_deref().is_none_or(|expected| {
                let expected = expected.strip_prefix('.').unwrap_or(expected);
                Path::new(file_name)
                    .extension()
                    .and_then(OsStr::to_str)
                    .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
            })
    }
}

/// Traversal options. Defaults skip dotfiles, common build directories, and .gitignore matches.
#[derive(Debug, Default)]
pub struct WalkOptions {
    pub hidden: bool,
    pub include_build_dirs: bool,
    pub no_ignore: bool,
    pub max_depth: Option<usize>,
}

struct IgnoreRules {
    matcher: Gitignore,
    parent: Option<Arc<Self>>,
}

impl IgnoreRules {
    fn skips(&self, path: &Path, is_dir: bool) -> bool {
        let mut rules = Some(self);
        while let Some(rule) = rules {
            let status = rule.matcher.matched(path, is_dir);
            if !status.is_none() {
                return status.is_ignore();
            }
            rules = rule.parent.as_deref();
        }
        false
    }
}

struct Directory {
    path: PathBuf,
    rules: Option<Arc<IgnoreRules>>,
}

#[derive(Debug, Default)]
pub struct SearchResult {
    pub paths: Vec<PathBuf>,
    pub errors: Vec<(PathBuf, io::Error)>,
}

#[derive(Default)]
struct Batch {
    directories: Vec<Directory>,
    result: SearchResult,
}

impl Batch {
    #[inline]
    fn merge(mut self, mut other: Self) -> Self {
        self.directories.append(&mut other.directories);
        self.result.paths.append(&mut other.result.paths);
        self.result.errors.append(&mut other.result.errors);
        self
    }
}

fn is_hidden(file_name: &OsStr) -> bool {
    file_name.as_encoded_bytes().starts_with(b".")
}

fn is_build_dir(file_name: &OsStr) -> bool {
    matches!(
        file_name.to_str(),
        Some("target" | "node_modules" | "dist" | "build" | "__pycache__")
    )
}

#[inline]
fn scan_dir(dir: Directory, filters: &Filters, options: &WalkOptions) -> Batch {
    let mut batch = Batch::default();
    let Directory {
        path: directory,
        mut rules,
    } = dir;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) => {
            batch.result.errors.push((directory.to_owned(), error));
            return batch;
        }
    };
    if !options.no_ignore {
        let ignore_file = directory.join(".gitignore");
        // Git does not follow symbolic links to .gitignore files.
        match fs::symlink_metadata(&ignore_file) {
            Ok(metadata) if metadata.is_file() => {
                let mut builder = GitignoreBuilder::new(&directory);
                if let Some(error) = builder.add(&ignore_file) {
                    batch
                        .result
                        .errors
                        .push((ignore_file.clone(), io::Error::other(error)));
                }
                match builder.build() {
                    Ok(matcher) => {
                        rules = Some(Arc::new(IgnoreRules {
                            matcher,
                            parent: rules,
                        }))
                    }
                    Err(error) => batch
                        .result
                        .errors
                        .push((ignore_file, io::Error::other(error))),
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => batch.result.errors.push((ignore_file, error)),
        }
    }
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                batch.result.errors.push((directory.to_owned(), error));
                continue;
            }
        };
        let file_name = entry.file_name();
        if !options.hidden && is_hidden(&file_name) {
            continue;
        }
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) => {
                batch.result.errors.push((entry.path(), error));
                continue;
            }
        };
        let path = entry.path();
        if (kind.is_dir() && !options.include_build_dirs && is_build_dir(&file_name))
            || rules
                .as_ref()
                .is_some_and(|rule| rule.skips(&path, kind.is_dir()))
        {
            continue;
        }
        if kind.is_dir() {
            batch.directories.push(Directory {
                path,
                rules: rules.clone(),
            });
        } else if kind.is_file() && filters.matches(&file_name) {
            batch.result.paths.push(path);
        }
    }
    batch
}

/// Search regular files under `root`, without following symbolic links.
/// Root errors are fatal; errors encountered during the walk accompany partial results.
pub fn search(root: &Path, filters: &Filters, options: &WalkOptions) -> io::Result<SearchResult> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "search root must be a directory, not a file or a symbolic link",
        ));
    }

    let mut result = SearchResult::default();
    let mut frontier = vec![Directory {
        path: root.to_owned(),
        rules: None,
    }];
    let mut depth = 0;
    // Scan directories at the same depth concurrently, without growing the call stack.
    while !frontier.is_empty() && options.max_depth.is_none_or(|limit| depth < limit) {
        depth += 1;
        let mut batch = frontier
            .into_par_iter()
            .map(|directory| scan_dir(directory, filters, options))
            .reduce(Batch::default, Batch::merge);
        frontier = batch.directories;
        result.paths.append(&mut batch.result.paths);
        result.errors.append(&mut batch.result.errors);
    }
    result.paths.sort_unstable();
    result.errors.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}

/// Visit matching paths as each directory is scanned, without collecting or sorting them.
/// The visitor receives the matches found in one directory. Non-fatal walk errors are returned;
/// root errors are fatal. A visitor error stops the walk and is returned.
pub fn visit<F>(
    root: &Path,
    filters: &Filters,
    options: &WalkOptions,
    visit: &F,
) -> io::Result<Vec<(PathBuf, io::Error)>>
where
    F: Fn(&[PathBuf]) -> io::Result<()> + Sync,
{
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "search root must be a directory, not a file or a symbolic link",
        ));
    }
    let frontier = Mutex::new(vec![Directory {
        path: root.to_owned(),
        rules: None,
    }]);
    let errors = Mutex::new(Vec::new());
    let failure = Mutex::new(None);
    let stop = AtomicBool::new(false);
    let mut depth = 0;
    loop {
        let directories =
            std::mem::take(&mut *frontier.lock().unwrap_or_else(|error| error.into_inner()));
        if directories.is_empty() || options.max_depth.is_some_and(|limit| depth >= limit) {
            break;
        }
        depth += 1;
        directories.into_par_iter().for_each(|directory| {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Batch {
                directories,
                result,
            } = scan_dir(directory, filters, options);
            if !result.paths.is_empty()
                && let Err(error) = visit(&result.paths)
            {
                *failure.lock().unwrap_or_else(|error| error.into_inner()) = Some(error);
                stop.store(true, Ordering::Relaxed);
            }
            errors
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .extend(result.errors);
            frontier
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .extend(directories);
        });
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    if let Some(error) = failure
        .into_inner()
        .unwrap_or_else(|error| error.into_inner())
    {
        return Err(error);
    }
    Ok(errors
        .into_inner()
        .unwrap_or_else(|error| error.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_uses_a_case_sensitive_substring() {
        let filters = Filters {
            name: Some("report".into()),
            ..Filters::default()
        };
        assert!(filters.matches(OsStr::new("annual-report.txt")));
        assert!(!filters.matches(OsStr::new("AnnualReport.txt")));
    }

    #[test]
    fn both_filters_must_match_and_extension_ignores_ascii_case() {
        let filters = Filters {
            name: Some("report".into()),
            extension: Some(".PDF".into()),
        };
        assert!(filters.matches(OsStr::new("report.final.pdf")));
        assert!(!filters.matches(OsStr::new("report.pdf.txt")));
        assert!(!filters.matches(OsStr::new("invoice.PDF")));
        assert!(!filters.matches(OsStr::new("report")));
    }

    #[test]
    fn hidden_names_and_build_directories_are_distinct_rules() {
        assert!(is_hidden(OsStr::new(".draft")));
        assert!(!is_hidden(OsStr::new("notes.txt")));
        assert!(is_build_dir(OsStr::new("node_modules")));
        assert!(!is_build_dir(OsStr::new("node_modules.txt")));
    }
}
