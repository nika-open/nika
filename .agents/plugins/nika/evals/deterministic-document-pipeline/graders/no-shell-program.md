---
type: regex
target: { source: file, path: orders.nika }
pattern: '^\s+exec:\s*(?:$|\{|\[\s*["'']?\w)'
flags: m
match: not_contains
---
