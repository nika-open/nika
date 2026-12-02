- **The run masks a secret also where a line break stands inside it.** Every
  text the run masks (the trace's fields, a failed task's record, the
  `outputs:` map; a seat's notices keep their own rule) masks each secret as
  written or JSON-escaped also when line feeds stand between its bytes, the
  escape `\n` of a JSON text included, so a secret an agent said across two
  messages of a turn is masked whole in the turn's whole text. Every place a
  secret stands is found before any is masked: two secrets that overlap, or
  a secret said twice in a row, become one `***`.
