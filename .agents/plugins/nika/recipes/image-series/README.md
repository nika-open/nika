# image-series

**Intent.** Draw N variants of one prompt on agent seats over ACP, in one parallel wave, with a classified fallback seat.

**Shape.** `clean + stamp → admit + plan → start → draw ×N (child per variant: Antigravity, else Codex) → ranked → some_delivered + gallery → save_gallery + save_manifest`: 11 tasks in 7 waves, 1 of them slow (a model call, a fetch or a child run). Each variant is one seat session that rewrites the request for its own art direction and draws in the same turn, and every variant starts at once; each runs a child that asks Antigravity and, only when it delivers nothing, Codex, keeping why Antigravity failed (quota, capacity, sandbox, sign-in).

**Change.** `directions` (distinct art directions); the seats' models (from the seat's own answer, never from memory); `count`; `.agents/agents/art.md`.

**Limits.** on nika 0.128.0 the run's static cost floor counts each child seat run at an API list price, so `--max-cost-usd` must clear about $1.10 per variant although seats spend quota, not dollars. Run it from this folder, where the `art` profile is.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Rehearsal: none: a seat draws nothing under the mock; `nika run workflow.nika --dry-run --var prompt=...` shows 7 waves. Measured: live on nika 0.128.0, 2026-12-16: Antigravity 15.3 s for one image, 19.4 s for two at once; a serial rewrite → draw → judge pipeline took 90 s for four; with Antigravity's quota spent, both variants fell back to Codex, four images in 63 s.
