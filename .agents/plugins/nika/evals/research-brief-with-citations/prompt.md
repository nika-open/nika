---
max_turns: 60
timeout_seconds: 1200
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash, Agent]
tags: [quality, research]
---

sources.txt lists five pages about the WebAssembly component model. Make me a Nika workflow, brief.nika, that reads all five and writes a one-page brief to out/brief.md: what it is, where it stands, the open problems, and a [n] citation to the source URL after every claim. If a page is down, the brief is still written and says which source was missing. Use the model anthropic/claude-sonnet-5-5. Do not run it.
