# What 60 frames per second means as a pass or fail

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 19 and 23.1 require 60 frames per second but give no statistic or measurement conditions.

## Decision

Measured over the scripted camera path, with vsync off, on a 2560 by 1440 surface in physical pixels. Pass when the 99th-percentile frame time is at most 16.6 ms **and** no frame exceeds 33.3 ms. Every report also gives mean, median, 95th percentile and maximum.
