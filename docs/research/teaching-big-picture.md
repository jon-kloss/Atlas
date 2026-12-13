# Teaching from the big picture down (#354)

Research for Jon, 2026-12-13. Ideas only: nothing here changes the SDD, a decision or a plan. Where it proposes something, it is a proposal for Jon to rule on (section 6).

The question comes from outside feedback on the demo: "this looks cooler than it is useful at teaching me". Good teaching material gives the big pieces first and the detail later, or never. This document asks how good products and learning material do that, and what Atlas should adopt.

## How the sources were read

The container allows few hosts, so most pages could not be opened. Each source below carries one of three marks:

- **[read]**: the text itself was read. For the tutorials and documentation frameworks, that means the public source repositories that hold each site's text (`godotengine/godot-docs`, `rust-lang/book`, `reactjs/react.dev`, `django/django` docs, `evildmp/diataxis-documentation-framework`, `simonbrowndotje/c4model`, `arc42/arc42-template`, `npryce/adr-tools`, `matklad/matklad.github.io`), read at their current default branch. It also covers the Sourcetrail and CodeCharta GitHub pages. The rendered sites themselves were not seen.
- **[snippet]**: only search-result snippets were seen, never the page. The link is where the snippet came from. Treat these as weaker evidence.
- **[unverified]**: from memory, not from a source.

No text or code from any tool was copied into this repository. Every claim is a paraphrase. Celesketch was not read.

Atlas sources read: `docs/SDD.md` sections 1, 3, 4.1 to 4.3, 6.5, 7, 9, 10, 11, 12, 17.6 and 23.1; decision 0038; `docs/research/usability-ideas.md` (sections 3, 6, 10, 13 and 14); `docs/reports/m1/findability/README.md` and `tasks.toml`.

The issue names "SDD 6 (lenses, zoom levels)". In the SDD, lenses are section 9 and zoom levels are section 4.2, so those two were read. Section 6 itself, "What talks to what", was also read.

## Contents

