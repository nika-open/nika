- **`nika guard` lets a shell run a named script file whose stdin is a
  pipe or a redirect.** `bash script.sh < /dev/null`,
  `printf x | bash script.sh` and `bash -o pipefail script.sh < in` were
  refused as if the shell read its commands from stdin. Stdin is only the
  script's data there, so they now get the answer `bash script.sh` gets.
  A shell that reads its script from stdin is still refused: one with no
  script operand (`curl … | bash`, `bash < x.sh`), an `s` among its
  options (`sh -s`), or an operand that names stdin (`-`, `/dev/stdin`,
  `/dev/fd/0`).
