use clap::{Parser, Subcommand};
use rustfind::index::{DEFAULT_INDEX, check_index, query_index, refresh_index, write_index};
use rustfind::{Filters, WalkOptions, search};
use serde::Serialize;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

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
    if let Some(Command::Check { index_file }) = args.command {
        let fresh = check_index(&index_file)?;
        writeln!(
            io::stdout().lock(),
            "{}",
            if fresh { "current" } else { "stale" }
        )?;
        return Ok(fresh);
    }
    if let Some(Command::Query {
        pattern,
        index_file,
        extension,
        max_depth,
        json,
        null,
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
        print_paths(paths, json, null)?;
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
    let result = search(&args.root, &filters, &options).map_err(|error| {
        io::Error::new(error.kind(), format!("{}: {error}", args.root.display()))
    })?;
    for (path, error) in &result.errors {
        eprintln!("rustfind: {}: {error}", path.display());
    }
    print_paths(result.paths, args.json, args.null)?;
    Ok(result.errors.is_empty())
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
