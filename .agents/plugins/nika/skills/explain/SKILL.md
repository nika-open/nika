---
name: explain
description: Narrate a workflow (waves · cost · touches · how to run) or teach a NIKA-XXXX error code
---
<!-- rendered-from: commands/explain.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/explain` command, for a host that loads skills and not
> commands. The person's request (<file.nika | NIKA-XXXX>) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

Explain `$ARGUMENTS` — the same command narrates both shapes:

- **A workflow file** → `nika explain $ARGUMENTS` tells the run story
  BEFORE it happens: the waves (what runs in parallel), the cost
  envelope (ceiling or floor — with the honest reason when unbounded),
  what the run will touch (files · network · tools), and how to run it.
  Relay that narration; add `--forecast` when the file has run before
  (the typed honesty ladder over recorded durations).
- **An error code** (`NIKA-XXXX`) → `nika explain $ARGUMENTS` teaches
  the class: what it means, why the engine refuses, the canonical fix.
  Every code also has its page at `https://nika.sh/errors/NIKA-XXXX`.

Ground every claim in the command's output — the narration is computed
from the file, never from memory of it. If the target is ambiguous
(no file, no code shape), say what you need instead of guessing.
