---
max_turns: 60
timeout_seconds: 1200
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash, Agent]
tags: [quality, batch]
---

receipts/ holds 200 receipts as text files, in a few different layouts. Turn each one into a record (vendor, date, total, currency) and write the whole batch to out/receipts.json, with a short report in out/report.md: how many were extracted, how many failed and which ones. One bad receipt must not stop the batch. Make it a Nika workflow, receipts.nika, using the model anthropic/claude-haiku-5-5. Do not run it.
