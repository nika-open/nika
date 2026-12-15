- **On Linux, the refusal of a confined command says what the launcher reported.** It is one
  fixed sentence, chosen by the first launcher line on stderr. When the launcher could not find
  the command's program, it reads: stderr carries the launcher's report that it could not find
  the command's program in the jail, which holds the system folders and the paths the workflow
  grants; if the program is installed elsewhere, install it under one of them or grant its
  folder for reading in `permits.fs.read`. When the program is not executable there, it says to
  make it executable or to check that its folder is granted for reading. Any other launcher line
  gives a sentence that says the task's stderr holds it. No refusal copies stderr. The line said
  on stderr about a write grant that names nothing yet starts `nika sandbox:`.
