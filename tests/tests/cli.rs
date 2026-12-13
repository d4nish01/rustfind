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

    let output = rustfind(root, &["--name", "report", "--ext", ".pdf", "--json"])?;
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
    let normal = run(&["--ext", "tmp", "--json"])?;
    assert!(normal.status.success());
    let json: Value = serde_json::from_slice(&normal.stdout)?;
    let path = |suffix: &str| Path::new(".").join(suffix).to_string_lossy().into_owned();
    assert_eq!(
        json,
        serde_json::json!([
            {"path":path("keep.tmp")}, {"path":path("nested/show.tmp")}
        ])
    );
    let all = run(&["--ext", "tmp", "--json", "--no-ignore"])?;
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
