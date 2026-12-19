"""Compare two pinned Django atlas index --links --dump files for #585.

The dump groups sites into edges and keeps their strongest confidence.
It does not contain receiver types or ground truth. Count the actual
confidence transitions separately from the import visibility breakdown.
"""

from collections import Counter
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


MUTABLE = "django/contrib/gis/geos/mutable_list.py"


def score_fixture(atlas):
    """Use the pinned job's CLI to index the same inputs as the Rust regression."""
    fixture = Path(__file__).parent / "fixtures" / "py_receivers"
    with TemporaryDirectory() as temp:
        dump = Path(temp) / "fixture.txt"
        subprocess.run(
            [atlas, "index", fixture, "--links", "--cache-dir", temp, "--dump", dump, "--quiet"],
            check=True,
        )
        lines = dump.read_text(encoding="utf-8").splitlines()

    # In use.py only fill receives a builtin list. Score calls to ListMixin
    # methods, excluding constructors, imports and the calls to the helpers.
    truth = {
        ("typed", "ListMixin.extend"),
        ("imported", "ListMixin.insert"),
        ("forward", "ListMixin.extend"),
    }
    names, predicted = {}, set()
    for line in lines:
        if line.startswith("node "):
            names[line.split()[1]] = line.split(' name="')[1].split('"')[0]
        elif line.startswith("edge "):
            _, src, dst, kind, confidence, _ = line.split()
            if kind == "Calls" and names[dst].startswith("ListMixin.") and confidence != "Possible":
                predicted.add((names[src], names[dst]))
    hits = len(truth & predicted)
    print(f"Fixture Likely+: precision {hits}/{len(predicted)}, recall {hits}/{len(truth)}")


def report(filename):
    path_by_node, methods, calls, imports = {}, {}, {}, set()
    edge_counts = Counter()
    with open(filename, encoding="utf-8") as dump:
        for line in dump:
            if line.startswith("meta landmarks "):
                landmarks = line.split('"')[1].split(",")
            elif line.startswith("node "):
                _, node, kind, rest = line.split(" ", 3)
                # Both files and symbols carry the source path in the dump.
                path_by_node[node] = rest.split('"')[1]
                if kind == "Symbol/Method" and " lang=Python " in rest:
                    methods[node] = rest.split(' name="')[1].split('"')[0]
            elif line.startswith("  metrics ") and kind.startswith("File/"):
                if path_by_node[node] == MUTABLE:
                    metrics = dict(pair.split("=") for pair in line.split()[1:])
            elif line.startswith("edge "):
                _, src, dst, kind, confidence, _ = line.split()
                edge_counts[kind] += 1
                if kind == "Imports":
                    imports.add((path_by_node[src], path_by_node[dst]))
                elif kind == "Calls" and dst in methods:
                    calls[src, dst] = confidence

    print("Edges:", edge_counts)
    print("Landmarks:", [path_by_node[node] for node in landmarks])
    print("mutable_list.py reach", metrics["Reach"], "fan-in", metrics.get("FanIn", 0))
    evidence, mixin, callers = Counter(), Counter(), set()
    for (src, dst), confidence in calls.items():
        pair = path_by_node[src], path_by_node[dst]
        if confidence == "Likely":
            if pair[0] == pair[1]:
                evidence["same file"] += 1
            elif pair in imports:
                evidence["imported file"] += 1
            else:
                evidence["other file without import"] += 1
        if pair[1] == MUTABLE and methods[dst] in ("ListMixin.extend", "ListMixin.insert"):
            mixin[methods[dst], confidence] += 1
            if confidence == "Likely":
                callers.add(pair[0])
    print("Python method calls:", Counter(calls.values()))
    print("Likely by visibility:", evidence)
    print("ListMixin:", mixin, "distinct Likely caller files:", len(callers))
    if len(callers) <= 10:
        print("Remaining Likely callers:", sorted(callers))
    return calls, methods


if __name__ == "__main__":
    print("Base")
    if os.getenv("GITHUB_ACTIONS") == "true":
        score_fixture(Path(os.environ["RUNNER_TEMP"]) / "base/target/release/atlas")
    before, names = report(sys.argv[1])
    print("Candidate")
    if os.getenv("GITHUB_ACTIONS") == "true":
        score_fixture(Path(os.environ["GITHUB_WORKSPACE"]) / "target/release/atlas")
    after, _ = report(sys.argv[2])
    transitions = Counter(
        (before.get(k), after.get(k)) for k in before.keys() | after.keys()
    )
    print("Transitions:", transitions)
    moved = Counter(
        names[k[1]] for k in before if before[k] == "Likely" and after.get(k) == "Possible"
    )
    print("Likely to Possible:", moved.most_common(20))
    print("QuerySet moves:", {k: v for k, v in moved.items() if k.startswith("QuerySet.")})
    for method in ("QuerySet.annotate", "QuerySet.order_by"):
        edges = [k for k in before if names[k[1]] == method]
        print(method, "transitions:", Counter((before[k], after.get(k)) for k in edges))
