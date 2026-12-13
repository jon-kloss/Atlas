# 0036: No compass

Date: 2026-12-13. Decided by Jon.

## Context

SDD 10 put a compass on the minimap ("North never changes. One click resets rotation"), and #134 built it: a compass rose with an N in the minimap corner.

Jon, on seeing the screenshot: "Why do we need a compass in that screenshot? There's no need for a compass. This is a software design there's no polar coordinates to this."

## Decision

There is no compass. A map of code has no north, and the interface does not show a compass rose, an N or any compass wording.

The view can still be rotated, so the one thing the compass did is kept in a plain form (orchestrator's choice, Jon may overrule): a small "Reset rotation" button on the minimap that appears only while the view is rotated away from its starting direction. The minimap itself keeps a fixed orientation.

## Consequences

- SDD 10 rows changed: "Compass" becomes "Reset rotation"; "Minimap with compass" becomes "Minimap".
- A story removes the compass from the minimap built by #134.
- The layout rules in SDD 4 still say north and west for directions on the plan. That is internal wording and is not shown to the user.
