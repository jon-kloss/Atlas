# An input run made with a hidden window is "not valid" for the gate

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

An input benchmark run whose window was hidden or covered for part of a transport measures WebKit's timer throttling and catch-up bursts, not the shell (Mac run on 2384492: 9.6 ms with the window hidden 13 s, against 2.5 ms clean). The bench now restarts such a transport (PR #57), and the report carries a `WARNING <transport>` note when it still happens.

## Decision

Jon, 2026-12-11 ("yes"): the gate report treats an input report whose gate transport carries the hidden or occluded window warning as **not valid**: neither pass nor fail, the same as a run with fewer than 10,000 events per kind. The budget, the error model and the other verdict rules of decision 0006 are unchanged.
