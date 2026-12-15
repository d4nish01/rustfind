use clap::{Parser, Subcommand};
use rustfind::index::{DEFAULT_INDEX, check_index, query_index, refresh_index, write_index};
use rustfind::{Filters, WalkOptions, search, visit};
use serde::Serialize;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// Directory to search
    #[arg(default_value = ".")]
    root: PathBuf,
    /// Match a case-sensitive substring of the filename
    #[arg(long)]
    name: Option<String>,
    /// Match the final extension, with or without a leading dot
    #[arg(long = "ext")]
    extension: Option<String>,
    /// Print a JSON array instead of one path per line
    #[arg(long)]
    json: bool,
    /// Separate plain-text paths with NUL bytes instead of newlines
    #[arg(long, conflicts_with = "json")]
    null: bool,
    /// Include dotfiles and hidden directories
    #[arg(long)]
    hidden: bool,
    /// Include common build directories
    #[arg(long)]
    include_build_dirs: bool,
    /// Do not read .gitignore files
    #[arg(long)]
    no_ignore: bool,
    /// Limit traversal depth (1 searches only direct children)
    #[arg(long)]
    max_depth: Option<usize>,
    /// Collect every match and sort by path before printing
    #[arg(long)]
    sort: bool,
    /// Print how many files matched instead of their paths
    #[arg(long, conflicts_with_all = ["json", "null"])]
    count: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Write a versioned path snapshot to disk
    Index {
        /// Directory to index
        root: PathBuf,
        /// New index file to create (its parent must exist)
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
    },
    /// Rebuild the existing index using its recorded root
    Refresh {
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
    },
    /// Check the snapshot against current paths and file metadata
    Check {
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
        /// Report the counts as JSON instead of a sentence
        #[arg(long)]
        json: bool,
    },
    /// Search the recorded snapshot without walking the filesystem
    Query {
        /// Case-sensitive substring of the filename
        pattern: String,
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
        #[arg(long = "ext")]
        extension: Option<String>,
        #[arg(long)]
        max_depth: Option<usize>,
        #[arg(long)]
        json: bool,
        #[arg(long, conflicts_with = "json")]
        null: bool,
        /// Print how many recorded paths matched instead of the paths
        #[arg(long, conflicts_with_all = ["json", "null"])]
        count: bool,
    },
}

#[derive(Serialize)]
struct Match {
    path: String,
}

fn run(args: Args) -> Result<bool, Box<dyn std::error::Error>> {
    if let Some(Command::Index { root, index_file }) = args.command {
        let count = write_index(&root, &index_file).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", index_file.display()))
        })?;
        writeln!(
            io::stdout().lock(),
            "Indexed {count} files into {}",
            index_file.display()
        )?;
        return Ok(true);
    }
    if let Some(Command::Refresh { index_file }) = args.command {
        let count = refresh_index(&index_file)?;
        writeln!(
            io::stdout().lock(),
            "Refreshed {count} files in {}",
            index_file.display()
        )?;
        return Ok(true);
    }
    if let Some(Command::Check { index_file, json }) = args.command {
        let outcome = check_index(&index_file)?;
        let current = outcome.is_current();
        let mut out = io::BufWriter::new(io::stdout().lock());
        if json {
            serde_json::to_writer(
                &mut out,
                &serde_json::json!({
                    "status": if current { "current" } else { "stale" },
                    "added": outcome.added,
                    "removed": outcome.removed,
                    "modified": outcome.modified,
                }),
            )?;
            writeln!(out)?;
        } else if current {
            writeln!(out, "current")?;
        } else {
            writeln!(
                out,
                "stale: {} added, {} removed, {} modified",
                outcome.added, outcome.removed, outcome.modified
            )?;
        }
        out.flush()?;
        return Ok(current);
    }
    if let Some(Command::Query {
        pattern,
        index_file,
        extension,
        max_depth,
        json,
        null,
        count,
    }) = args.command
    {
        let paths = query_index(
            &index_file,
            &Filters {
                name: Some(pattern),
                extension,
            },
            max_depth,
        )
        .map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", index_file.display()))
        })?;
        if count {
            print_count(paths.len())?;
        } else {
            print_paths(paths, json, null)?;
        }
        return Ok(true);
    }
    let filters = Filters {
        name: args.name,
        extension: args.extension,
    };
    let options = WalkOptions {
        hidden: args.hidden,
        include_build_dirs: args.include_build_dirs,
        no_ignore: args.no_ignore,
        max_depth: args.max_depth,
    };
    if args.sort {
        let result = search(&args.root, &filters, &options).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", args.root.display()))
        })?;
        for (path, error) in &result.errors {
            eprintln!("rustfind: {}: {error}", path.display());
        }
        if args.count {
            print_count(result.paths.len())?;
        } else {
            print_paths(result.paths, args.json, args.null)?;
        }
        return Ok(result.errors.is_empty());
    }
    let printer = Printer::new(args.json, args.null, args.count);
    let errors =
        visit(&args.root, &filters, &options, &|paths| printer.emit(paths)).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", args.root.display()))
        })?;
    printer.finish()?;
    for (path, error) in &errors {
        eprintln!("rustfind: {}: {error}", path.display());
    }
    Ok(errors.is_empty())
}

