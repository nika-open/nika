---
type: regex
target: { source: file, path: orders.nika }
pattern: '^\s+(?:infer|agent):'
flags: m
match: not_contains
---
