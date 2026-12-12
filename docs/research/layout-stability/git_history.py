#!/usr/bin/env python3
"""Turn the last N first-parent commits of a git repository into a text
history that `cargo run --release -p atlas-layout --example replay_rules`
reads (spike #178). Research tool only: it is not part of Atlas, and reading
git for real belongs to story #96.

Usage:
    python3 -I git_history.py <repo> [--commits N] [--rev REV] > history.txt

How a repository maps to the layout tree (an approximation, stated in
docs/research/layout-stability.md):

- The city is the root (id 1).
- Districts are the first path component; files at the repository root go
  to a district called "(root)". Every district has role Library (no unit
  detection, no adapters).
- Modules are the directories that hold files, flattened under their
  district: `src/a/b/x.rs` is in module `src/a/b` of district `src`. A file
  directly in a top-level folder is in the module of that folder.
- Files are every blob in the tree (submodules skipped). A file is text when
  its first 8,000 bytes hold no NUL byte; its measure is its count of
  non-blank lines (comments are counted, unlike SDD 4.1). Otherwise its
  measure is its size in bytes.
- First commit: the committer time of the first-parent commit that added
  the path, following renames, within the history that was fetched. Files
  older than the fetched history get the time of its oldest commit and fall
  through to path order.
- A container's first commit is the earliest first commit of its files at
  the start, or the commit time of the commit that creates it.
- Each first-parent commit is one batch: its diff against its first parent
  with rename detection (`git diff -M`, default 50% similarity). Merges count
  as one commit. A commit that changes nothing in the tree is an empty batch
  and still counts as a commit.
- A module that loses its last file goes; a district that loses its last
  module goes. A path that comes back later is a new container.

Output, one record per line, fields separated by tabs, the path last:
    H  name rev start_sha commits
    D  id first_commit path                      district in the start tree
    M  id district first_commit path             module in the start tree
    F  id module first_commit L|B measure path   file in the start tree
    C  sha time                                  a commit; its records follow
    +D id first_commit path                      new district
    +M id district first_commit path             new module
    +F id module first_commit L|B measure path   new file
    R  id                                        file removed
    S  id L|B measure                            file measure changed
    V  id module path                            file renamed or moved

Records of one commit are in this order: new districts, new modules,
removals, renames, measures, new files.
"""

import argparse
import os
import subprocess
import sys

ROOT_DISTRICT = "(root)"


def git(repo, *args):
    return subprocess.run(
        ["git", "-C", repo, *args], check=True, capture_output=True
    ).stdout


