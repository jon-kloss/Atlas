# M3 entry recall and risk precision

**Protocol proposal, no gate result.** [SDD §§5.3–5.4, 7.2, 8.2 and
23.1–23.3](../../../SDD.md) set the catalogue and the two thresholds. Jon
still needs to approve the corpus, weights and aggregation before collection.
Keep this proposal, the synthetic example and the tiny Express adapter smoke
test out of gate evidence. No test project is executed.

## Freeze before tuning

Proposed starting panel from [the manifest](../../../../testdata/repos.toml)
at the [decision 0007](../../../decisions/0007-test-repository-pins.md) pins.
The proposed risk allocation gives each project 20% to limit the influence
of size. It is a quota sample, so report each stratum as well as pooled counts.

| Repository | Commit | Entry survey focus | Flags |
| --- | --- | --- | ---: |
| excalidraw | `a2ec2889babf7d2295469c6d90ebe77fae57df84` | Web handlers and tests | 100 |
| django | `839abf0081a919cce3b73c11830df1a3482f2443` | Routes and commands | 100 |
| ripgrep | `669cb4c755db20b26c3af3d923c042ae224c7496` | Command line | 100 |
| tokio | `b53b2001ed2ccfd9b87e32a0c6da1a1eebdc80b8` | Public API | 100 |
| bevy | `a0577b5c6a7b208719dd761c5c6a7a539e472a97` | Game phases and scheduled work | 100 |

1. Before seeing output, publish the approved pins, exact units and path
   ranges, public visibility conventions, excluded generated/vendor paths
   and reasons. Survey **all** kinds in scope, including tests. Record zero
   counts. The focus column is illustrative. Record gaps in language and
   framework coverage. Changing a pin needs a decision.
2. Freeze the Atlas revision, enabled adapters and rules, configuration and
   any coverage input. Keep a read-only copy of the signed-off entry survey,
   raw detections, raw emitted flags and selected site list with the run.
   Use GitHub Actions for validation. Compare the submitted rows to these
   inventories before accepting evidence. Missing units, undisclosed
   exclusions, substitutions or incomplete inventories invalidate a run.
3. Use anonymous, distinct `annotator` and independent `reviewer` codes.
   Neither tunes the rules being judged. Work separately from pinned source.
   Merge the two entry lists by union and have both reviewers vote on every
   candidate before revealing detections. For risks hide the other vote and
   confidence until both judgements are recorded. Keep both original votes.
   Record a joint decision and rationale for every disagreement. Escalate
   unresolved cases and leave the run incomplete. Never drop a difficult row.

## Row contract

[example.toml](example.toml) is the machine-readable template.
[The strict Serde schema](../../../../crates/atlas-bench/tests/flow_evaluation/schema.rs)
defines the keys and vocabularies. In real samples replace the fixture
`pins` map with repository names and full manifest commits. Each `site`
gives a pinned `repo`, exact case-sensitive repository-relative `path` with
forward slashes, and one-based `line` and UTF-8 byte `column` at the first
byte of the identifying token. No absolute paths, dot segments or local names.

Each `candidate` has an `entry` and `votes`. Each `detection` is an entry,
including unmatched output. Use `detection = []` at the top for no output.
Freeze the survey and raw selection in a separate TOML inventory **before
flag review**. It has the same header, candidates (including their votes)
and detections. Each `[[flag]]` in the inventory directly contains the four
marker fields `site`, `language`, `rule` and `confidence`. In the reviewed
sample put these under `[flag.marker]` and record `votes` on `[[flag]]`.
Do not regenerate the inventory from the submitted labels.

In `votes`,
`first` and `second` are required, each `yes` or `no`. A split requires
`decision` (same vocabulary) and only a split permits it. Every split or
final no requires a nonblank `reason`. For candidates, yes includes the
entry and no records an exclusion. For flags, yes confirms the emitted
claim and no records a false positive. Flags have no exclusion option.

### Entry recall