/// Write matches as they arrive, keeping JSON syntactically valid.
struct Printer {
    out: Mutex<io::BufWriter<io::Stdout>>,
    written: AtomicBool,
    json: bool,
    null: bool,
    count: bool,
    matches: AtomicUsize,
}

impl Printer {
    fn new(json: bool, null: bool, count: bool) -> Self {
        Self {
            out: Mutex::new(io::BufWriter::new(io::stdout())),
            written: AtomicBool::new(false),
            json,
            null,
            count,
            matches: AtomicUsize::new(0),
        }
    }

    fn emit(&self, paths: &[PathBuf]) -> io::Result<()> {
        // Counting never needs the paths, so nothing is written until the walk ends.
        if self.count {
            self.matches.fetch_add(paths.len(), Ordering::Relaxed);
            return Ok(());
        }
        let mut out = self.out.lock().unwrap_or_else(|error| error.into_inner());
        for path in paths {
            if self.json {
                out.write_all(if self.written.swap(true, Ordering::Relaxed) {
                    b","
                } else {
                    b"["
                })?;
                serde_json::to_writer(
                    &mut *out,
                    &Match {
                        path: path.to_string_lossy().into_owned(),
                    },
                )?;
            } else if self.null {
                #[cfg(unix)]
                out.write_all(path.as_os_str().as_encoded_bytes())?;
                #[cfg(not(unix))]
                write!(out, "{}", path.display())?;
                out.write_all(b"\0")?;
            } else {
                writeln!(out, "{}", path.display())?;
            }
        }
        Ok(())
    }

    fn finish(&self) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(|error| error.into_inner());
        if self.count {
            writeln!(out, "{}", self.matches.load(Ordering::Relaxed))?;
        } else if self.json {
            out.write_all(if self.written.swap(true, Ordering::Relaxed) {
                b"]\n"
use rustfind::index::{DEFAULT_INDEX, check_index, query_index, refresh_index, write_index};
use rustfind::{Filters, WalkOptions, search, visit};
use serde::Serialize;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// Directory to search
    #[arg(default_value = ".")]
    root: PathBuf,
    /// Match a case-sensitive substring of the filename
    #[arg(long)]
    name: Option<String>,
    /// Match the final extension, with or without a leading dot
    #[arg(long = "ext")]
    extension: Option<String>,
    /// Print a JSON array instead of one path per line
    #[arg(long)]
    json: bool,
    /// Separate plain-text paths with NUL bytes instead of newlines
    #[arg(long, conflicts_with = "json")]
    null: bool,
    /// Include dotfiles and hidden directories
    #[arg(long)]
    hidden: bool,
    /// Include common build directories
    #[arg(long)]
    include_build_dirs: bool,
    /// Do not read .gitignore files
    #[arg(long)]
    no_ignore: bool,
    /// Limit traversal depth (1 searches only direct children)
    #[arg(long)]
    max_depth: Option<usize>,
    /// Collect every match and sort by path before printing
    #[arg(long)]
    sort: bool,
    /// Print how many files matched instead of their paths
    #[arg(long, conflicts_with_all = ["json", "null"])]
    count: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Write a versioned path snapshot to disk
    Index {
        /// Directory to index
        root: PathBuf,
        /// New index file to create (its parent must exist)
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
    },
    /// Rebuild the existing index using its recorded root
    Refresh {
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
    },
    /// Check the snapshot against current paths and file metadata
    Check {
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
        /// Report the counts as JSON instead of a sentence
        #[arg(long)]
        json: bool,
    },
    /// Search the recorded snapshot without walking the filesystem
    Query {
        /// Case-sensitive substring of the filename
        pattern: String,
        #[arg(long, default_value = DEFAULT_INDEX)]
        index_file: PathBuf,
        #[arg(long = "ext")]
        extension: Option<String>,
        #[arg(long)]
        max_depth: Option<usize>,
        #[arg(long)]
        json: bool,
        #[arg(long, conflicts_with = "json")]
        null: bool,
        /// Print how many recorded paths matched instead of the paths
        #[arg(long, conflicts_with_all = ["json", "null"])]
        count: bool,
    },
}

#[derive(Serialize)]
struct Match {
    path: String,
}

fn run(args: Args) -> Result<bool, Box<dyn std::error::Error>> {
    if let Some(Command::Index { root, index_file }) = args.command {
        let count = write_index(&root, &index_file).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", index_file.display()))
        })?;
        writeln!(
            io::stdout().lock(),
            "Indexed {count} files into {}",
            index_file.display()
        )?;
        return Ok(true);
    }
    if let Some(Command::Refresh { index_file }) = args.command {
        let count = refresh_index(&index_file)?;
        writeln!(
            io::stdout().lock(),
            "Refreshed {count} files in {}",
            index_file.display()
        )?;
        return Ok(true);
    }
    if let Some(Command::Check { index_file, json }) = args.command {
        let outcome = check_index(&index_file)?;
        let current = outcome.is_current();
        let mut out = io::BufWriter::new(io::stdout().lock());
        if json {
            serde_json::to_writer(
                &mut out,
                &serde_json::json!({
                    "status": if current { "current" } else { "stale" },
                    "added": outcome.added,
                    "removed": outcome.removed,
                    "modified": outcome.modified,
                }),
            )?;
            writeln!(out)?;
        } else if current {
            writeln!(out, "current")?;
        } else {
            writeln!(
                out,
                "stale: {} added, {} removed, {} modified",
                outcome.added, outcome.removed, outcome.modified
            )?;
        }
        out.flush()?;
        return Ok(current);
    }
    if let Some(Command::Query {
        pattern,
        index_file,
        extension,
        max_depth,
        json,
        null,
        count,
    }) = args.command
    {
        let paths = query_index(
            &index_file,
            &Filters {
                name: Some(pattern),
                extension,
            },
            max_depth,
        )
        .map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", index_file.display()))
        })?;
        if count {
            print_count(paths.len())?;
        } else {
            print_paths(paths, json, null)?;
        }
        return Ok(true);
    }
    let filters = Filters {
        name: args.name,
        extension: args.extension,
    };
    let options = WalkOptions {
        hidden: args.hidden,
        include_build_dirs: args.include_build_dirs,
        no_ignore: args.no_ignore,
        max_depth: args.max_depth,
    };
    if args.sort {
        let result = search(&args.root, &filters, &options).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", args.root.display()))
        })?;
        for (path, error) in &result.errors {
            eprintln!("rustfind: {}: {error}", path.display());
        }
        if args.count {
            print_count(result.paths.len())?;
        } else {
            print_paths(result.paths, args.json, args.null)?;
        }
        return Ok(result.errors.is_empty());
    }
    let printer = Printer::new(args.json, args.null, args.count);
    let errors =
        visit(&args.root, &filters, &options, &|paths| printer.emit(paths)).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", args.root.display()))
        })?;
    printer.finish()?;
    for (path, error) in &errors {
        eprintln!("rustfind: {}: {error}", path.display());
    }
    Ok(errors.is_empty())
}

