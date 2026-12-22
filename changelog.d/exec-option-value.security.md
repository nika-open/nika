- **A value written after an option's `=` in `exec.command` is judged on the
  value.** In `--file=${{ … }}` the permits judge what follows the `=` when
  the task runs, as they judge an argument of its own: a path outside
  `permits.fs.read` is refused with `NIKA-SEC-004`, an absolute one included,
  and so is a URL whose host `permits.net.http` does not name. A path inside
  the grant runs. A value with a `/` in it reads as a path, a route or an
  expression included; an output folder an option names belongs in
  `permits.fs.read` as well as in `permits.fs.write`.
