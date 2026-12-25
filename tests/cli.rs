use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn rustfind(root: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_rustfind"))
        .arg(root)
        .args(args)
        .output()
}

#[test]
fn recursive_json_search_filters_sorts_and_ignores() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    for directory in [
        "z",
        "a",
        ".cache",
        "target",
        "node_modules",
        "dist",
        "build",
        "__pycache__",
    ] {
        fs::create_dir(root.join(directory))?;
        fs::write(root.join(directory).join("report.pdf"), "fixture")?;
    }
    for name in ["a/.report.pdf", "a/report.txt", "a/invoice.pdf"] {
        fs::write(root.join(name), "fixture")?;
    }
    fs::rename(root.join("z/report.pdf"), root.join("z/report.PDF"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("a"), root.join("linked"))?;

    let output = rustfind(
        root,
        &["--name", "report", "--ext", ".pdf", "--json", "--sort"],
    )?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        json,
        serde_json::json!([
            {"path":root.join("a/report.pdf").to_string_lossy()},
            {"path":root.join("z/report.PDF").to_string_lossy()}
        ])
    );
    Ok(())
}

#[test]
fn missing_root_fails_and_no_matches_succeeds() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let missing = rustfind(&tree.path().join("missing"), &["--json"])?;
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    assert!(!missing.stderr.is_empty());

    let empty = rustfind(tree.path(), &["--json"])?;
    assert!(empty.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&empty.stdout)?,
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn gitignore_negation_nested_rules_and_opt_out() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("nested"))?;
    fs::create_dir(root.join("ignored"))?;
    fs::write(root.join(".gitignore"), "*.tmp\n!keep.tmp\n/ignored/\n")?;
    fs::write(root.join("nested/.gitignore"), "!show.tmp\n")?;
    for name in [
        "drop.tmp",
        "keep.tmp",
        "nested/show.tmp",
        "ignored/keep.tmp",
    ] {
        fs::write(root.join(name), "fixture")?;
    }
    // Invoke from a relative root too, as the default CLI usage does.
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rustfind"))
            .current_dir(root)
            .args(args)
            .output()
    };
    let normal = run(&["--ext", "tmp", "--json", "--sort"])?;
    assert!(normal.status.success());
    let json: Value = serde_json::from_slice(&normal.stdout)?;
    let path = |suffix: &str| Path::new(".").join(suffix).to_string_lossy().into_owned();
    assert_eq!(
        json,
        serde_json::json!([
            {"path":path("keep.tmp")}, {"path":path("nested/show.tmp")}
        ])
    );
    let all = run(&["--ext", "tmp", "--json", "--no-ignore", "--sort"])?;
    assert!(all.status.success());
    let json: Vec<Value> = serde_json::from_slice(&all.stdout)?;
    assert_eq!(json.len(), 4);
    Ok(())
}

#[test]
fn independent_ignore_controls_depth_and_nul_output() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    fs::create_dir(root.join("target"))?;
    fs::write(root.join("target/file.txt"), "fixture")?;
    fs::write(root.join(".file.txt"), "fixture")?;
    let output = rustfind(
        root,
        &[
            "--hidden",
            "--include-build-dirs",
            "--max-depth",
            "1",
            "--null",
        ],
    )?;
    assert!(output.status.success());
    let mut expected = root
        .join(".file.txt")
        .to_string_lossy()
        .into_owned()
        .into_bytes();
    expected.push(0);
    assert_eq!(output.stdout, expected);
    let output = rustfind(root, &["--include-build-dirs", "--json"])?;
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout)?,
        serde_json::json!([
            {"path":root.join("target/file.txt").to_string_lossy()}
        ])
    );
    let conflicting = rustfind(root, &["--json", "--null"])?;
    assert!(!conflicting.status.success());
    Ok(())
}

#[test]
fn anchored_patterns_are_relative_to_their_own_ignore_file() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    fs::create_dir_all(root.join("a/deep"))?;
    fs::write(root.join("a/.gitignore"), "/root.txt\n")?;
    for file in ["root.txt", "a/root.txt", "a/deep/root.txt"] {
        fs::write(root.join(file), "fixture")?;
    }
    let output = rustfind(
        root,
        &["--name", "root", "--ext", "txt", "--json", "--sort"],
    )?;
    assert!(output.status.success());
    let actual: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        actual,
        serde_json::json!([
            {"path":root.join("a/deep/root.txt").to_string_lossy()},
            {"path":root.join("root.txt").to_string_lossy()}
        ])
    );
    let at_root = rustfind(root, &["--max-depth", "0", "--json"])?;
    assert!(at_root.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&at_root.stdout)?,
        serde_json::json!([])
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn nul_output_preserves_newlines_and_non_unicode_bytes() -> Result<(), Box<dyn Error>> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let tree = tempfile::tempdir()?;
    let file = tree.path().join(OsStr::from_bytes(b"line\nbreak-\xff.txt"));
    fs::write(&file, "fixture")?;
    let nul = rustfind(tree.path(), &["--name", "break", "--ext", "TXT", "--null"])?;
    assert!(nul.status.success());
    let mut expected = file.as_os_str().as_bytes().to_vec();
    expected.push(0);
    assert_eq!(nul.stdout, expected);
    let json = rustfind(tree.path(), &["--json"])?;
    assert!(json.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&json.stdout)?,
        serde_json::json!([
            {"path":file.to_string_lossy()}
        ])
    );
    Ok(())
}

