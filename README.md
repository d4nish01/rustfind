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

The directory defaults to `.`. `--name` matches a case-sensitive substring of the filename. `--ext` matches the final extension, ignoring ASCII case and an optional leading dot. When both filters are set, a file must match both.

## Search defaults and controls

- Dotfiles and directories starting with `.` are skipped; `--hidden` includes them.
- Directories named `target`, `node_modules`, `dist`, `build`, or `__pycache__` are skipped; `--include-build-dirs` includes them unless an ignore rule still applies.
- `.gitignore` files are read from the search root downward. Nested rules take precedence; negation can restore a file in a visited directory, but not descendants of a pruned directory. `--no-ignore` disables only `.gitignore` rules. Global Git excludes and rules above the search root are not read. Ignore rules apply whether or not files are tracked by Git.
- `--max-depth 1` searches direct children only. Symlinks are not followed. The explicitly requested root is searched even if its name would normally be ignored.

Results are sorted by path. `--json` prints an array of `{ "path": "..." }` objects, and `--null` separates plain paths with NUL bytes for shell pipelines. JSON and ordinary text use replacement characters for non-Unicode paths; on Unix, `--null` preserves the original path bytes. Unreadable entries are reported on stderr. If any could not be read, results may be partial and the exit code is nonzero. No matches is a successful search.

## Roadmap

Not built: custom ignore files or glob filters, content search, and a desktop UI. Performance has not been benchmarked. The build and tests were verified on Linux; other platforms have not been tested here.

Design references: [fd](https://github.com/sharkdp/fd) and [ripgrep](https://github.com/BurntSushi/ripgrep) for CLI conventions, and the [Git ignore documentation](https://git-scm.com/docs/gitignore) for matching behavior. The traversal and CLI implementation are original to this repository; ignore pattern parsing uses the Rust `ignore` crate.

Built from scratch with AI assistance.
