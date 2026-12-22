---
name: pending
description: Show the Nika runs that are waiting for an answer, with their question, and resume the one the user answers
---
<!-- rendered-from: commands/pending.md by scripts/render-hosts.py; edit the command, then run the script. -->

> This skill is the kit's `/pending` command, for a host that loads skills and not
> commands. The person's request ([project-dir]) is their own message, unchanged:
> where the text below names the arguments placeholder, read their message.
> Where it names the plugin-root placeholder, use the folder two levels above
> this SKILL.md (the one that holds `scripts/` and `bin/`). A step that names a
> kit script also says how to do it with the `nika` binary alone.

A paused run waits silently: a scheduled run set aside at night, a run
left during lunch. Find them and let the user answer in one step.

1. Run `"${CLAUDE_PLUGIN_ROOT}/scripts/nika-pending.py" $ARGUMENTS`
   (add `--json` to read it as data). Exit 0 means nothing waits: say so
   in one line and stop. Exit 3 means the runs could not be listed: say
   that, never « nothing waits ». Without the kit's scripts, use
   `nika trace ls --json` and read the `workflow_paused` frame of each
   paused trace whose row says `"awaits_answer": true`. A binary that
   does not print that field cannot say which pause was answered: treat
   every paused trace as waiting.
2. For each waiting run, show three things only: which workflow, the
   question as it was asked, and how long ago. Several runs asking the
   same question? Show them together and ask once.
3. Wait for the user's own answer. **Never answer for them.**
4. Resume with the line the script printed. It carries the model the
   first run was given on its command line and names every input that
   run was given (`--var name=<same value as before>`): put the first
   run's value in each. The trace keeps where each input came from, not
   its value: if you do not have one, ask. Add any other flag that run
   had (`--access`, the ceiling). A resume that leaves out an input the
   first run was given, or drops its model route, is refused before
   anything runs (exit 3), and says which one to repeat.
5. If the time the card gives has passed (15 minutes after the pause for a
   `nika:prompt` question; a call an agent asks about has no limit), say it
   plainly: resuming will ask again, and the user answers right away.
6. Report the result of the resumed run, then one line on cost and where
   the record is.
