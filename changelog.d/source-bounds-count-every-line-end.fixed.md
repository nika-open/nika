- **The parser's stack-safety bounds read lines as the YAML reader does.**
  The indentation and compact block depth limits judge each line the
  reader scans, ended by `\n`, `\r\n` or a lone `\r`, and the hint that
  names a de-commented editor modeline spans that line whatever ends the
  lines above it.