/// Write matches as they arrive, keeping JSON syntactically valid.
struct Printer {
    out: Mutex<io::BufWriter<io::Stdout>>,
    written: AtomicBool,
    json: bool,
    null: bool,
    count: bool,
    matches: AtomicUsize,
}

impl Printer {
    fn new(json: bool, null: bool, count: bool) -> Self {
        Self {
            out: Mutex::new(io::BufWriter::new(io::stdout())),
            written: AtomicBool::new(false),
            json,
            null,
            count,
            matches: AtomicUsize::new(0),
        }
    }

    fn emit(&self, paths: &[PathBuf]) -> io::Result<()> {
        // Counting never needs the paths, so nothing is written until the walk ends.
        if self.count {
            self.matches.fetch_add(paths.len(), Ordering::Relaxed);
            return Ok(());
        }
        let mut out = self.out.lock().unwrap_or_else(|error| error.into_inner());
        for path in paths {
            if self.json {
                out.write_all(if self.written.swap(true, Ordering::Relaxed) {
                    b","
                } else {
                    b"["
                })?;
                serde_json::to_writer(
                    &mut *out,
                    &Match {
                        path: path.to_string_lossy().into_owned(),
                    },
                )?;
            } else if self.null {
                #[cfg(unix)]
                out.write_all(path.as_os_str().as_encoded_bytes())?;
                #[cfg(not(unix))]
                write!(out, "{}", path.display())?;
                out.write_all(b"\0")?;
            } else {
                writeln!(out, "{}", path.display())?;
            }
        }
        Ok(())
    }

    fn finish(&self) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(|error| error.into_inner());
        if self.count {
            writeln!(out, "{}", self.matches.load(Ordering::Relaxed))?;
        } else if self.json {
            out.write_all(if self.written.swap(true, Ordering::Relaxed) {
                b"]\n"
            } else {
                b"[]\n"
            })?;
        }
        out.flush()
    }
}

fn print_count(count: usize) -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "{count}")?;
    out.flush()
}

fn print_paths(
    paths: Vec<PathBuf>,
    json: bool,
    null: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    if json {
        let matches: Vec<_> = paths
            .iter()
            .map(|path| Match {
                path: path.to_string_lossy().into_owned(),
            })
            .collect();
        serde_json::to_writer(&mut out, &matches)?;
        writeln!(out)?;
    } else {
        for path in paths {
            if null {
                #[cfg(unix)]
                out.write_all(path.as_os_str().as_encoded_bytes())?;
                #[cfg(not(unix))]
                write!(out, "{}", path.display())?;
                out.write_all(b"\0")?;
            } else {
                writeln!(out, "{}", path.display())?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("rustfind: {error}");
            ExitCode::FAILURE
        }
    }
    }
