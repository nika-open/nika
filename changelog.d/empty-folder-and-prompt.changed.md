- **`/nika:make` and the authoring skill name two silent failures.** A
  `for_each` over an empty folder or feed is skipped and its output is
  `null`, and a value bound in `with:` that the prompt never names is not
  sent to the model. `nika check` refuses neither, so the flow says so where
  the folder or the feed is read.
