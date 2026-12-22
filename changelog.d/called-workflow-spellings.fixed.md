- **A caller that grants a folder holds the files a called workflow grants in
  it, however each file spells them.** `/srv/data/**` in the caller and
  `/srv/data/x.txt` or `./data/x.txt` in the called workflow passed `nika
  check` and then failed at run, or were refused by the check. Both are judged
  by the place they name, `/tmp` and `/private/tmp` on macOS included. `nika
  check` also refuses an absolute path the caller does not grant, which it left
  to the run, and says which `permits.env` names a caller does not pass on.
