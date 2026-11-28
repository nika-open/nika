- **An ACP seat's notice no longer enters a task's answer, and the run now
  shows it.** Nika tells an ACP application that it reads session notices on
  every session it opens for one task or one request. The application then
  sends a notice (a mode it could not start in, a fallback it took, a
  configuration warning, a hook that failed) apart from its answer, where it
  used to write it as text at the start of the task's output. A notice is
  never part of the output, of the message a `schema:` judges or of
  `seat_transcript`, splits no message and fails nothing, whatever its
  severity. An `agent:` task's terminal frame (completed, failed, cancelled
  or skipped by `on_error: skip`), and the `workflow_paused` frame of a task
  paused at its harness's gate, record `seat_notice_count` (at least the
  notices that arrived) and `seat_notices` (the latest 32, each with its
  attempt, the index of its item under `for_each`, its severity, title and
  description). A host's label on every line of a notice's description that
  is not blank, `<name> says: `, the name 1 to 80 UTF-16 units without a
  colon, as Claude Code puts before each line of a hook's message (the
  title's label, or the description's first line's when the title has none,
  that line keeping it; also a line that is only the label without its
  blank, an empty last line the adapter trimmed), is taken off first, from
  any seat's notice, so a secret on several lines of a hook's message is
  seen as written; a secret whose own lines each start with such a label is
  not. Each title and description is then folded onto one line, masked, then
  cut to 256 and 1,000 characters: the run masks every one of its secrets,
  as written or JSON-escaped (serde_json's escaping), wherever it appears in
  the folded words, also when one secret holds or overlaps another, a secret
  split between the title and the description at one of its blanks or line
  breaks, and the head, from 4 bytes, of a secret the byte bound cut. A
  failure whose recovery never ran now carries the usage receipt on its
  frame too. After the task rows, the live view and the plain summary print
  one line per notice, a skipped task's included, three a task at most, then
  one line saying how many more arrived; the live view cuts a task id past
  24 columns and each line to 80 columns. A conversation kept open across
  turns still sends an empty capability object. An `infer:` task over ACP
  and the calls workflow authoring makes to a seat read a notice apart from
  the answer but neither record nor show it, and an `on_finally` cleanup
  step records none. An application that cannot send notices apart still
  writes them in its text, and Nika does not try to recognise them there. A
  provider's error message and the ACP wire's received words now also drop
  the format characters the display refuses to print.
