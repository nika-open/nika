- **An Antigravity seat's images reach the task.** Antigravity sends no
  image bytes on the session: measured on 1.5.22, it writes each image it
  draws in a folder that holds that session's files alone
  (`~/.gemini/antigravity-cli/brain/<session id>/`). For an `agent:` task
  that declares `images:` on the seat, Nika now reads that folder once the
  turns ran and before the session closes, never the answer's text: only
  files new to the turn by name and by time, through real directories (a
  symbolic link anywhere below the home refuses the read, so a `.gemini`
  kept as a link fails closed), no subfolder, link or file with a second
  link, and only a whole PNG, JPEG or WebP of at most 6 MiB, its bytes kept
  as read. A turn that did not run reads nothing and keeps its own code.
  Under `save:`, a session id that is not one plain path component fails
  `NIKA-AGENT-007` before the prompt, as do a fifth image and turns that
  ran and left no image, whose message now says why the folder gave none.
  Each attempt journals one `agent_image_folder_read` frame (its state,
  counts and first 16 skipped entries, never a path, the session id or the
  home), and an image read from the folder has `source:
  seat_session_folder` on its `agent_image_observed` frame. Each image's
  `mime_type` is now read from its bytes, and its width and height from a
  JPEG, GIF or WebP header too. A save whose extension names another type
  than the bytes (a JPEG under `.png`) fails `NIKA-INFER-006` before any
  write, and the bytes are never converted: declare `.jpg` on this seat. A
  fifth image delivered to a save now fails `NIKA-AGENT-007` on every seat,
  where the Codex client refused it `NIKA-INFER-001`; without `save:`, a
  fifth image is listed like the others. On Codex, the shared folder of
  generated images is still never opened. Measured on 1.5.23: image
  generation has a quota of its own that `agy usage` does not show, reset
  at the five-hour window's boundary; a draw it refuses fails the task with
  Antigravity's own message, and nothing is written. The seat reports the
  cached context it reads as input tokens, so the guide's example gives a
  draw a `max_tokens_total` of 200,000.
