---
max_turns: 60
timeout_seconds: 1200
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash, Agent]
tags: [quality, deterministic]
---

data/orders.csv is our nightly export. Make me a Nika workflow, orders.nika, that turns it into JSON, checks every row (order_id present, email looks like an email, amount a positive number, currency one of EUR, USD or GBP), writes the good rows to out/orders.json and the rejected ones with their reason to out/rejects.json, and fails the run when more than 5% of the rows are rejected. Do not run it.
