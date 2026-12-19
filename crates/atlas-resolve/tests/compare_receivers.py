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


class Dump:
    """Method calls and their context in an Atlas graph dump."""

    def __init__(self, filename):
        self.paths = {}
        self.names = {}
        self.python = set()
        self.methods = set()
        self.calls = {}
        self.imports = set()
        self.edge_counts = Counter()
        self.landmarks = []
        self.metrics = {}
        with open(filename, encoding="utf-8") as dump:
            for line in dump:
                if line.startswith("meta landmarks "):
                    self.landmarks = line.split('"')[1].split(",")
                elif line.startswith("node "):
                    _, node, kind, rest = line.split(" ", 3)
                    self.paths[node] = rest.split('"')[1]
                    self.names[node] = rest.split(' name="')[1].split('"')[0]
                    if " lang=Python " in rest:
                        self.python.add(node)
                        if kind == "Symbol/Method":
                            self.methods.add(node)
                elif line.startswith("  metrics ") and kind.startswith("File/"):
                    if self.paths[node] == MUTABLE:
                        self.metrics = dict(pair.split("=") for pair in line.split()[1:])
                elif line.startswith("edge "):
                    _, src, dst, kind, confidence, _ = line.split()
                    self.edge_counts[kind] += 1
                    if kind == "Imports":
                        self.imports.add((self.paths[src], self.paths[dst]))
                    elif kind == "Calls" and dst in self.methods:
                        self.calls[src, dst] = confidence


def score_fixture(atlas):
    """Use the pinned job's CLI to index the same inputs as the Rust regression."""
    fixture = Path(__file__).parent / "fixtures" / "py_receivers"
    with TemporaryDirectory() as temp:
        dump = Path(temp) / "fixture.txt"
        subprocess.run(
            [atlas, "index", fixture, "--links", "--cache-dir", temp, "--dump", dump, "--quiet"],
            check=True,
        )
        graph = Dump(dump)

    # In use.py only fill receives a builtin list. Score calls to ListMixin
    # methods, excluding constructors, imports and the calls to the helpers.
    truth = {
        ("typed", "ListMixin.extend"),
        ("imported", "ListMixin.insert"),
        ("forward", "ListMixin.extend"),
    }
    for label, levels in [
        ("Resolved+", {"Resolved", "Exact"}),
        ("Likely+", {"Likely", "Resolved", "Exact"}),
        ("Any", {"Possible", "Likely", "Resolved", "Exact"}),
    ]:
        predicted = {
            (graph.names[src], graph.names[dst])
            for (src, dst), confidence in graph.calls.items()
            if confidence in levels and graph.names[dst].startswith("ListMixin.")
        }
        hits = len(truth & predicted)
        print(f"Fixture {label}: precision {hits}/{len(predicted)}, recall {hits}/{len(truth)}")


def report(filename):
    graph = Dump(filename)
    metrics = graph.metrics
    print("Edges:", graph.edge_counts)
    print("Landmarks:", [graph.paths[node] for node in graph.landmarks])
    print("mutable_list.py reach", metrics["Reach"], "fan-in", metrics.get("FanIn", 0))
    evidence, mixin, callers = Counter(), Counter(), set()
    for (src, dst), confidence in graph.calls.items():
        pair = graph.paths[src], graph.paths[dst]
        if confidence == "Likely":
            if src not in graph.python:
                evidence["non-Python caller"] += 1
            elif pair[0] == pair[1]:
                evidence["same file"] += 1
            elif pair in graph.imports:
                evidence["imported file"] += 1
            else:
                evidence["other file without import"] += 1
        if pair[1] == MUTABLE and graph.names[dst] in ("ListMixin.extend", "ListMixin.insert"):
            mixin[graph.names[dst], confidence] += 1
            if confidence == "Likely":
                callers.add(pair[0])
    print("Calls to Python methods (all languages):", Counter(graph.calls.values()))
    print("Likely by visibility:", evidence)
    print("ListMixin:", mixin, "distinct Likely caller files:", len(callers))
    if len(callers) <= 10:
        print("Remaining Likely callers:", sorted(callers))
    return graph.calls, graph.names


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
