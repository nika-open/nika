- **`nika run` draws the images a run saved, on a terminal that draws images.** Once a green run
  is sealed, its card is followed by a strip of thumbnails of the images it saved, itself or
  through the workflows it called, each labelled with its file name. A `choice` question whose
  choices name such images shows them numbered as it lists them, before what was typed ahead is
  drained and the question asked. The child runs are those the run's journal cites (a call's
  `child` row, a fan-out item's `child`) that succeeded, read by file name from the same folder:
  at most 32 journals of 8 MiB, 32 MiB in all, never through a link. kitty and Ghostty get the kitty
  graphics protocol (PNG), `iTerm2` and `WezTerm` the `iTerm2` inline images (PNG, JPEG, WebP),
  chosen from the terminal's own variables at the CLI door; `NIKA_IMAGES=off` turns it off and
  `NIKA_IMAGES=kitty|iterm2` names the protocol, ssh included. Every sober register (`--quiet`,
  `--no-progress`, `--plain`, a pipe, `TERM=dumb`, `--ascii`, a multiplexer, ssh, an agent host)
  keeps its bytes. Only image file names are read, each a regular file opened never through a
  link, within 6 MiB a file and four pictures and 16 MiB a strip, and a seat's reported path is
  never read. `Theme` gains `pictures`, and `nika_display::picture` holds the pure strip.