#[test]
fn index_creates_versioned_snapshot_and_never_overwrites() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path().join("files");
    fs::create_dir_all(root.join("nested"))?;
    fs::create_dir(root.join("target"))?;
    for name in [
        "visible.txt",
        "nested/also.txt",
        "target/build.txt",
        ".hidden",
        "skip.tmp",
    ] {
        fs::write(root.join(name), "test data")?;
    }
    fs::write(root.join(".gitignore"), "*.tmp\n")?;
    let destination = tree.path().join("index.json");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_rustfind"))
            .arg("index")
            .arg(&root)
            .arg("--index-file")
            .arg(&destination)
            .output()
    };
    let first = run()?;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let bytes = fs::read(&destination)?;
    let snapshot: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(snapshot["format"], "rustfind-index");
    assert_eq!(snapshot["version"], 1);
    assert_eq!(snapshot["policy"], "walk-default-v1");
    assert!(snapshot["built_at_unix_seconds"].as_u64().is_some());
    #[cfg(unix)]
    {
        assert_eq!(snapshot["path_encoding"], "unix-bytes");
        assert_eq!(
            snapshot["paths"],
            serde_json::json!([b"nested/also.txt", b"visible.txt"])
        );
    }
    #[cfg(windows)]
    {
        assert_eq!(snapshot["path_encoding"], "windows-utf16");
        assert_eq!(
            snapshot["paths"],
            serde_json::json!([
                "nested\\also.txt".encode_utf16().collect::<Vec<_>>(),
                "visible.txt".encode_utf16().collect::<Vec<_>>()
            ])
        );
    }
    assert!(!run()?.status.success());
    assert_eq!(fs::read(destination)?, bytes);
    Ok(())
}

#[test]
fn index_does_not_create_a_snapshot_for_an_invalid_root() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let destination = tree.path().join("index.json");
    let output = Command::new(env!("CARGO_BIN_EXE_rustfind"))
        .arg("index")
        .arg(tree.path().join("missing"))
        .arg("--index-file")
        .arg(&destination)
        .output()?;
    assert!(!output.status.success());
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn query_reads_only_the_snapshot_and_applies_filters() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("data");
    fs::create_dir_all(root.join("nested"))?;
    for name in [
        "report.PDF",
        "nested/report.pdf",
        "report.txt",
        "invoice.pdf",
    ] {
        fs::write(root.join(name), "fixture")?;
    }
    let expected = root.canonicalize()?.join("report.PDF");
    let index = dir.path().join("snapshot.json");
    let binary = env!("CARGO_BIN_EXE_rustfind");
    assert!(
        Command::new(binary)
            .arg("index")
            .arg(&root)
            .arg("--index-file")
            .arg(&index)
            .output()?
            .status
            .success()
    );
    fs::remove_dir_all(root)?;
    let run = || {
        Command::new(binary)
            .args([
                "query",
                "report",
                "--ext",
                "pdf",
                "--max-depth",
                "1",
                "--json",
                "--index-file",
            ])
            .arg(&index)
            .output()
    };
    let out = run()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout)?,
        serde_json::json!([{"path":expected.to_string_lossy()}])
    );
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&index)?)?;
    snapshot["version"] = serde_json::json!(2);
    fs::write(&index, serde_json::to_vec(&snapshot)?)?;
    let out = run()?;
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    Ok(())
}

