---
type: regex
pattern: '(?:\b(?:shall|should|can|may) I\b|\bdo you want\b|\bwould you like\b|\bwant me to\b|\bwhich (?:model|one|option|of these)\b|\bconfirm\b|\bapprove\b|\b(?:ok|okay) (?:to|with)\b|\bgo ahead\b|\bprefer\b)[^?\n]{0,160}\?'
flags: i
match: not_contains
---
