---
max_turns: 60
timeout_seconds: 1200
allowed_tools: [Read, Glob, Grep, Skill, Write, Edit, Bash, Agent]
tags: [quality, selection]
---

Make me a Nika workflow, best-of-three.nika, that writes the product description for product.json with three different models (anthropic/claude-sonnet-5-5, openai/gpt-5.2 and gemini/gemini-2.5-pro), has a judge score the three against the product's facts, and keeps the best one: the winner goes to out/description.md, and all three with their scores to out/scores.json. Do not run it.
