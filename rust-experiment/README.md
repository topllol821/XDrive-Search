# XDrive-Search Rust v0.1 — EXPERIMENT only

A **command-line core prototype**, not a feature-equivalent Windows desktop app or replacement for v1.3. Production Python source and executables are unchanged. Baseline main: `66610528a57b7a93c9f3484971a15a5469f1508c`.

## Implemented

- Metadata-only SQLite FTS5 trigram indexing; per-operation timing and JSON output.
- Atomic full and incremental add/change/remove, rollback on errors and library cancellation.
- Production blacklist for ordinary files and directories; symlinks and Windows reparse points skipped.
- Chinese, multi-keyword AND, literal percent/underscore/backslash, wildcard * and ?, category, epoch-time/size filters, natural numeric sorting and capped 8,000 results.
- No file-content reads, deletion/open/drag-drop operation, automatic drive detection, reuse or migration of production database, network or external data transfer.
- New isolated marker workspace, separate application-ID database; fixed index root of workspace's files subdirectory. Put only synthetic or authorized non-production test files there. Marker is an accident-prevention guard, not a security sandbox; do not share a workspace with untrusted writers.
- Unit tests target full/unchanged/incremental scans, missing-root rollback, pre-scan cancellation, literal and Chinese/wildcard search, ordering, filters.

## Limits

No GUI, live cancel key, progress display, shell preview, CAD/PDF thumbnail, opening results, CSV/Excel export, or production migration. Natural sort uses Unicode lowercasing, not full Python casefold; unusual Unicode filenames may differ. No GUI/SMB performance, exact memory/EXE parity, or production acceptance claim. Library cancellation is checked but the CLI does not expose a cancel button; process termination relies on SQLite rollback. Bundled rusqlite (=0.32.1) requires FTS5 rather than Python fallback. Cargo.lock must be generated and preserved to reproduce exact transitive dependencies. Authoring environment lacked Rust/Cargo, so verify actual CI/compiler results before calling the app runnable.

## Windows build and smoke test (PowerShell)

From repository root with Rust toolchain:
```powershell
cargo test --manifest-path rust-experiment/Cargo.toml --release
cargo build --manifest-path rust-experiment/Cargo.toml --release
$exe = (Resolve-Path rust-experiment/target/release/xdrive-search-rust.exe).Path
$work = Join-Path $env:TEMP ("xdrive-rust-demo-" + [guid]::NewGuid())
& $exe init $work
New-Item -ItemType File -Path (Join-Path $work "files\demo-減速機 2.sldprt")
& $exe scan $work
& $exe search $work "減速機" --category "3D圖" --sort name --asc
& $exe scan $work
```

## Compare actual v1.3 baseline with Rust

Install baseline dependencies in an isolated Python environment (baseline README specifies Python 3.14). Run:
```powershell
python rust-experiment/benchmark.py --exe rust-experiment/target/release/xdrive-search-rust.exe --baseline XDriveSearch.py --fixture-size 10000 --runs 3 --output rust-experiment/benchmark-result.json
```
Harness imports actual baseline after setting its DB and root environment variables to temporary paths, creates 10,001 deterministic synthetic files plus explicit excluded cases. Both engines scan same fixture; full/no-change scans alternate order and use medians. Search verifies ordered names, paths, sizes, categories and post-mutation results. Query timing uses engine elapsed time (excludes Rust startup and JSON serialization). OS, SQLite, Python versions and Rust CLI size are reported. Warm-cache local data; not SMB or GUI results. No equal-feature EXE-size or GUI-startup comparison is valid yet.

CI draft ci-windows.yml is exclusively for the experiment branch, standard Windows runner, read-only repository permission, no production data/upload. Logs are evidence, not production releases. Do not merge main or deploy until Allen approves.
