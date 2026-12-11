# Run sheet for Jon: competitor review (#119)

The session could not do these steps: they need an account, a coding agent, a hosted service, or a real screen. The total is about 55 minutes on the Mac, plus an optional 5. Use only the public test repositories; nothing from Atlas goes into any of these tools. Send what you record to the orchestrator, which adds it to `docs/research/competitors.md`.

Commands are written for the Mac terminal, one per block. Commands not tried in the session are marked as such.

## 0. Fetch the test repositories (5 min)

From the Atlas checkout:

```
ATLAS_TEST_REPOS=~/atlas-test-repos cargo run --release -p atlas-testrepos -- fetch ripgrep django
```

This gives `~/atlas-test-repos/ripgrep` and `~/atlas-test-repos/django` at the pinned commits. The session ran the same fetch command for four repositories in Linux.

## 1. Floorplan with Claude Code (20 min for ripgrep; django is optional)

Install the plugin (from the Floorplan README, not tried in the session):

```
claude plugin marketplace add haydenschmitty/floorplan
```

```
claude plugin install floorplan@floorplan
```

Run it on ripgrep:

```
cd ~/atlas-test-repos/ripgrep
```

```
claude
```

In Claude Code, type: `Make me a floorplan of this app.` When it is done, open `floorplan/index.html` if it does not open by itself.

Then, in a **new** Claude Code session in the same folder, delete the `floorplan` folder and run the same prompt again, so the two maps can be compared.

Optional, outside the hour: repeat the first run on `~/atlas-test-repos/django`.

Record for each run:
- Minutes from prompt to map, and the token or cost figure Claude Code shows, if any.
- The top-level parts it named. Are they right for ripgrep (searcher, matcher, printer, ignore/walk, CLI)?
- Does a file or endpoint link to an exact place in the code?
- Ask in its Ask bar: "What happens, step by step, when I run `rg foo`?" Is the answer right, and does it point to code?
- Second run: same parts and same layout as the first, or different?
- django only: did it finish, and does it look usable at 7,000 files?
- Two screenshots per repository.

## 2. Codemaps (20 min)

Sign in to DeepWiki or Devin with your own account and open the public repositories `BurntSushi/ripgrep` and `django/django`. On django, ask these nine questions as Codemaps (on ripgrep, ask only 2, 4 and 5):

1. Where do I start to understand this codebase?
2. Where is the HTTP request turned into a response? (ripgrep: where is a file searched for a pattern?)
3. What happens, step by step, when a request reaches a view?
4. Which parts talk to the database layer? (ripgrep: which crates call the searcher?)
5. What breaks if I change `django/db/models/query.py`? (ripgrep: `crates/searcher/src/searcher/mod.rs`)
6. What can go wrong when a migration runs, and is it handled?
7. Which file should I read first?
8. What changed in the last month, and is any of it risky?
9. Who knows the ORM code best?

Ask question 4 a second time in a fresh map.

Record for each question:
- Did it make a map? How many nodes?
- Do the nodes jump to an exact file and line? Spot-check one: is it right?
- Anything wrong or invented?
- Question 4 asked twice: same nodes and the same picture?
- Is any of this available without signing in? What does it say about private repositories?
- One screenshot each for questions 3 and 4 on django.

## 3. Mindwalk on the Mac (10 min)

Install (from the Mindwalk README, not tried in the session; the session built the same version with `go install github.com/cosmtrek/mindwalk/cmd/mindwalk@v0.5.0`):

```
curl -fsSL https://raw.githubusercontent.com/cosmtrek/mindwalk/master/scripts/install.sh | VERSION=v0.5.0 sh
```

Open the static map of django:

```
~/.local/bin/mindwalk map ~/atlas-test-repos/django
```

Then open the replay of the Floorplan session from step 1, which is a real Claude Code session on a test repository (not tried in the session; it ran only `build` and `map`):

```
~/.local/bin/mindwalk serve
```

Pick the ripgrep session in the list on the left and press Play.

Record:
- Does the django map turn and zoom smoothly? Rough impression only, no numbers needed.
- In the replay: can you tell from the picture alone which parts of ripgrep the agent read and which it changed?
- One screenshot of the replay.

## 4. Look and feel (optional, 5 min)

Open the CodeCharta web studio at `https://codecharta.com/visualization/app/index.html` (address from the CodeCharta README, not opened in the session), load its sample map, and compare the feel with Mindwalk's django map from step 3. One sentence each is enough.

## What not to do

- Do not point any of these tools at the Atlas repository or any private code.
- Do not leave the Floorplan plugin enabled in a Claude Code session used for Atlas work.
