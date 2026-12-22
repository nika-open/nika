- **`/nika:make` says when to rehearse and what a beat is.** A run on the
  mock model writes real files, so it comes before the first real run and
  `--dry-run` serves after it. A beat in `nika.yaml` is declared, not armed,
  until the unit that `nika arm --emit` writes is loaded. A job that only
  sends its data to the chosen model shows it on the card and goes on
  without a yes.
