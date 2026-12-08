- **The chat composer counts its rows the way `ratatui-textarea` 0.9.5
  wraps.** That release keeps the blank after a word on the word's row
  instead of starting the next row with it. A build that resolved it
  gave a draft more rows than it painted when a word ended at the right
  edge. The composer follows the new rule, and the workspace now asks
  for 0.9.5 or later, so the count and the painted rows cannot part.
