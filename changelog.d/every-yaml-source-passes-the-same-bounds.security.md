- **A workflow, the project file `nika.yaml` and a skill's frontmatter
  pass the same source bounds.** Each is refused with the bound's own
  message, naming the line it judges, when the source is larger than
  4 MiB, a line is indented more than 1024 spaces or opens more than 256
  compact block levels, or the document nests more than 256 levels,
  counted across lines, block and flow.
