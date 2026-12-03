- **`nika doctor` and `nika check` say what told them a seat is signed
  in.** A seat whose sign-in is read from a file under `$HOME`, such as
  Kimi Code or GitHub Copilot CLI, read "its login command reports signed
  in", though no login command ran for it. The doctor now prints "its
  sign-in file is present (never read)" for such a seat, and "not signed
  in (no usable sign-in file found)" when the file is absent, empty or
  refused, or `$HOME` is unset; a seat whose own login command answered
  keeps its words. The `check` line of a seat reads "seat signed in (by
  its login command or its sign-in file)".
