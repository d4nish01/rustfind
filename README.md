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
| `--sort` | Collect every match and sort by path before printing. |
| `--count` | Print how many files matched instead of their paths; cannot be combined with `--json` or `--null`. |
| `--min-size <BYTES>` | Only report files of at least this many bytes; the bound is inclusive. |
| `--max-size <BYTES>` | Only report files of at most this many bytes; the bound is inclusive. |
| `--exclude <GLOB>` | Skip paths matching a glob; repeat the flag for more than one pattern. A directory match prunes everything below it. |
| `--help` / `--version` | Show usage or the version. |

When both filename filters are set, a file must match both. `--min-size` and `--max-size` take plain byte counts, apply to regular files only, and can be used together to select a size window; a file of exactly the bound is included on either side. `--exclude` uses the same glob syntax as `.gitignore`, so `*.tmp` matches at any depth and naming a directory such as `logs` removes the whole subtree; an invalid pattern is a usage error rather than a silent no-op.

```console
$ cargo run --quiet --locked -- ./src --ext rs --count
3
```

`--count` prints one number and nothing else, so a script can read it directly instead of piping paths through `wc -l`. It counts during the walk instead of collecting paths first, and `--sort --count` reports the same total. `query` accepts `--count` too, counting the recorded paths that match.

## Search defaults and controls

- Dotfiles and directories starting with `.` are skipped; `--hidden` includes them.
- Directories named `target`, `node_modules`, `dist`, `build`, or `__pycache__` are skipped; `--include-build-dirs` includes them unless an ignore rule still applies.
- `.gitignore` files are read from the search root downward. Nested rules take precedence; negation can restore a file in a visited directory, but not descendants of a pruned directory. `--no-ignore` disables only `.gitignore` rules. Global Git excludes and rules above the search root are not read. Ignore rules apply whether or not files are tracked by Git.
- `--max-depth 1` searches direct children only. Symlinks are not followed. The explicitly requested root is searched even if its name would normally be ignored.

Matches are printed as each directory is scanned, so the default order is not sorted and can differ between runs. Pass `--sort` to collect everything and sort by path when you need a stable order. `--json` prints an array of `{ "path": "..." }` objects, and `--null` separates plain paths with NUL bytes for shell pipelines. JSON and ordinary text use replacement characters for non-Unicode paths; on Unix, `--null` preserves the original path bytes. Unreadable entries are reported on stderr. If any could not be read, results may be partial and the exit code is nonzero. No matches is a successful search.

## Internals

`src/lib.rs` owns matching and traversal. It scans directories at each depth in parallel with Rayon and shares inherited ignore matchers across sibling scans. `visit` hands each directory's matches to the printer as soon as they are found; `search` collects and sorts them for `--sort` and the index writer. `src/main.rs` parses CLI flags, formats results and turns errors into exit status. `tests/cli.rs` runs the built executable against temporary directory trees.

## Measure on your machine

```sh
cargo build --release --locked
python3 scripts/benchmark.py --dirs 100 --files-per-dir 100 --runs 5
```

The script generates and cleans up its own test tree, checks that the first run finds every file, then reports a median and individual warm-cache timings. It measures end-to-end CLI time, including process startup, matching and JSON serialization; pass `--sort` to include sorting. It excludes fixture creation and does not compare against another tool. Use `--binary` to point to a different release build (including an `.exe` on Windows). Record your machine, filesystem, fixture size and command alongside any result.

## Measured comparison

Release builds on one Linux VM: Intel Xeon 6975P-C, 1 vCPU, 2.0 GiB RAM, ext4, Linux 7.3.4, warm page cache. Fixture: 100,000 empty `.txt` files in 10 groups of 100 directories of 100 files. Each command ran 9 times in rotation with stdout discarded; figures are medians of wall-clock time, process startup included. Every command returned the same 100,000 paths.

| Command | Median |
| --- | --- |
| `rustfind ROOT --ext txt --null` | 27.5 ms |
| `rustfind ROOT --ext txt --json` | 33.7 ms |
| `rustfind ROOT --ext txt --null --sort` | 105.9 ms |
| `rustfind ROOT --ext txt --null`, earlier build that always sorted (commit `585d825`) | 100.1 ms |
| `find ROOT -type f -iname '*.txt' -print0` (GNU findutils 4.8.0) | 36.7 ms |
| `fd -t f -e txt --print0 . ROOT` (fd 10.2.0) | 52.7 ms |

