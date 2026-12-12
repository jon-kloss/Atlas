# Zoom levels: a level stays in force for at least 200 ms

Date: 2026-12-12
Decided by: Jon
Status: accepted

## Context

SDD 4.2 switches between zoom levels on how large things appear, with a 10% band. Story #100 measured, on the 1,000,000-building synthetic city over the scripted flight (Linux container, logic only, nothing seen on screen), 24 level changes, 20 of them in about 200 frames at street level and some one frame apart. The band holds; a different building becomes "the building nearest the centre" every frame while the camera moves.

Two fixes were put to Jon (QUESTIONS 34): (a) measure the median of the 96 buildings nearest the centre, which changes what the Symbols level means; (b) keep the nearest building and hold a level for at least 200 ms. Jon, 2026-12-12: "go with the 200 ms minimum stay".

## Decision

A zoom level stays in force for at least 200 ms (the length of the cross-fade) before the next switch. The measures in the SDD 4.2 table are unchanged: Files to Symbols still looks at the building nearest the centre.

## What follows

- SDD 4.2 gains the sentence "A level stays in force for at least 200 ms before the next switch."
- #100 ships with the 200 ms stay as the default. The neighbourhood median stays out of the product.
- Accepted cost: while flying low and fast the level can still switch up to five times a second. To be looked at on Jon's Mac once the viewer shows levels.
