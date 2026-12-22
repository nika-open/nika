# nika-cli-guard — crate spec

| Field | Value |
|---|---|
| Status | **ADMITTED member** of the `nika-cli` unit (ADR-162 · a size-cap member split on the ADR-110 recipe: one architectural unit in several workspace members). Never a new unit. |
| Layer | **L4 — interface** (the same row as `nika-cli`) · lateral `nika-cli → nika-cli-guard → nika-cli-host`, never back · `publish = false` · re-exported by the operator crate as `nika_cli::verbs::guard`. |
| Design | `nika guard`, the hook's judge. The line: `lex` · `flow` · `span` (words, blocks and `case` as the shell cuts them) · `value` (what the line writes in a variable: it may add a refusal, never remove one) · `cwd` (the folder a command runs in) · `wrap` · `xargs` · `script` · `computed` · `arm` (the commands that start another) · `count` (the reading budget). The run: `ask` (its flags) · `audit` (its file, judged as `nika check` judges it, and what it may spend). The answer: `unread` (what was not read and the rewrite) · the root (payload, verdicts, dialects). |
| LOC budget | ≤25k crate · ≤2500/file · ≤100/fn (ADR-154) — 6 682 lines at the split, which leaves `nika-cli` at 20 267. |
| IMPL | live · `scripts/crate-metrics.sh nika-cli-guard` |
| Crate version | tracks workspace · License `Apache-2.0` · Edition 2024 · Publish `false` |
| ADRs | **ADR-162 (this member)** · ADR-110 (the unit's first member split) · ADR-154 (the size wall) · ADR-092 (the check ladder it judges with) |
| Error range | none minted here: a refusal is a hook answer and an exit code (0 no opinion or allowed · 2 denied · 3 not judged) |

---

## Surface

One function, `run(stdin, command, cwd, human, theme) -> VerbOutput`. Everything else is private. It is a
seam between two members of one unit, not a promise to anyone else.

## What it holds

- It reads the lines that name nika: it judges each run it finds there, and refuses what it finds and cannot
  read. On any other line it gives no opinion, unless `run` follows a command the shell computes: that line is
  refused. The engine's permits hold every run, whatever started it.
- It never executes: no process, no network, no write but the opt-in local metric of an allowed run.
- Its verdict on a file is the one of `nika check`, under the same project; it never clones a rung.
- It reads a bounded amount for one line, and holds a bounded amount of its values. Past either, a line that
  names nika is refused as too long to read, and any other gets no opinion. A word is tried with 16 values at
  most: past them, a line that names nika is refused, for that reason, only where one of them could make a run.

## What it must NOT own

The run and its gates · the check ladder (`nika-check`) and its oracle façade (`nika-cli-host`) · the
hook script and its deadline (the plugin's `guard-run.sh`) · the command's flags (`nika-cli`).

## The tests that admit it

- the guard's own suites moved with their modules: `cargo test -p nika-cli-guard --lib`;
- the historical path holds: `nika_cli::verbs::guard::run` still serves the binary, the teaching-parity suite
  and `crates/nika-cli/tests/guard_e2e.rs`;
- the size gate is green for both crates, and `check-unit-members.sh` refuses a manifest other than
  `nika-cli`'s that names this member.
