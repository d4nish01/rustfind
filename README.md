# rustfind

A Rust command-line tool for finding files by name and extension. It walks a directory tree in parallel with Rayon and can print paths or JSON.

## Build and run

Install stable Rust and Cargo, then run from the repository root:

```sh
cargo build --locked
cargo test --locked
cargo run --locked -- . --name report --ext pdf
cargo run --locked -- ./src --ext rs --json
```

## Usage

```console
$ cargo run --quiet --locked -- ./src --ext rs --json
[{"path":"./src/lib.rs"},{"path":"./src/main.rs"}]
```

| Argument | Behavior |
| --- | --- |
| `[ROOT]` | Directory to search; defaults to `.`. |
| `--name <TEXT>` | Case-sensitive substring of the filename. |
| `--ext <EXT>` | Final extension, ignoring ASCII case and an optional leading dot. |
| `--max-depth <N>` | Depth from the root. `0` finds no files, `1` searches only direct children. |
| `--hidden` | Include dotfiles and hidden directories. |
| `--include-build-dirs` | Do not automatically prune common build directories. |
| `--no-ignore` | Do not load `.gitignore` rules. |
| `--json` | Output a JSON array. |
| `--null` | Output NUL-separated paths; cannot be combined with `--json`. |
| `--help` / `--version` | Show usage or the version. |

When both filename filters are set, a file must match both.

## Search defaults and controls

- Dotfiles and directories starting with `.` are skipped; `--hidden` includes them.
- Directories named `target`, `node_modules`, `dist`, `build`, or `__pycache__` are skipped; `--include-build-dirs` includes them unless an ignore rule still applies.
- `.gitignore` files are read from the search root downward. Nested rules take precedence; negation can restore a file in a visited directory, but not descendants of a pruned directory. `--no-ignore` disables only `.gitignore` rules. Global Git excludes and rules above the search root are not read. Ignore rules apply whether or not files are tracked by Git.
- `--max-depth 1` searches direct children only. Symlinks are not followed. The explicitly requested root is searched even if its name would normally be ignored.

Results are sorted by path. `--json` prints an array of `{ "path": "..." }` objects, and `--null` separates plain paths with NUL bytes for shell pipelines. JSON and ordinary text use replacement characters for non-Unicode paths; on Unix, `--null` preserves the original path bytes. Unreadable entries are reported on stderr. If any could not be read, results may be partial and the exit code is nonzero. No matches is a successful search.

## Internals

`src/lib.rs` owns matching and traversal. It scans directories at each depth in parallel with Rayon, shares inherited ignore matchers across sibling scans, and sorts findings before returning. `src/main.rs` parses CLI flags, formats results and turns errors into exit status. `tests/cli.rs` runs the built executable against temporary directory trees.

## Measure on your machine

```sh
cargo build --release --locked
python3 scripts/benchmark.py --dirs 100 --files-per-dir 100 --runs 5
```

The script generates and cleans up its own test tree, checks that the first run finds every file, then reports a median and individual warm-cache timings. It measures end-to-end CLI time, including process startup, matching, sorting and JSON serialization. It excludes fixture creation and does not compare against another tool. Use `--binary` to point to a different release build (including an `.exe` on Windows). Record your machine, filesystem, fixture size and command alongside any result.

## Roadmap

Not built: custom ignore files or glob filters, content search, and a desktop UI. No benchmark results are claimed here. The build and tests were verified on Linux; other platforms have not been tested here.

Design references: [fd](https://github.com/sharkdp/fd) and [ripgrep](https://github.com/BurntSushi/ripgrep) for CLI conventions, and the [Git ignore documentation](https://git-scm.com/docs/gitignore) for matching behavior. The traversal and CLI implementation are original to this repository; ignore pattern parsing uses the Rust `ignore` crate.

Built from scratch with AI assistance.
