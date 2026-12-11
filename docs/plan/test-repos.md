# Test repository pins

SDD 23.2 projects, pinned per decision 0007 to the latest stable release tag as of 2026-12-11. Hashes were read with `git ls-remote --tags` on that date and are commit ids (annotated tags dereferenced). Story #4 must confirm each hash resolves when it builds the fetcher manifest; a mismatch is reported to the orchestrator, not silently corrected.

Test repositories are never committed. They are fetched outside this repository.

| Covers | Repository | Tag | Commit |
| --- | --- | --- | --- |
| Web app, TypeScript | excalidraw/excalidraw | v0.18.1 | a2ec2889babf7d2295469c6d90ebe77fae57df84 |
| Web framework, Python | django/django | 6.1.4 | 839abf0081a919cce3b73c11830df1a3482f2443 |
| Library, Rust | tokio-rs/tokio | tokio-1.54.1 | b53b2001ed2ccfd9b87e32a0c6da1a1eebdc80b8 |
| Command-line tool, Rust | BurntSushi/ripgrep | 16.0.0 | 669cb4c755db20b26c3af3d923c042ae224c7496 |
| Game engine, Rust | bevyengine/bevy | v0.20.1 | a0577b5c6a7b208719dd761c5c6a7a539e472a97 |
| Games, Godot | godotengine/godot-demo-projects | 4.7-6ad6167 | 6ad6167e0577fe3622c18546138f456b107ce93c |
| Services, C# | dotnet/aspnetcore | v11.0.1 | eaa350d1b3433cb72cdc1c80529274914e73374e |
| Framework, Java | spring-projects/spring-framework | v7.1.0 | f2e4863de60e6a20e827a0aa3c524ffb3ae96ad4 |
| Server, C | redis/redis | 8.12.2 | 048c952b2e2625af56ed152431a18556804a322d |
| Large Go codebase | kubernetes/kubernetes | v1.37.4 | f1f5c455cad34a306c94bf844cc68f5feb1ee861 |
| Very large C codebase | torvalds/linux | v7.3 | c03c1a14507dfaf8b856c2608f9ac216021fc222 |
| Scale test, C++ | chromium/chromium (GitHub mirror) | 159.0.8154.58 | dddaafb376caed960222ec039fe068737c3bb2db |

Measured on 2026-12-11 in a cloud session (not on a reference machine):

- `linux` v7.3: 96,080 files, 1,641 MB of file content. 37,383 `.c` files (740 MB) and 27,189 `.h` files (714 MB). A depth-1 fetch of the commit took 11.5 s and a 287 MB pack. This is the M0 "100,000-file" repository (decision 0005).
- `chromium` 159.0.8154.58: 515,298 files. Working-tree size not measured.

Not checked: whether each tag is the one GitHub marks "latest release".

## History depth (story #75)

`history = 2500` in `testdata/repos.toml` for excalidraw, django, tokio and ripgrep; every other repository stays at depth 1. `--history <N|full>` overrides it. Git counts depth along all parents, so merge-heavy repositories get more than N commits.

Measured by the story session on a 4 vCPU Intel Xeon 2.30 GHz Linux container, release build, depth 2500: tokio 1.4 s, 19 MB `.git`, 4,809 commits; django 2.5 s, 31 MB, 2,500; excalidraw 4.1 s, 61 MB, 2,500; ripgrep 0.8 s, 6.5 MB, 2,379 (its whole history). Not re-measured by the orchestrator.

Assumption (not yet confirmed by Jon): the 500-commit stability replay (#96) runs on tokio, django and excalidraw.
