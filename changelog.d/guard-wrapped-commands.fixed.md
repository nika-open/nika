- **The guard reads wrapped commands as the shell does.** Each wrapper it reads has its own
  grammar: the options that take a value and those that take none, those that start the command
  in another directory or under another root, the words `env` and `sudo` take as a variable, the
  string `env -S` splits and the long names getopt accepts cut short. The guard reads the same way
  `caffeinate`, `doas`, `arch`, `op run`, `dotenv` (python-dotenv's `dotenv run` and npm's
  dotenv-cli, each read its own way) and `mise exec` (with the line its `-c` hands a shell). An option the guard does not know leaves the directory unknown, and the words
  after it are read as the command they may be. A line that ends on a wrapper's option gets an
  answer, a word the shell computes where nika's verb stands is never guessed, and a line written
  to multiply its readings gets a reason. `nika run` reads its own options as the run does:
  `--access`, `--inputs-json`, the global `--color` and `--hyperlink`, and a lone `--`.