Use the frozen repository-relative unit identifier, kind and normalized
identity below. Preserve case and qualify names within the unit. For
overloads include the declared signature. Anchor registrations on the
literal or handler token, declarations on the declared name.

| Kind | Canonical identity |
| --- | --- |
| `http_route` | Uppercase method, one space, full mounted path. Replace each parameter segment such as `:id`, `{id}`, `<id>` or `[id]` with `*`. Keep literal segments and trailing slash. |
| `command` | Full command and subcommand chain separated by one space |
| `event_handler` | Qualified event and handler joined by ` -> ` |
| `scheduled_job` | Qualified scheduler and registered job name joined by ` -> ` |
| `public_api` | Qualified public callable |
| `game_loop` | Qualified phase and system joined by ` -> ` |
| `test` | Qualified test declaration, once per definition |

Collapse identical captures before submission and retain their raw counts.
Within each list enforce one site per (repo, unit, kind, identity) and one
identity per (site, kind). Conflicting keys or ambiguous registrations need
source adjudication before scoring. Do not choose a nearest line, infer a
hit from suffix matching or credit several possible handlers. A hit needs
one exact match including location. Keep wrong locations as a miss and an
extra. Extra detections never increase recall.

Proposed pooled recall = found / included hand-counted entries, each worth
one vote. Show found, total and missed sites by kind, with absent kinds
marked unsurveyed or zero as appropriate. Empty overall truth is invalid.
Compare integers before rounding. **9/10 meets 90%, 8/10 falls short.**

### Risk precision

Use the §8.2 rule name in snake case and its specified high or medium
confidence, including hollow markers. An untested error path requires the
frozen coverage evidence. Check the actual syntax, surrounding handling
and applicable client or library context against the rule. A suggestive
name alone is insufficient. Record language using the schema spelling.

The sampling unit is one emitted (repo, path, line, column, rule). Collapse
exact repeats before drawing. Conflicting metadata on one key invalidates
the pool. Within each repository sort by ascending BLAKE3 digest of the
UTF-8 fields `atlas-m3-v1`, repo, commit, path, decimal line, decimal column,
rule joined by a single NUL byte with no final separator. Break ties by
the same input bytes. Take the first quota without replacement before
review. Publish counts by language, rule and confidence. A short stratum
needs a revised proposal before labelling. Never top up from fixtures.

Proposed pooled precision = confirmed flags / **exactly 500 distinct
reviewed flags**. Each sampled flag has equal weight.

| Confirmed | False positives | Precision | Compared with 95% |
| ---: | ---: | ---: | --- |
| 474 | 26 | 94.8% | Below |
| 475 | 25 | 95.0% | Meets |

Both targets are required. As in [M2](../../../../crates/atlas-bench/src/gate/m2.rs),
distinguish missing evidence from invalid input and from a measured miss.

## Trace the synthetic example

In [the invented source](example.py.txt), the two included public functions
are `publish` at [line 1](example.py.txt#L1) and `archive` at
[line 4](example.py.txt#L4). Only the first was found. The private helper on
line 7 is an adjudicated exclusion and an extra detection. Public API recall
is 1/2 with one miss. Separately, the string at [line 8](example.py.txt#L8)
is a false positive and the comment at [line 10](example.py.txt#L10) is a
true positive. Illustrative precision is 1/2.

[The integration suite](../../../../crates/atlas-bench/tests/flow_evaluation.rs)
runs with the workspace tests in Actions. It expands invented rows in
memory for boundary checks. For the later evidence report deserialize the
reviewed TOML as `Sample` and the independent inventory as `Sample<Marker>`.
`sample.final_score(&inventory)` returns the counts and whether both targets
were met. It verifies pins, structure, duplicates, votes and exact inventory
agreement regardless of row order. Source fidelity, reviewer independence
beyond distinct codes, completeness of the original inventory and the approved
sampling plan still require a separate audit. No M3 report is generated here.