1. [Findings per source group](#1-findings-per-source-group)
2. [Principles that recur](#2-principles-that-recur)
3. [What this means for Atlas](#3-what-this-means-for-atlas)
4. [Ranked features and changes](#4-ranked-features-and-changes)
5. [How to measure "it teaches"](#5-how-to-measure-it-teaches)
6. [Questions for Jon](#6-questions-for-jon)

## 1. Findings per source group

### 1.1 Tutorials people call good at the big picture

**Godot, getting started** [read: `getting_started/introduction/key_concepts_overview.rst`, `step_by_step/index.rst`, `first_2d_game/index.rst` in [godot-docs](https://github.com/godotengine/godot-docs); site [docs.godotengine.org](https://docs.godotengine.org/en/stable/getting_started/introduction/key_concepts_overview.html)]

- **Order.** The path runs: what Godot is, then a key concepts page, then a tour of the editor, then short step-by-step lessons, then a seven-part game.
- **Core concepts first.** The key concepts page names only four ideas: scenes, nodes, the scene tree and signals.
- **Stated intent.** A comment in the page's source says the aim is to keep cognitive load low by introducing a handful of concepts and coming back to them later.
- **Detail deferred, openly.** The page admits the reader will have questions and promises answers later in the series.
- **Destination shown first.** The game series opens by showing the finished game.
- **Simpler case first.** It starts in 2D because 3D is harder.
- **Collapse by default.** A saved scene used inside another appears as one node, with its insides hidden. This is encapsulation by level.

**The Rust book, chapter 2** [read: `src/ch02-00-guessing-game-tutorial.md` in [rust-lang/book](https://github.com/rust-lang/book); site [doc.rust-lang.org/book](https://doc.rust-lang.org/book/ch02-00-guessing-game-tutorial.html)]

- A whole small program comes before the chapters that explain its parts.
- Throughout, it says the equivalent of "for now, all you need to know is" and names the chapter where the full story lives.
- Detail is postponed by name, never silently skipped.

**React, learn pages** [read: `src/content/learn/index.md`, `thinking-in-react.md`, `tutorial-tic-tac-toe.md` in [reactjs/react.dev](https://github.com/reactjs/react.dev); site [react.dev/learn](https://react.dev/learn)]

- **Quick start.** It claims to cover most of the concepts used daily, in short sections.
- **Thinking in React.** It starts by drawing boxes around the parts of a mockup and naming them: the big pieces first. Detail is added in five numbered steps.
- **Tic-tac-toe.** It shows the finished, playable game first. It tells readers not to worry if the code does not make sense yet, and offers a concept-first route for people who learn that way.

**Django tutorial** [read: `docs/intro/tutorial01.txt` to `tutorial08.txt` in [django/django](https://github.com/django/django); site [docs.djangoproject.com](https://docs.djangoproject.com/en/stable/intro/tutorial01/)]

- It is eight parts about one small app, with one topic per part.
- The server runs within the first few steps.
- Warnings are explicitly put off "for now".
- Advanced material, such as reusable apps, is a separate tutorial.

### 1.2 Documentation frameworks

**Diataxis** [read: `index.rst`, `map.rst`, `compass.rst`, `tutorials.rst`, `explanation.rst`, `reference.rst` in [evildmp/diataxis-documentation-framework](https://github.com/evildmp/diataxis-documentation-framework); site [diataxis.fr](https://diataxis.fr/)]

- **Four forms on two axes.**
  - Tutorial: learning by doing.
  - How-to: reaching a goal.
  - Reference: describing the machinery, laid out like the machinery.
  - Explanation: the wider view and the why.
- **Tutorial rules.**
  - Show the learner where they are going.
  - Give visible results early and often.
  - Point out what to notice.
  - Keep explanation to a minimum.
  - Ignore alternatives.
  - Be perfectly reliable.
- **The main lesson for Atlas.** Do not mix the forms. A tutorial that keeps stopping to explain the reference loses the learner.

**C4 model** [read: `introduction.md`, `diagrams/` in [simonbrowndotje/c4model](https://github.com/simonbrowndotje/c4model); site [c4model.com](https://c4model.com/)]

- **Levels as zoom.** C4 calls its diagrams maps of the code at several levels of detail, zoomed like an online map.
- **Each level has its own audience.**
  - Context: everyone, technical or not.
  - Containers: technical people.
  - Components: only if it adds value, and possibly generated.
  - Code: optional and not recommended, because tools give it on demand.
- **Enough for most teams.** Context plus containers.
- **Failures it names.** Mixing levels of abstraction, and an unclear order in which to read the diagrams.
- **Each diagram stands alone.** It should make sense without a narrative.

**arc42** [read: template sections 01, 03, 04 and 05 in [arc42/arc42-template](https://github.com/arc42/arc42-template); site [arc42.org](https://arc42.org/)]

- **Order.** Goals and stakeholders, constraints, context and scope, solution strategy, then the building blocks.
- **Context and scope.** The system is shown as a black box with its partners.
- **Building block view.** It is compared to a floor plan and refined level by level: level 1 is the system as a white box with black-box children. Deeper levels refine only the blocks that matter.

**Architecture decision records** [read: example ADR `doc/adr/0001-record-architecture-decisions.md` in [npryce/adr-tools](https://github.com/npryce/adr-tools); snippet for Nygard's [original post](https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions)]

- An ADR is short, numbered and has four parts: context, decision, status and consequences.
- It is never edited, only superseded.
- The why is kept apart from the what.

**ARCHITECTURE.md (matklad, 2021)** [read: `content/posts/2021-02-06-ARCHITECTURE.md.dj` in [matklad/matklad.github.io](https://github.com/matklad/matklad.github.io); site [matklad.github.io](https://matklad.github.io/2021/02/06/ARCHITECTURE.md.html)]

- **The claim.** A newcomer takes about twice as long to write a patch, and about ten times as long to find where to make it. A core contributor has a mental map; a newcomer reads files in a near-random order.
- **The cure.** A short document holding only things unlikely to change. It gives a bird's eye view of the problem, then a codemap that answers "where is the thing that does X" and "what does this thing do".
- **Scope.** The map covers the country, not each state.
- **Names, not links.** Important things are named but not linked, so the reader uses symbol search.
- **Invariants.** They are stated explicitly, especially ones that are an absence, such as "this layer never imports that one".
- **Boundaries.** Boundaries between layers are pointed out.

### 1.3 Code-understanding tools

Most of these were seen only as snippets. Nothing in this section is a claim about a product beyond what the marked source says.

- **Sourcegraph** [snippet: [code navigation docs](https://sourcegraph.com/docs/code-navigation), [notebooks blog](https://about.sourcegraph.com/blog/notebooks-ci)].
  - It opens on search.
  - Detail comes from a result through hover, go to definition and find references.
  - Navigation has two tiers: search-based with no setup, and precise when an index is uploaded.
  - Notebooks mix Markdown with live code and query blocks, and are suggested for onboarding.
  - No independent user feedback on onboarding was found.
- **GitHub Copilot, exploring a repository** [snippet: [GitHub tutorial](https://docs.github.com/en/copilot/tutorials/explore-a-codebase), [VS Code guide](https://code.visualstudio.com/docs/agents/guides/explore-a-codebase), [changelog 2026-03-11](https://github.blog/changelog/2026-03-11-explore-a-repository-using-copilot-on-the-web/)].
  - The suggested first prompts ask for the purpose and an architecture overview with evidence, then narrower questions.
  - The VS Code guide advises starting from one behaviour rather than asking for an explanation of the whole repository.
  - A file-structure view was added beside the chat.
- **CodeSee** [snippet: [TechTarget](https://www.techtarget.com/news/CodeSee-brings-code-mapping-tool-to-enterprise-developers/860893/), [GitKraken press release](https://gitkraken.com/press/gitkraken-acquires-codesee-launches-devex-platform), [Product Hunt](https://www.producthunt.com/products/codesee/reviews)].
  - **What it was.** Automatically generated, self-updating maps of a codebase, plus hand-made tours through tricky parts.
  - **What users said.** A customer quoted by TechTarget claimed onboarding time was halved; the article does not verify this. Reviews were positive but few.
  - **What happened.** GitKraken announced the acquisition in May 2024 and folded the maps into its own platform. A staff post found by search gives a closing date that conflicts with the announcement.
  - **The lesson.** No post-mortem or public reason for the end was found, so the lesson cannot go beyond this: maps plus tours had praise and an onboarding claim, and still did not stand alone as a product.
- **Swimm** [snippet: [playlists](https://swimm.io/blog/documentation-playlists), [The New Stack](https://thenewstack.io/swimm-helps-new-dev-hires-stay-afloat-with-continuous-documentation/)].
  - Docs live in the repository and are tied to real code tokens.
  - Small code changes update the docs automatically; larger ones mark a doc as needing review.
  - A newcomer starts from a playlist curated by a person, not from the code.
- **CodeScene** [snippet: [hotspots docs](https://codescene.io/docs/guides/technical/hotspots.html), [G2 reviews](https://www.g2.com/products/CodeScene/reviews)].
  - It draws a zoomable circle packing of folders and files, sized by lines and coloured by code health.
  - Reviewers describe first-time onboarding as hard because of the terminology and the many advanced features.
- **SciTools Understand** [snippet: [graphs docs](https://docs.scitools.com/graphs/index.html)].
  - Graphs are opened from a chosen entity or architecture: hierarchy, and depends-on or depended-on-by.
  - It is a toolbox with no guided start.
- **Sourcetrail** [read: [GitHub repository](https://github.com/CoatiSoftware/Sourcetrail); snippet: [issue 296](https://github.com/CoatiSoftware/Sourcetrail/issues/296), [It's FOSS](https://itsfoss.com/sourcetrail/)].
  - The repository was archived in December 2021. Its stated reasons are in a blog post that could not be opened.
  - Snippets show a maintainer saying in 2018 that the team could not keep up with language requests. After going open source the project relied on donations that reportedly fell short.
  - **The lesson.** A deep, precise, per-language analysis tool is expensive to keep alive; coverage is the trap.
  - Its interface, a graph centred on a searched symbol beside the code, is [unverified].
- **DeepWiki and generated repository wikis** [snippet: [Devin docs](https://docs.devin.ai/work-with-devin/deepwiki), [OpenWrt forum](https://forum.openwrt.org/t/important-consideration-deepwiki-ai-generated-docs-may-contain-inaccuracies/249471), [The Register on Google Code Wiki](https://www.theregister.com/2025/11/17/google_previews_code_wiki/)].
  - **What they start with.** The wikis open on an architecture overview with diagrams and links to source.
  - **Criticism.** Errors stated with confidence, such as a page that describes a build system the project never used. Pages go stale and maintainers cannot remove them. The wikis are good where they restate existing docs and weak where there are none.
  - **Where they help.** Some maintainers send newcomers to them for the diagrams.
- **Code cities** [snippet: [Wettel, Lanza and Robbes, ICSE 2011](https://www.inf.unibz.it/~rrobbes/p/ICSE2011-codecity.pdf); [Romano et al. 2019](https://www.inf.usi.ch/faculty/lanza/PUBS/J/Roma2019a.pdf); [Merino et al.](https://boris.unibe.ch/126936/8/Meri18a-postprint.pdf); read: [CodeCharta README](https://github.com/maibornwolff/codecharta)].
  - **Controlled experiments.** One with 41 participants found CodeCity gave significantly more correct answers in less time than an IDE plus a spreadsheet. A 2019 study found cities, on screen and in VR, beat an IDE on correctness.
  - **The field's evidence is thin.** A survey found most software visualisation papers lack a strong evaluation.
  - **What the evidence covers.** These results are about answering specific questions, not about open-ended learning.
  - **CodeCharta.** It moves from overview to detail by focusing a folder and switching between linked metric, word and dependency views.

### 1.4 Maps and games

All [snippet].

- **Semantic zoom.**
  - The Pad++ papers define semantic zoom as changing what an object shows, not only its size, as you zoom ([CHI 94 paper](https://www.cs.umd.edu/projects/hcil/jazz/learn/papers/chi-94-pad.pdf)).
  - Shneiderman's mantra is "overview first, zoom and filter, then details on demand". It adds history and relate as tasks ([1996 paper](https://drum.lib.umd.edu/items/155a868e-fb83-4115-9899-9187ea8c0498)).
- **Web maps.**
  - In OpenStreetMap's standard style, each feature has its own start zoom. Labels on features only a few pixels in area are skipped ([OSM Carto](https://wiki.openstreetmap.org/wiki/OpenStreetMap_Carto)).
  - Mapbox places labels by priority and hides those that collide ([label placement](https://docs.mapbox.com/help/dive-deeper/optimize-map-label-placement/)).
  - Google says it tunes when points of interest and road labels appear per zoom range, and treats zoom as a strong signal of intent ([blog](https://mapsplatform.google.com/resources/blog/deeper-map-customization-zoom-level-customization-and-industry-optimized-map-styles/)).
  - Cartographic generalisation does its work with a few operators: select, simplify, aggregate, displace ([course notes](https://courses.ems.psu.edu/geog486/book/export/html/913)).
- **Games.**
  - **Super Mario Bros 1-1.** The level teaches by its layout: the first enemy forces a jump, and placement teaches the rest. The designer describes it as making the player understand gradually and naturally ([Game Developer](https://gamedeveloper.com/design/how-miyamoto-built-i-super-mario-bros-i-legendary-world-1-1)).
  - **Breath of the Wild.** Its starting area is a walled-off miniature of the whole world. Its one required tower teaches that towers reveal the map, and they reveal terrain and names, not a checklist ([Wikipedia](https://en.wikipedia.org/wiki/Great_Plateau), [GamesRadar](https://www.gamesradar.com/finally-zelda-breath-of-the-wild-fixes-open-worlds-by-not-telling-you-anything)).
  - **Icon clutter.** Open-world maps where a tower reveals a pile of activity icons are widely criticised ([PC Gamer](https://www.pcgamer.com/valhalla-contains-ubisofts-best-open-world-activities-yet), [Inverse](https://www.inverse.com/gaming/elden-ring-killed-the-map-game-good-riddance)).
  - **Onboarding advice.** Teach a mechanic at first contact, avoid walls of text, and let players skip ([Apple, onboarding for games](https://developer.apple.com/app-store/onboarding-for-games/)).
- **Wayfinding.**
  - Lynch's *The Image of the City* names five elements people use to hold a city in mind: paths, edges, districts, nodes and landmarks.
  - Which things become landmarks depends partly on how familiar the observer is with the place ([Wikipedia](https://en.wikipedia.org/wiki/The_Image_of_the_City)).

### 1.5 Learning research

All [snippet] (abstracts and bibliographic records).

- **Progressive disclosure.**
  - NN/g: show the primary options first and move the rest to a second step.
  - Two things must be right: the split, and an obvious path to the second level ([NN/g](https://nngroup.com/articles/progressive-disclosure/)).
- **Advance organisers.**
  - Ausubel (1960) proposed giving a short, high-level frame before new material.
  - A 1980 meta-analysis of about 135 studies found a small positive effect, about d = 0.2 on learning and a little more on retention ([Luiten, Ames and Ackerson](https://doi.org/10.3102/00028312017002211)). The effect is real but modest.
- **Cognitive load.**
  - Worked examples beat problem solving for novices (Sweller and Cooper, 1985).
  - Help that serves novices can hurt more experienced learners, the expertise reversal effect ([Kalyuga, Ayres, Chandler and Sweller 2003](https://doi.org/10.1207/S15326985EP3801_4); [20-year review, 2019](https://link.springer.com/article/10.1007/s10648-019-09465-5)).
- **Program comprehension.**
  - **Brooks (1983).** Comprehension is top-down: a hypothesis from domain knowledge is refined against the code. Beacons, recognisable names and idioms, confirm or reject it.
  - **Pennington (1987).** With 80 professionals, control-flow knowledge dominated early understanding; the mapping to real-world function came later and depended on the task.
  - **Letovsky (1986).** Programmers are opportunistic, forming what, why and how conjectures.
  - **Von Mayrhauser and Vans (1995).** On large code, programmers switch between top-down and bottom-up ([summary](https://sites.cc.gatech.edu/reverse/repository/cogmodels.pdf), [von Mayrhauser and Vans](https://www.cs.kent.edu/~jmaletic/cs69995-PC/papers/von_mayrhauser-1995.pdf)).
  - **Storey (1999).** Derives design elements for exploration tools from these models ([JSS](https://doi.org/10.1016/S0164-1212(98)10055-9)); the list itself was not seen. That it includes orientation cues and support for both directions is [unverified].
- **Questions developers ask.**
  - Sillito, Murphy and De Volder catalogue 44 questions in four groups: finding a focus point, building on it, understanding a subgraph, and relating subgraphs ([TSE 2008](https://doi.org/10.1109/TSE.2008.26)).
  - The grouping was read from the thesis contents.
- **Onboarding.**
  - **Dagenais et al. (2010, 18 IBM projects).** Early experimentation, internalising structures and cultures, and checking one's own progress shape how newcomers settle in ([ICSE](https://dx.doi.org/10.1145/1806799.1806842)).
  - **Steinmacher et al.** "Finding a way to start" is one of five groups of barriers for open-source newcomers ([chapter](https://link.springer.com/10.1007/978-3-642-55128-4_21)).
  - **Ko, DeLine and Venolia (2007).** Design intent and rationale were the hardest needs to meet; developers often had to put the question off because only a coworker knew ([paper](https://faculty.washington.edu/ajko/papers/Ko2007InformationNeeds.pdf)).
  - **LaToza, Venolia and DeLine (2006).** Developers keep a mental model and avoid written design documents ([paper](https://www.st.cs.uni-saarland.de/edu/empirical-se/2006/PDFs/latoza06.pdf)).
  - **LaToza and Myers (2011).** Control-flow questions are frequent and hard ([paper](https://people.cs.gmu.edu/~tlatoza/papers/vlhcc2011.pdf)).
  - **Code Compass (2024).** A formative study says existing tools give no clue to entry points ([arXiv](https://arxiv.org/abs/2405.06271)).
  - **Not found.** No study directly testing "start from main" or "documentation before code" for whole repositories.
- **Visualisation for comprehension.**
  - Storey, Wong and Müller compared Rigi, SHriMP and SNiFF+ with 30 students. Users of the nested-graph tools went to the subsystem hierarchy first ([paper](https://www.st.cs.uni-saarland.de/edu/empirical-se/2006/PDFs/storey98.pdf)).

## 2. Principles that recur

1. **Name a few big pieces first, and say that detail comes later.**
   - Godot introduces four concepts on purpose to keep load low.
   - Rust says "for now" and names the later chapter.
   - React's first step is boxes around parts.
   - C4's context and containers levels are enough for most teams.
   - matklad's codemap covers the country, not the states.
   - Advance organisers give a small but real gain.
2. **Show the destination, or something working, before the parts.**
   - Godot and React show the finished game.
   - Django runs a server in part 1.
   - Diataxis: show where the learner is going and give visible results early.
3. **One level of abstraction at a time; never mix levels or kinds of content.**
   - C4 names mixed levels as a common failure.
   - Diataxis keeps explanation out of tutorials.
   - Pad++ semantic zoom changes the representation, not just the size.
   - Map styles give each feature a start zoom.
   - Cognitive load theory explains why.
4. **The deepest level is optional and on demand.**
   - C4 does not recommend the code level.
   - arc42 refines only the blocks that matter.
   - Shneiderman: details on demand.
   - Godot collapses a scene to one node.
5. **Purpose, context and boundaries come before internals.**
   - arc42: goals, then context, then strategy, then blocks.
   - C4: context first.
   - matklad: the problem first; invariants and boundaries stated.
   - Brooks: understanding starts from a domain hypothesis.
6. **Start from a focus point and a question, not from everything.**
   - Sillito: find a focus point, then expand.
   - VS Code advises starting from one behaviour.
   - Sourcegraph opens on search.
   - Steinmacher: "finding a way to start" is a barrier in its own right.
   - Entry points are what tools fail to show (Code Compass).
7. **Follow control flow from an entry point to make the parts make sense.**
   - Pennington: control flow dominates early understanding.
   - LaToza and Myers: control-flow questions are frequent and hard.
   - The Rust and Django tutorials each follow one program through.
8. **Teach by doing, at first contact, and let people skip.**
   - Mario 1-1 teaches through its layout.
   - Breath of the Wild has one contained starting area.
   - Game onboarding advice: tips at first contact, skippable.
   - Worked examples help novices; expertise reversal says to fade the help.
9. **Every claim checkable against the code; the why kept with it.**
   - Brooks: beacons.
   - DeepWiki: confident errors and stale pages.
   - Swimm: docs coupled to code and flagged when they drift.
   - ADRs and Ko et al.: rationale is the hardest need to meet.
10. **Few, persistent landmarks and a stable layout; a reveal that names places rather than piling up icons.**
    - Lynch: landmarks, districts, paths.
    - Breath of the Wild: towers reveal terrain and names.
    - Criticism of icon-cluttered open-world maps.
    - CodeScene reviewers: jargon and too many features at first.

## 3. What this means for Atlas

### 3.1 What the SDD already gets right

| SDD | Matches principle | Note |
| --- | --- | --- |
| Five zoom levels with different content per level (4.2) | 3, 4 | This is semantic zoom and C4-style levels. Code level opens the code panel on demand. |
| Landmarks: ten highest-reach files labelled at every level (4.1, 10) | 10 | Lynch's landmarks, computed and stable. |
| Stable geography and role order west to east (1, 4.3) | 10 | A learned map stays learned. |
| Briefing on first open (11.1, 17.6) | 1, 5 | An advance organiser built from computed facts. |
| Reading order: entry points first, then by reach (11.3) | 6, 7 | Matches the evidence on entry points. |
| Flows from entry points, played step by step (7) | 7 | The most direct answer to "control flow dominates early understanding". |
| Grounding contract: every claim cites file and line (12.2) | 9 | The fix for the DeepWiki failure. |
| Depth switch: Plain, Developer, Expert (11.4) | 8 | Fits expertise reversal. |
| Tours as committed TOML, stops that follow symbols and go stale visibly (11.2) | 9 | Coupled to code, like Swimm's approach. |
| Generated and vendored code collapsed (4.1) | 4 | Hides what a learner does not need. |
| "History of this" (11.8) | 9 | The why next to the what. |
| Explored fog and progress per district (11.7) | 8 | Dagenais: checking one's own progress. |

### 3.2 What the plan does that the evidence argues against

1. **The teaching layer is built last.**
   - **The plan.** M1 to M3 build zoom, floors, edges, lenses and flows. The briefing, tours and reading order wait for M4 (SDD 23.1).
   - **The effect.** Until then, a first open shows the detail tools with no big picture.
   - **The evidence.** Every tutorial in 1.1 does the opposite, and the outside feedback on the demo says the same thing.
   - **The proposal.** Pull the computed parts forward. `usability-ideas.md` 6.1 already proposed the briefing; this research strengthens the case.
2. **The briefing is ten rows at once.**
   - **The plan.** SDD 11.1 lists ten parts, from "What this is" to "Watch out".
   - **The evidence.** An advance organiser is short; Godot names four ideas; C4 says context plus containers is enough.
   - **The proposal.** Ten rows on one page is a reference card, not an organiser. Lead with three (what this is, its main parts, its front door) and fold the rest one click away (progressive disclosure).
3. **"Watch out" and risk are in the first view.**
   - **The plan.** Risk-marker density and cycles are briefing rows.
   - **The evidence.** A newcomer who does not yet know the parts cannot use a list of warnings; it is the icon-pile problem.
   - **The proposal.** Keep the row, folded, and keep risk markers off the first view.
4. **Lenses are shown as an equal list of 19.**
   - **The plan.** SDD 9 offers nineteen lenses side by side.
   - **The evidence.** CodeScene reviewers found jargon and too many features at first.
   - **Not against the SDD.** Structure is the default, which is right.
   - **The proposal.** The interface should not ask a newcomer to choose a lens in the first minutes. `usability-ideas.md` 10.1, lenses named as questions, also helps.
5. **AI-only generated tours.**
   - **The plan.** SDD 11.2 has authored tours and AI-generated tours.
   - **The effect.** With AI off, the default, a newcomer to a repository with no authored tour has no guided start.
   - **The evidence.** This contradicts principle 2 and SDD 1's "useful with AI off". `usability-ideas.md` 6.2 proposed a deterministic tour; this research supplies its stop list (3.3).
6. **Four coach marks at first open.**
   - **The plan.** SDD 17.6 shows move, zoom, select and ask once, together, after the first index.
   - **The evidence.** Game onboarding advice is to teach at first contact.
   - **The proposal.** A mark the first time the user reaches Symbols level ("each stripe is a function, top to bottom in file order") teaches better than four marks before anything has happened. This is a change to timing, not to content.
7. **Learning mode fog per building.**
   - **The plan.** SDD 11.7 fogs every building not yet opened.
   - **The evidence.** In a 10,000-file repository that is a completion checklist nobody finishes; criticism of icon-cluttered maps applies.
   - **Hold for now.** The evidence is weak either way. Measure it (section 5) before changing it.

### 3.3 What is missing

1. **A purpose line per district.**
   - **The gap.** C4's containers diagram and matklad's codemap answer "what does this part do" for each big piece. Atlas labels districts with names only.
   - **The proposal.** A second line from the archetype (SDD 5.2) and the unit's own description (the `description` field of `Cargo.toml` or `package.json`, or the first line of a README in that folder), with no AI.
   - **Prior work.** `usability-ideas.md` 6.5 proposed the archetype half.
2. **A deterministic first tour with a fixed shape.** See 3.4.
3. **Start from a question.**
   - **The gap.** Sillito's first step is finding a focus point. SDD 11.3 builds a reading order for a district only.
   - **The proposal.** A reading order from any focus point: a search result, a topic match (decision 0038) or a selected file. It lists entry points that reach it, then the focus point, then what it calls.
4. **The repository's own big picture.**
   - **The gap.** Many projects already have an `ARCHITECTURE.md`, a docs folder or ADRs: the human-written why that Ko et al. found hardest to get. SDD 11.1 reads only the README's first paragraph.
   - **The proposal.** The briefing links these files and puts them on the map as slabs (documentation buildings) in the first view, with no AI and no new marks.
5. **Boundaries and invariants in words.**
   - **The gap.** matklad's strongest advice is to state what never depends on what. SDD 6.4 has boundaries.
   - **The proposal.** Facts such as "Nothing in `core` imports `ui`" are computed from edges and could be briefing lines, true by construction.
6. **A rule for the first view.** The SDD says what each zoom level can show; it does not say what a newcomer sees before touching anything. 3.5 and 3.6 propose one.
7. **A way to measure teaching.** The M1 findability kit measures finding named things, not learning. See section 5.

### 3.4 The first five minutes with an unfamiliar repository

**Without AI** (the default). Times are targets for a 1,000 to 10,000-file repository on a warm index, not measurements.

| Time | The user sees | The user does | Principle |
| --- | --- | --- | --- |
| 0:00 | The city at Systems level, Structure lens. Labelled: district names, each with a purpose line, and the top landmarks. Highways between districts. No floors, risk markers or lens numbers. The briefing in the inspector, three lines long: what this is (README first paragraph); its parts ("A Rust command-line tool in 9 packages"); its front door ("Starts in `crates/core/main.rs`"). | Reads three lines. | 1, 5, 10 |
| 0:30 | One button: "Show me around (6 stops, about 3 minutes)". "Skip" is beside it. The folded rows (how to run, outside world, who to ask, where the action is, watch out) are one click away. | Starts the tour. | 2, 8 |
| 0:40 | **Stop 1, the city.** The camera frames everything. "Six districts, west to east: the app, two services, three libraries." Each district lights as it is named. | Next. | 1, 3 |
| 1:10 | **Stop 2, the front door.** The camera flies to the main entry point. Its beacon is lit: "Everything starts here." Before M3, the fallback is the manifest's main or bin target. | Next. | 6, 7 |
| 1:40 | **Stop 3, one path through.** The flow from that entry point plays (SDD 7.4), four to six steps across districts. Each step names its district. Before M3 there is no flow; the stop shows the front door's direct dependencies as lit buildings instead. | Watches, or steps. | 7 |
| 2:30 | **Stop 4, the heart.** The top landmark: "214 files depend on this, directly or through others." | Next. | 10 |
| 3:00 | **Stop 5, the edges of the world.** The docks: databases, services and key libraries the code uses. | Next. | 5 |
| 3:20 | **Stop 6, where to go next.** Three choices: "Find something" (the search box, focused); "Reading order from the front door" (SDD 11.3); "Turn on learning mode". | Picks one. | 6, 8 |
| 3:40 to 5:00 | The user explores. The first time they reach Files level and then Symbols level, one short mark explains what is new there. | Explores. | 8 |

**With AI on**:

- **What changes.**
  - The "what this is" line becomes a cited paragraph at the chosen depth.
  - Each stop's text is rewritten by the model in plain sentences, each cited (SDD 12.2).
  - Stop 6 adds "Ask a question" with starter questions drawn from this repository's topics (decision 0038).
- **What stays the same.** The stop list is computed, so the tour is the same with or without a model, and the AI only words it. This keeps "the map is computed" and makes the tour testable. SDD 11.2's AI-generated tours ("Follow one request", "How data is stored") remain as later, optional tours.

**What must never be shown first:**

- floors, symbol names or code
- risk markers, cycle loops or a "watch out" list
- all edges at once (a hairball)
- lens numbers or a lens picker
- generated, vendored or test code at equal weight
- a list of every briefing row at once
- a wall of help text before the user has done anything
- an uncited AI claim

### 3.5 What the map shows at each zoom level for a learner

This uses only marks the SDD already has (4.1, 4.2); it is a rule for the learner's default, not new marks.

| Level | Learner sees | Held back until asked |
| --- | --- | --- |
| 1 Systems | District names with purpose lines, top landmarks, highways between districts with direction, docks for outside services, entry-point beacons (M3) | Building labels, lens values, risk, cycles, per-file edges |
| 2 Modules | Module names, building blocks by kind, highways between modules; the district's purpose line moves to the breadcrumb | Floors, file-level edges, risk |
| 3 Files | File names, shapes by kind, bundles plus exact arcs for the focused file; hover card with plain facts (`usability-ideas.md` 6.4) | Symbol names, lens numbers unless a lens is chosen |
| 4 Symbols | Floors with symbol names; call arcs for the focused floor only; a one-time mark on first arrival | Every other file's floors |
| 5 Code | The code panel at the symbol, with the summary (AI) or doc comment above it | — |

### 3.6 How this fits decision 0038 and `usability-ideas.md`

- **Topic search.** Topic search (decision 0038) is the learner's "start from a question" for people who do not know the names yet. It feeds the reading order from a focus point (3.3 item 3) and the starter questions at stop 6.
- **Highlight set.** Its "matches keep their lens colour, the rest dims" rule is the same drawing a tour stop uses to light a district or a path. One mechanism serves both.
- **`usability-ideas.md` 6.2, the deterministic tour.** This research supports it and gives it a fixed shape (3.4).
- **`usability-ideas.md` 10.2, Plain view.** The evidence does not argue for a separate mode. It argues for a better default first view for everyone, with detail on demand (principles 3 and 4). A good learner default may make Plain view unnecessary, so Plain view is worth deciding after the first view is measured.

## 4. Ranked features and changes

Sizes are guesses from reading the SDD and `usability-ideas.md`, not estimates from a plan: S is one story, M is two or three stories, L is more. Milestones follow SDD 23.1 and decisions 0037 and 0038.

| Rank | Feature or change | Size | Milestone fit | SDD touched | New to SDD? |
| --- | --- | --- | --- | --- | --- |
| 1 | **Short briefing, computed, pulled forward.** Three lines first (what this is, parts, front door), the other rows folded; built from data M2 has, rows needing M3 say so. | M | End of M2 interface half | 11.1, 17.6, 23.1 | Partly: the briefing exists; the order, the fold and the earlier milestone are new (`usability-ideas.md` 6.1) |
| 2 | **"Show me around": a deterministic six-stop tour** with the fixed shape in 3.4; AI only rewords it. | S after tour playback, M before | M2 end with the fallbacks; M3 adds the flow stop | 11.2 | Yes (`usability-ideas.md` 6.2 proposed it; the shape is new) |
| 3 | **First-view rule for a learner:** what Systems level shows on first open, what is held back (3.4, 3.5). | S | M2 interface half | 4.2, 17.6 | Yes |
| 4 | **Purpose line per district** from archetype and the unit's own manifest description or README. | S | M2 (description); M3 (archetype) | 4.1, 5.2, 10 | Yes (`usability-ideas.md` 6.5 had the archetype half) |
| 5 | **Reading order from any focus point:** entry points that reach it, the point, what it calls. | S | M2 after reach and search; M3 adds entry points | 11.3 | Partly: 11.3 is per district |
| 6 | **Teach at first contact:** coach marks when the user first reaches each level or first opens the lens list, not four at once at first open; always skippable. | S | M2 interface half | 17.6 | Partly: timing changes |
| 7 | **The repository's own architecture docs in the briefing:** link `ARCHITECTURE.md`, docs folders and ADRs found by the walk, and fly to their slabs. | S | M2 | 11.1 | Yes |
| 8 | **Boundaries and invariants in plain words** in the briefing, computed from edges ("nothing in X imports Y"). | S | M2 after edges | 6.4, 11.1 | Partly: 6.4 has boundaries, not the sentences |
| 9 | **Teaching tasks added to the findability kit** (section 5), recorded alongside the M1 kit and used as a gate later. | S | Kit now; gate at M4 or M6 | 23.1 | Yes |
| 10 | **Learning-mode fog by district** rather than per building, if the tasks in section 5 show per-building fog is ignored. | S | M4 | 11.7 | Change, held for evidence |

**Considered and not ranked:**

- **A separate Plain view.** See 3.6.
- **An AI-generated repository wiki.** The criticism of generated wikis (1.3) argues against it, and SDD 12.4 summaries already cover the useful part with citations.
- **Badges or a completion percentage for the whole repository.** These are checklist pressure with no meaning behind them; `usability-ideas.md` 12 also dropped badges.

## 5. How to measure "it teaches"

The M1 kit (`docs/reports/m1/findability/`) tests finding named things: the participant is told the name and roughly where it is. Teaching is different. The participant should come away knowing the parts and where to work, without being told. The tasks below keep the kit's structure: an unfamiliar repository, a fixed prompt read aloud, a time limit, a pass rule and a results file per participant. They could be added to `tasks.toml` as new kinds.

| Kind | Prompt (example for ripgrep) | Pass rule | Measures |
| --- | --- | --- | --- |
| `explain` | After five minutes with Atlas, map hidden: "Name the main parts of this program and what each does." | At least 4 of the 6 parts in a written answer key, scored by the facilitator. The key comes from the repository's own docs. | Principle 1: the big picture took hold |
| `front-door` | "Where does the program start when you run it?" | Selects the entry file or symbol within 3 minutes. | Principles 6 and 7 |
| `where-to-change` | "You need to add a new output colour option. Which folder would you change first?" | Selects the folder in the answer key within 3 minutes. | matklad's "ten times longer to find where", the main teaching claim |
| `predict` | "Does the `searcher` part use the `regex` part, directly or indirectly?" (yes or no, then show it) | Correct answer within 2 minutes. | Edges and boundaries understood |
| `recall` | Map hidden, after the session: "Sketch the main parts as boxes, where they sit." | Counts correct parts and correct neighbours against the layout. | Lynch-style sketch maps: did the geography stick? |

How to run it:

- **Control.** The same tasks with only the repository open in the participant's editor and its README, on a matched repository. Each participant does both, counterbalanced, as the M1 kit already does for 3D and 2D.
- **Variables recorded.** AI on or off; the tour taken or skipped; time spent before the first task.
- **When.** The tasks can be recorded from the end of M2, when the short briefing and the tour exist. A pass rule needs Jon's ruling (question 4). M6's gate already says "a newcomer completes the briefing and one tour with no help"; these tasks say whether the newcomer learned anything from them.
- **Not verified.** None of these tasks has been run. The answer keys for the four test repositories still need writing, and the prompt above is only an example.

## 6. Questions for Jon

1. **Pull the computed briefing forward to the end of M2, short first?**
   - **The proposal.** Three lines (what this is, its parts, its front door) and the rest folded, instead of all ten rows in M4.
   - **Recommendation: yes.** It is the most direct answer to the demo feedback, and every row except the AI paragraph is computed from data M2 produces. It overlaps `usability-ideas.md` question 6 and the "tour with no AI" question decision 0038 leaves open.
2. **Ship a deterministic "Show me around" tour with the six-stop shape in 3.4?**
   - **The proposal.** The tour exists with AI off, and AI only rewords it when on.
   - **Recommendation: yes.** Without it, a newcomer with AI off has no guided start, against SDD 1's "useful with AI off".
3. **Add a first-view rule to the SDD?**
   - **The proposal.** On first open, Systems level shows only district names with purpose lines, landmarks, highways, docks and beacons. Risk markers, cycles, lens numbers and floors wait until asked.
   - **Recommendation: yes,** as the default for every user's first open, ending when the user changes lens or zoom. Not a separate mode. This may make a Plain view (`usability-ideas.md` question 7) unnecessary.
4. **Measure teaching, and gate on it?**
   - **The proposal.** Add the section 5 tasks to the findability kit, recorded from the end of M2. Gate at M6 on "after five minutes, a newcomer names most of the main parts and picks the right folder for a described change", beside the existing "completes the briefing and one tour".
   - **Recommendation: yes, recorded first and gated later.** Set the pass rule after the first five results, as decision 0028 did for findability.
5. **Coach marks at first contact rather than four at first open (SDD 17.6)?**
   - **Recommendation: yes.** Same marks, shown when the user first reaches the level or control they explain, plus one for the tour. Small change, M2.
6. **Use the repository's own architecture documents?**
   - **The proposal.** The briefing links and flies to `ARCHITECTURE.md`, docs folders and ADRs found by the walk, and a district's purpose line comes from its manifest description or README.
   - **Recommendation: yes.** It is computed and honest, and it uses what the project's people wrote, which the research says is the hardest thing to get.