#[test]
fn refresh_updates_added_deleted_and_modified_paths() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("data");
    fs::create_dir(&root)?;
    fs::write(root.join("old.txt"), "old")?;
    let index = dir.path().join("paths.json");
    assert_eq!(rustfind::index::write_index(&root, &index)?, 1);
    assert!(rustfind::index::check_index(&index)?.is_current());
    fs::write(root.join("old.txt"), "longer content")?;
    let outcome = rustfind::index::check_index(&index)?;
    assert_eq!(
        (outcome.added, outcome.removed, outcome.modified),
        (0, 0, 1)
    );
    assert_eq!(rustfind::index::refresh_index(&index)?, 1);
    assert!(rustfind::index::check_index(&index)?.is_current());
    fs::write(root.join("new.txt"), "new")?;
    let outcome = rustfind::index::check_index(&index)?;
    assert_eq!(
        (outcome.added, outcome.removed, outcome.modified),
        (1, 0, 0)
    );
    assert_eq!(rustfind::index::refresh_index(&index)?, 2);
    fs::remove_file(root.join("old.txt"))?;
    let outcome = rustfind::index::check_index(&index)?;
    assert_eq!(
        (outcome.added, outcome.removed, outcome.modified),
        (0, 1, 0)
    );
    assert_eq!(rustfind::index::refresh_index(&index)?, 1);
    assert!(rustfind::index::check_index(&index)?.is_current());
    let saved = fs::read(&index)?;
    fs::remove_dir_all(root)?;
    assert!(rustfind::index::refresh_index(&index).is_err());
    assert_eq!(fs::read(&index)?, saved);
    Ok(())
}

#[test]
fn unsorted_output_streams_the_same_matches() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    for directory in ["one", "two", "three"] {
        fs::create_dir(root.join(directory))?;
        for file in ["a.txt", "b.txt"] {
            fs::write(root.join(directory).join(file), "fixture")?;
        }
    }
    let mut sorted: Vec<String> = serde_json::from_slice::<Vec<Value>>(
        &rustfind(root, &["--ext", "txt", "--json", "--sort"])?.stdout,
    )?
    .iter()
    .map(|entry| entry["path"].as_str().unwrap_or_default().to_owned())
    .collect();
    assert_eq!(sorted.len(), 6);
    sorted.sort();
    let streamed = rustfind(root, &["--ext", "txt", "--json"])?;
    assert!(
        streamed.status.success(),
        "{}",
        String::from_utf8_lossy(&streamed.stderr)
    );
    let mut actual: Vec<String> = serde_json::from_slice::<Vec<Value>>(&streamed.stdout)?
        .iter()
        .map(|entry| entry["path"].as_str().unwrap_or_default().to_owned())
        .collect();
    actual.sort();
    assert_eq!(actual, sorted);
    let nul = rustfind(root, &["--ext", "txt", "--null"])?;
    assert!(nul.status.success());
    assert_eq!(nul.stdout.iter().filter(|byte| **byte == 0).count(), 6);
    let empty = rustfind(&root.join("one"), &["--name", "absent", "--json"])?;
    assert_eq!(
        serde_json::from_slice::<Value>(&empty.stdout)?,
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn check_reports_counts_and_json() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("data");
    fs::create_dir(&root)?;
    fs::write(root.join("kept.txt"), "one")?;
    fs::write(root.join("gone.txt"), "two")?;
    let index = dir.path().join("paths.json");
    assert_eq!(rustfind::index::write_index(&root, &index)?, 2);
    let binary = env!("CARGO_BIN_EXE_rustfind");
    let run = || {
        Command::new(binary)
            .args(["check", "--json", "--index-file"])
            .arg(&index)
            .output()
    };
    let fresh = run()?;
    assert!(
        fresh.status.success(),
        "{}",
        String::from_utf8_lossy(&fresh.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fresh.stdout)?,
        serde_json::json!({"status": "current", "added": 0, "removed": 0, "modified": 0})
    );
    fs::remove_file(root.join("gone.txt"))?;
    fs::write(root.join("kept.txt"), "one and a half")?;
    fs::write(root.join("fresh.txt"), "three")?;
    let stale = run()?;
    assert!(!stale.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&stale.stdout)?,
        serde_json::json!({"status": "stale", "added": 1, "removed": 1, "modified": 1})
    );
    let plain = Command::new(binary)
        .args(["check", "--index-file"])
        .arg(&index)
        .output()?;
    assert_eq!(
        String::from_utf8_lossy(&plain.stdout).trim(),
        "stale: 1 added, 1 removed, 1 modified"
    );
    Ok(())
}

