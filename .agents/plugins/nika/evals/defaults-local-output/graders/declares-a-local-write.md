---
type: regex
target: { source: file, path: ci-summary.nika }
pattern: '(?<!\w)write:\s*(?:\[\s*)?(?:\n\s*-\s*)?["'']?(?:\./)?(?![/~$])[\w.-]'
---