Buffering and sorting every match was what kept the earlier build behind `find`. Printing matches as they are found is 3.6x faster than that build here, and faster than both `find` and `fd`. `--sort` still collects everything, and it lands within 6% of the earlier build's time.

On the same tree the index took 220 ms to build and produced an 18.1 MB snapshot; a fresh-process query over it took 81.0 ms with `--null` and 91.9 ms with `--json`. On this machine with a warm cache that is slower than a plain walk, because parsing the 18 MB JSON snapshot costs more than reading 100,000 directory entries. The index should pay off where walking is expensive: cold caches, slow or networked filesystems, and trees where re-reading every directory dominates. A compact or memory-mapped format is the obvious next step.

These numbers come from one small VM with one logical CPU and empty files, so they measure directory traversal rather than file reads. Run `scripts/benchmark.py` on your own tree before drawing conclusions.

## Roadmap

Not built: custom ignore files or glob filters, content search, and a desktop UI. The comparison above was measured on one VM and is not a universal claim. The build and tests were verified on Linux; other platforms have not been tested here.

Design references: [fd](https://github.com/sharkdp/fd) and [ripgrep](https://github.com/BurntSushi/ripgrep) for CLI conventions, and the [Git ignore documentation](https://git-scm.com/docs/gitignore) for matching behavior. The traversal and CLI implementation are original to this repository; ignore pattern parsing uses the Rust `ignore` crate.

Built from scratch with AI assistance.

## On-disk index

```sh
cargo run --locked -- index ./src --index-file .rustfind-index.json
```

`index` uses the default walk rules (hidden/build directories, nested `.gitignore`, no symlinks) and snapshots all eligible file paths. A directory literally named `index` can still be walked as `./index`. By default the snapshot is `.rustfind-index.json` in the working directory; it is not written inside the search root unless that is also the working directory. The destination directory must exist. The writer refuses an existing destination and does not publish a partial snapshot when the walk reports errors. It writes and syncs a temporary file in the destination directory, then publishes it without clobbering another file. This does not guarantee durability across a crash of the containing filesystem.

Format v1 is a UTF-8 JSON object with `format` (`rustfind-index`), `version` (`1`), `path_encoding` (`unix-bytes` or `windows-utf16`), `root` (canonical absolute path), `built_at_unix_seconds`, `policy` (`walk-default-v1`), and `paths` (sorted root-relative paths). Native paths are integer arrays rather than lossy text, so Unix non-UTF-8 bytes survive; snapshots are platform-specific. It stores names and paths, not file contents. Index files can expose private path names; keep them local.

A snapshot represents entries observed during a walk, not a filesystem transaction. Changes during or after indexing can make it stale immediately. Query without touching the indexed tree:

```sh
cargo run --locked -- query report --index-file .rustfind-index.json --ext pdf --max-depth 2 --json
```

`query` takes a case-sensitive filename substring (use `''` to match any name), shares the extension and depth filters with the walk, and supports plain, JSON and NUL output. It returns absolute paths and loads the snapshot from disk for each invocation. The walk's hidden/build/ignore switches cannot expand an existing snapshot. Queries can still report removed paths, or omit new ones, until a new index is built. 

```sh
cargo run --locked -- check --index-file .rustfind-index.json
cargo run --locked -- refresh --index-file .rustfind-index.json
```

`check` walks the source tree and compares current paths, lengths and modification times with the index, without opening file contents. It prints `current` (exit 0) or `stale: 2 added, 1 removed, 3 modified` (exit 1); `--json` prints the same counts as an object with `status`, `added`, `removed` and `modified`. I/O and format errors go to stderr. It is not automatic, and same-size edits that preserve modification timestamps may not be detected. `refresh` rebuilds and replaces the snapshot only after a complete successful scan. Old version-1 files remain queryable and gain metadata on refresh; `stamps` is an optional array aligned with `paths`, storing `length` in bytes and `modified` as seconds/nanoseconds since the Unix epoch. Use one writer at a time. When placing the index inside the search root, use a dot-prefixed filename to avoid indexing the snapshot itself. No indexed speed claim is made.
