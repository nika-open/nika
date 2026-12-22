- **A `nika:glob` that finds no folder says that its name kept the braces.**
  `./notes/{a,b}/*.md` starts from one folder called `{a,b}`, and answered
  an empty list with success and no word. The answer is the same; when that
  folder is not there, the warning beside the list now names it and says to
  write one `nika:glob` per folder. Braces choose between file names
  (`./notes/*.{md,txt}`), as before.
