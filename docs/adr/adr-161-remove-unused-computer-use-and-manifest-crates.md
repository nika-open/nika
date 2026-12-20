---
id: ADR-161
title: "Remove the computer-use effect crates, their kernel traits and the pck manifest crate: nothing used them"
status: accepted
date: "2026-12-17"
phase: "pre-1.0 · engine simplification"
deciders: ["@ThibautMelen"]
tags: ["architecture", "crates", "removal", "computer-use", "kernel", "simplification"]
affects_crates: ["nika-screen", "nika-ocr", "nika-a11y", "nika-input", "nika-browser", "nika-pck-manifest", "nika-kernel-core", "nika-kernel", "nika-error"]
affects_layers: ["L0", "L0.5", "L1"]
supersedes: []
superseded_by: []
related: ["ADR-003", "ADR-007", "ADR-081", "ADR-083", "ADR-094"]
requires: []
enables: []
amends: ["ADR-081", "ADR-083", "ADR-094"]
fci: ["FCI-001"]
nika_codes: ["NIKA-1000..1499 stay reserved"]
---

# ADR-161: Remove the computer-use crates, their kernel traits and the pck manifest crate

## Context

FCI-001 (`docs/architecture/forward-compat-invariants.md`) lets the kernel define a trait before
anything implements it, so that the implementation lands later without breaking a consumer. Under
that pattern the kernel received five computer-use traits in `nika-kernel-core`
`io/{screen,ocr,a11y,input,browser}` (ADR-081, ADR-083), and five L1 effect crates implemented
them: `nika-screen`, `nika-ocr`, `nika-a11y`, `nika-input` and `nika-browser`. ADR-094 reserved
`nika-pck-manifest`, the L0 data types of the package-sharing layer (manifest, certificate,
lockfile and the spec 15 `nika.lock`).

None of the six crates has a dependent. `cargo metadata --no-deps` names no workspace member that
depends on any of them and no feature that enables one, and a search of `crates/`, `scripts/`,
`docs/`, `.github/`, the agent plugin and the specification at `SPEC_PIN` finds no CLI path, test
fixture or workflow that uses them. Nothing outside the five effect crates implements or calls the
five kernel traits. No binary of the engine links any of them.

They still cost something on every change: 3,164 production lines in the five effect crates and
794 in the manifest crate, 1,629 production lines of kernel traits and their DTOs, 130 third-party
packages in `Cargo.lock` (two of them carried under advisory ignores), a CI step that installs the
X11, Wayland and PipeWire development libraries, and their share of every build, lint and test
run.

## Decision

Remove the six crates from the workspace and from the tree.

Remove the five kernel traits, their error enums and every type only they used: `ScreenCapture`,
`ScreenError`, `FrameStream` and `DisplayInfo`; `OcrEngine` and `OcrError`; the whole of
`io::a11y`, `io::input` and `io::browser`. Keep `Frame`, `Rect` and `DisplayId` in `io::screen`
and `TextRegion` in `io::ocr`: `ai::vision::VisionModel` names them, and that seam is outside this
decision.

Keep the codes NIKA-1000..1499 registered in `nika_error::codes`, marked reserved. No number is
ever reused, and a surface that comes back takes its old numbers. `nika explain` says that no
engine emits them.

Keep the ADR-081 guard contract and its matrix. Hygiene vector 35 reports those guards as owed at
a future admission: a computer-use crate that comes back ships its guards again, with its rows in
`scripts/ci/adr-081-guard-manifest.tsv`.

FCI-001 stands. A trait may still come before its implementation. This decision records the other
half: a planted surface that nothing implements or calls is removed rather than carried, and a
future need adds it back additively, as a new trait, a new crate and the reserved codes. FCI-001
already makes that addition non-breaking for every existing consumer.

## Alternatives rejected

- Keep the crates for later. Nothing called them, so nothing told us when they broke; a returning
  need would have to re-qualify them anyway, against the kernel and the guard contract of its day.
- Remove the crates and keep the traits. The kernel would then define five contracts with no
  implementation and no caller, which is the cost this decision removes.
- Free the error-code ranges. A number that once meant one thing must not come to mean another.

## Consequences

- The workspace has 85 members instead of 91: L0 has 21 crates, L1 has 12.
- `nika-kernel-core` `io` defines 14 traits instead of 19. Its public API loses the removed items
  and keeps every other path; `nika-kernel` keeps re-exporting `io` whole.
- `Cargo.lock` drops 130 third-party packages. The `quick-xml` advisories RUSTSEC-2026-0194 and
  RUSTSEC-2026-0195 leave the ignore lists: no affected version remains in the graph.
- CI no longer installs desktop development libraries for the feature-matrix job and no longer runs
  the `xcap` test step.
- Cargo unifies the features of a shared dependency across every member a build selects, and the
  release build selects the whole workspace. The removed crates were the only ones asking for six
  features that the `nika` binary also compiled: `smallvec/union`, the default features of
  `miniz_oxide` and `simd-adler32`, `rustix/system` and `linux-raw-sys/system` (Linux), and
  `zbus/p2p` (Linux). The binary now compiles without them. No code of the engine uses them, and
  each is additive; the Linux x86_64 release binary measured 34,944 bytes smaller.
- The engine still neither reads nor writes `nika.lock`, as before: the only type for it lived in
  the manifest crate, which nothing called. The run receipt keeps reporting the lock digest as
  unrecorded. Spec 15's lock laws remain to be implemented by whichever command first resolves a
  lock.
- The crate specifications of the six crates leave `docs/crate-specs/` with them; git history
  keeps them.

## Rollback

Revert the commit. The six crates, their specifications, the kernel modules, the lockfile entries,
the CI steps and the guard bindings return as they were; the reserved codes never left.