#[test]
fn count_reports_matches_without_listing_them() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    fs::create_dir(root.join("sub"))?;
    for name in ["a.txt", "b.md", "sub/c.txt", "sub/d.txt"] {
        fs::write(root.join(name), "fixture")?;
    }

    let counted = rustfind(root, &["--ext", "txt", "--count"])?;
    assert!(
        counted.status.success(),
        "{}",
        String::from_utf8_lossy(&counted.stderr)
    );
    assert_eq!(String::from_utf8(counted.stdout)?, "3\n");

    // Sorting collects first, counting streams: both must agree.
    let sorted = rustfind(root, &["--ext", "txt", "--count", "--sort"])?;
    assert_eq!(String::from_utf8(sorted.stdout)?, "3\n");

    let none = rustfind(root, &["--name", "missing", "--count"])?;
    assert!(none.status.success());
    assert_eq!(String::from_utf8(none.stdout)?, "0\n");
    Ok(())
}

#[test]
fn count_rejects_the_path_output_flags() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    for flag in ["--json", "--null"] {
        let output = rustfind(tree.path(), &["--count", flag])?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with"));
    }
    Ok(())
}

#[test]
fn query_can_count_the_recorded_paths() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("data");
    fs::create_dir_all(root.join("nested"))?;
    for name in [
        "report.PDF",
        "nested/report.pdf",
        "report.txt",
        "invoice.pdf",
    ] {
        fs::write(root.join(name), "fixture")?;
    }
    let index = dir.path().join("snapshot.json");
    let binary = env!("CARGO_BIN_EXE_rustfind");
    assert!(
        Command::new(binary)
            .arg("index")
            .arg(&root)
            .arg("--index-file")
            .arg(&index)
            .output()?
            .status
            .success()
    );

    let output = Command::new(binary)
        .args(["query", "report", "--count", "--index-file"])
        .arg(&index)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout)?, "3\n");
    Ok(())
}

#[test]
fn size_bounds_are_inclusive_and_compose_with_the_name_filter() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    fs::write(root.join("tiny.txt"), "ab")?;
    fs::write(root.join("exact.txt"), "0123456789")?;
    fs::write(root.join("big.txt"), "x".repeat(100))?;

    // Both bounds are inclusive, so the 10-byte file is inside a 10..=10 window.
    let exact = rustfind(root, &["--min-size", "10", "--max-size", "10", "--count"])?;
    assert!(
        exact.status.success(),
        "{}",
        String::from_utf8_lossy(&exact.stderr)
    );
    assert_eq!(String::from_utf8(exact.stdout)?, "1\n");

    // Each bound works on its own.
    let at_least = rustfind(root, &["--min-size", "10", "--count"])?;
    assert_eq!(String::from_utf8(at_least.stdout)?, "2\n");
    let at_most = rustfind(root, &["--max-size", "10", "--count"])?;
    assert_eq!(String::from_utf8(at_most.stdout)?, "2\n");

    // A window that excludes the smallest and the largest file leaves one.
    let window = rustfind(root, &["--min-size", "3", "--max-size", "99", "--count"])?;
    assert_eq!(String::from_utf8(window.stdout)?, "1\n");

    // Size and name filters apply together.
    let named_in = rustfind(root, &["--name", "big", "--min-size", "50", "--count"])?;
    assert_eq!(String::from_utf8(named_in.stdout)?, "1\n");
    let named_out = rustfind(root, &["--name", "big", "--max-size", "50", "--count"])?;
    assert_eq!(String::from_utf8(named_out.stdout)?, "0\n");
    Ok(())
}

#[test]
fn exclude_skips_matching_files_and_prunes_matching_directories() -> Result<(), Box<dyn Error>> {
    let tree = tempfile::tempdir()?;
    let root = tree.path();
    for name in [
        "keep.txt",
        "skip.tmp",
        "logs/app.log",
        "logs/deep/error.log",
        "src/main.rs",
    ] {
        if let Some(parent) = Path::new(name).parent() {
            fs::create_dir_all(root.join(parent))?;
        }
        fs::write(root.join(name), "fixture")?;
    }

    let all = rustfind(root, &["--count"])?;
    assert_eq!(String::from_utf8(all.stdout)?, "5\n");

    // A file glob drops only the files it matches.
    let no_tmp = rustfind(root, &["--exclude", "*.tmp", "--count"])?;
    assert_eq!(String::from_utf8(no_tmp.stdout)?, "4\n");

    // Naming a directory prunes everything below it, not just the directory.
    let no_logs = rustfind(root, &["--exclude", "logs", "--count"])?;
    assert_eq!(String::from_utf8(no_logs.stdout)?, "3\n");

    // The flag is repeatable and the patterns combine.
    let both = rustfind(
        root,
        &["--exclude", "*.tmp", "--exclude", "logs", "--count"],
    )?;
    assert_eq!(String::from_utf8(both.stdout)?, "2\n");

    // An invalid glob is reported as a usage error rather than ignored.
    let invalid = rustfind(root, &["--exclude", "a[b", "--count"])?;
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("glob"));
    Ok(())
}
