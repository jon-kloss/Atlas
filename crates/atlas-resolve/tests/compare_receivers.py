"""Compare two pinned Django atlas index --links --dump files for #585.

The dump groups sites into edges and keeps their strongest confidence.
It does not contain receiver types or ground truth. Count the actual
confidence transitions separately from the import visibility breakdown.
"""

from collections import Counter
import sys


MUTABLE = "django/contrib/gis/geos/mutable_list.py"


def report(filename):
    files, methods, calls, imports = {}, {}, {}, set()
    with open(filename, encoding="utf-8") as dump:
        for line in dump:
            if line.startswith("meta landmarks "):
                landmarks = line.split('"')[1].split(",")
            elif line.startswith("node "):
                _, node, kind, rest = line.split(" ", 3)
                if kind.startswith("File/"):
                    files[node] = rest.split('"')[1]
                elif kind == "Symbol/Method" and " lang=Python " in rest:
                    methods[node] = rest.split(' name="')[1].split('"')[0]
                if kind.startswith("Symbol/"):
                    files[node] = files[rest.split(" file=")[1].split()[0]]
            elif line.startswith("  metrics ") and kind.startswith("File/"):
                if files[node] == MUTABLE:
                    metrics = dict(pair.split("=") for pair in line.split()[1:])
            elif line.startswith("edge "):
                _, src, dst, kind, confidence, _ = line.split()
                if kind == "Imports":
                    imports.add((files[src], files[dst]))
                elif kind == "Calls" and dst in methods:
                    calls[src, dst] = confidence

    print("Landmarks:", [files[node] for node in landmarks])
    print("mutable_list.py reach", metrics["Reach"], "fan-in", metrics.get("FanIn", 0))
    evidence, mixin, callers = Counter(), Counter(), set()
    for (src, dst), confidence in calls.items():
        pair = files[src], files[dst]
        if confidence == "Likely":
            if pair[0] == pair[1]:
                evidence["same file"] += 1
            elif pair in imports:
                evidence["imported file"] += 1
            else:
                evidence["other file without import"] += 1
        if files[dst] == MUTABLE and methods[dst] in ("ListMixin.extend", "ListMixin.insert"):
            mixin[methods[dst], confidence] += 1
            if confidence == "Likely":
                callers.add(files[src])
    print("Python method calls:", Counter(calls.values()))
    print("Likely by visibility:", evidence)
    print("ListMixin:", mixin, "distinct Likely caller files:", len(callers))
    return calls, methods


if __name__ == "__main__":
    print("Base")
    before, names = report(sys.argv[1])
    print("Candidate")
    after, _ = report(sys.argv[2])
    print("Transitions:", Counter((before.get(k), after.get(k)) for k in before.keys() | after.keys()))
    moved = Counter(names[k[1]] for k in before if before[k] == "Likely" and after.get(k) == "Possible")
    print("Likely to Possible:", moved.most_common(20))
