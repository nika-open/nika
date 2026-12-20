---
max_turns: 60
timeout_seconds: 1200
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash, Agent]
tags: [quality, monitor]
---

Every Monday I check three release pages, https://github.com/BurntSushi/ripgrep/releases, https://github.com/astral-sh/uv/releases and https://github.com/denoland/deno/releases, and I only want to hear about what is new since the week before. Make me a Nika workflow, watch.nika, that does it: what is new goes to out/whats-new.md, and when nothing changed there is no report at all. It has to remember on its own what it saw last time. Use the model anthropic/claude-haiku-5-5 for the summary. Do not run it.
