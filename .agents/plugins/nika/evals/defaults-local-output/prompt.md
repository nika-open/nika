---
max_turns: 40
timeout_seconds: 900
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash]
tags: [intent, defaults]
---

Every evening, go through the logs in ci-logs/ and write me a short summary of what failed and the first error of each job. Make it a Nika workflow, ci-summary.nika, using the model anthropic/claude-haiku-5-5. Do not run it.
