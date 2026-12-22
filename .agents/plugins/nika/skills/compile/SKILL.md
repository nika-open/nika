---
name: compile
description: Compile a reviewable workflow through the stateless engine core
---
<!-- rendered-from: commands/compile.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/compile` command, for a host that loads skills and not
> commands. The person's request ([exact-skeleton] [explicit-file.nika]) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

Use the single Compile core to preview the requested candidate and its questions.
Arguments: `$ARGUMENTS`.

1. `nika compile --list` lists exact skeletons; `nika try` is read-only discovery.
   Preserve the user's intent: an unsupported natural-language request remains
   incomplete, with no closest-template substitution or invented policy.
   A refusal (« Unresolved clause », « rephrase with explicit operations ») is
   a limit of this reader, not of the job: do not rephrase, write the file
   from the nearest recipe (`/nika:make`).
2. `nika compile <exact-skeleton> --json` previews source-only Check and stable
   questions. Answer explicitly with repeatable `--answer KEY=JSON_LITERAL`.
   `nika compile hello` previews the zero-network mock lesson.
3. Write only to an explicitly requested destination:
   `nika compile <exact-skeleton> <file>.nika --answer ...`.
   Do not infer overwrite consent; an existing file requires explicit `--force`.
4. For an accepted existing source, use
   `nika compile --base <file> --change 'Set const.NAME to JSON_LITERAL' --json`.
   Add `--output <file>` for an explicit edit destination.
   Only existing constants are supported; Graph gate-add and general natural
   language editing remain incomplete. Source revision ownership stays with the caller.
5. Return the candidate/questions and exact diagnostics. Source-only Check is
   not runtime admission. No provider calls, model selection, grants or runs
   follow from Compile; checking with `nika check <file>` and running with an
   authorized `nika run <file>` each require the caller's explicit action.