class Blobs:
    """Measures blobs through one `git cat-file --batch` process."""

    def __init__(self, repo):
        self.p = subprocess.Popen(
            ["git", "-C", repo, "cat-file", "--batch"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )
        self.cache = {}

    def measure(self, sha):
        if sha in self.cache:
            return self.cache[sha]
        self.p.stdin.write(sha.encode() + b"\n")
        self.p.stdin.flush()
        header = self.p.stdout.readline().split()
        if len(header) < 3 or header[1] != b"blob":
            raise SystemExit(f"not a blob: {sha}")
        size = int(header[2])
        data = self.p.stdout.read(size)
        self.p.stdout.read(1)
        if b"\0" in data[:8000]:
            m = ("B", size)
        else:
            m = ("L", sum(1 for line in data.splitlines() if line.strip()))
        self.cache[sha] = m
        return m


def split_path(path):
    """(district path, module path) of a file path."""
    if "/" not in path:
        return ROOT_DISTRICT, ROOT_DISTRICT
    return path.split("/", 1)[0], path.rsplit("/", 1)[0]


def usable(path):
    return "\t" not in path and "\n" not in path


def parse_raw(tokens):
    """Raw diff entries from `-z --raw` tokens: (status, old_sha, new_sha,
    old_mode, new_mode, path, new_path)."""
    out = []
    i = 0
    while i < len(tokens):
        t = tokens[i].lstrip("\n")
        if not t.startswith(":"):
            i += 1
            continue
        old_mode, new_mode, old_sha, new_sha, status = t[1:].split(" ")
        if status[0] in "RC":
            out.append((status[0], old_sha, new_sha, old_mode, new_mode, tokens[i + 1], tokens[i + 2]))
            i += 3
        else:
            out.append((status[0], old_sha, new_sha, old_mode, new_mode, tokens[i + 1], None))
            i += 2
    return out


def first_commits(repo, start):
    """Path -> first-parent commit time of the commit that added it, following
    renames, up to and including `start`."""
    raw = git(
        repo, "log", "--first-parent", "--diff-merges=first-parent", "--reverse",
        "--format=%x02%ct", "--raw", "--no-abbrev", "-M", "-z", start,
    ).decode("utf-8", "surrogateescape")
    first = {}
    oldest = None
    for chunk in raw.split("\x02")[1:]:
        tokens = chunk.split("\0")
        t = int(tokens[0].strip().split("\n")[0])
        if oldest is None:
            oldest = t
        for status, _, _, _, _, path, new in parse_raw(tokens[1:]):
            if status == "A":
                first[path] = t
            elif status == "D":
                first.pop(path, None)
            elif status == "R":
                first[new] = first.pop(path, t)
    return first, oldest


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("repo")
    ap.add_argument("--commits", type=int, default=500)
    ap.add_argument("--rev", default="HEAD")
    a = ap.parse_args()
    repo = a.repo
    revs = git(repo, "rev-list", "--first-parent", "--reverse", a.rev).decode().split()
    if len(revs) <= a.commits:
        raise SystemExit(f"only {len(revs)} first-parent commits fetched; need {a.commits + 1}")
    start = revs[-a.commits - 1]
    replayed = revs[-a.commits:]
    first, oldest = first_commits(repo, start)
    blobs = Blobs(repo)
    out = sys.stdout
    name = os.path.basename(os.path.abspath(repo))
    pin = git(repo, "rev-parse", a.rev).decode().strip()
    out.write(f"H\t{name}\t{pin}\t{start}\t{a.commits}\n")

    next_id = [2]

    def new_id():
        next_id[0] += 1
        return next_id[0]

    # Live state.
    districts = {}  # path -> id
    modules = {}  # path -> (id, district path)
    module_files = {}  # module path -> set of file paths
    district_modules = {}  # district path -> set of module paths
    files = {}  # path -> (id, module path, measure)

    tree = git(repo, "ls-tree", "-r", "-z", "--full-tree", start).decode("utf-8", "surrogateescape")
    start_files = []
    for entry in tree.split("\0"):
        if not entry:
            continue
        meta, path = entry.split("\t", 1)
        mode, kind, sha = meta.split(" ")
        if kind != "blob" or not usable(path):
            continue
        start_files.append((path, sha))
    start_files.sort()
    dfirst, mfirst = {}, {}
    for path, _ in start_files:
        d, m = split_path(path)
        t = first.get(path, oldest)
        dfirst[d] = min(dfirst.get(d, t), t)
        mfirst[m] = min(mfirst.get(m, t), t)
    for d in sorted(dfirst):
        districts[d] = new_id()
        district_modules[d] = set()
        out.write(f"D\t{districts[d]}\t{dfirst[d]}\t{d}\n")
    for m in sorted(mfirst):
        d = split_path(m + "/x")[0] if m != ROOT_DISTRICT else ROOT_DISTRICT
        modules[m] = (new_id(), d)
        district_modules[d].add(m)
        module_files[m] = set()
        out.write(f"M\t{modules[m][0]}\t{districts[d]}\t{mfirst[m]}\t{m}\n")
    for path, sha in start_files:
        _, m = split_path(path)
        kind, n = blobs.measure(sha)
        fid = new_id()
        files[path] = (fid, m, (kind, n))
        module_files[m].add(path)
        out.write(f"F\t{fid}\t{modules[m][0]}\t{first.get(path, oldest)}\t{kind}\t{n}\t{path}\n")

    prev = start
    for sha in replayed:
        t = int(git(repo, "show", "-s", "--format=%ct", sha).decode().strip())
        raw = git(repo, "diff-tree", "-r", "-M", "--raw", "--no-abbrev", "-z", prev, sha)
        prev = sha
        entries = parse_raw(raw.decode("utf-8", "surrogateescape").split("\0"))
        rec = {"+D": [], "+M": [], "R": [], "V": [], "S": [], "+F": []}

        def ensure_module(m):
            if m in modules:
                return modules[m][0]
            d = split_path(m + "/x")[0] if m != ROOT_DISTRICT else ROOT_DISTRICT
            if d not in districts:
                districts[d] = new_id()
                district_modules[d] = set()
                rec["+D"].append(f"+D\t{districts[d]}\t{t}\t{d}")
            modules[m] = (new_id(), d)
            district_modules[d].add(m)
            module_files[m] = set()
            rec["+M"].append(f"+M\t{modules[m][0]}\t{districts[d]}\t{t}\t{m}")
            return modules[m][0]

        touched_modules = set()

        def remove(path):
            fid, m, _ = files.pop(path)
            module_files[m].discard(path)
            touched_modules.add(m)
            return fid

        # Removals and renames first so a module emptied and refilled in one
        # commit keeps its id (the layout applies removals, renames, measures
        # and additions in that order within a batch).
        adds = []
        for status, _, new_sha, _, new_mode, path, new_path in entries:
            if new_mode == "160000":
                # A file replaced by a submodule goes; submodules are not files.
                if path in files and status in "MT":
                    rec["R"].append(f"R\t{remove(path)}")
                continue
            if status == "D" and path not in files:
                continue
            if status == "D":
                rec["R"].append(f"R\t{remove(path)}")
            elif status == "R":
                if path not in files:
                    if usable(new_path):
                        adds.append((new_path, new_sha))
                    continue
                if not usable(new_path):
                    rec["R"].append(f"R\t{remove(path)}")
                    continue
                fid, m, old_measure = files.pop(path)
                module_files[m].discard(path)
                touched_modules.add(m)
                _, nm = split_path(new_path)
                mid = ensure_module(nm)
                module_files[nm].add(new_path)
                measure = blobs.measure(new_sha)
                files[new_path] = (fid, nm, measure)
                rec["V"].append(f"V\t{fid}\t{mid}\t{new_path}")
                if measure != old_measure:
                    rec["S"].append(f"S\t{fid}\t{measure[0]}\t{measure[1]}")
            elif status in "MT":
                if path not in files:
                    if usable(path):
                        adds.append((path, new_sha))
                    continue
                fid, m, old_measure = files[path]
                measure = blobs.measure(new_sha)
                if measure != old_measure:
                    files[path] = (fid, m, measure)
                    rec["S"].append(f"S\t{fid}\t{measure[0]}\t{measure[1]}")
            elif status == "A" and usable(path):
                adds.append((path, new_sha))
        for path, new_sha in sorted(adds):
            _, m = split_path(path)
            mid = ensure_module(m)
            kind, n = blobs.measure(new_sha)
            fid = new_id()
            files[path] = (fid, m, (kind, n))
            module_files[m].add(path)
            rec["+F"].append(f"+F\t{fid}\t{mid}\t{t}\t{kind}\t{n}\t{path}")
        # Emptied modules and districts go, as the layout's sweep does.
        for m in sorted(touched_modules):
            if m in modules and not module_files[m]:
                _, d = modules.pop(m)
                del module_files[m]
                district_modules[d].discard(m)
                if not district_modules[d]:
                    del districts[d]
                    del district_modules[d]
        out.write(f"C\t{sha}\t{t}\n")
        for k in ("+D", "+M", "R", "V", "S", "+F"):
            for line in rec[k]:
                out.write(line + "\n")


if __name__ == "__main__":
    main()
