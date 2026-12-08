- **The run card names the images the image builtins wrote.** A run whose
  `nika:image_generate`, `nika:image_compose` or `nika:image_fx` task saved a
  file closed on a card that named no file: only `nika:write`, `nika:edit` and
  an `agent:` task's saved images were read. The card, and `nika trace`'s
  replay of it, now read each image builtin's own output: every
  `images[].path` of `nika:image_generate`, the `path` of the other two. An
  image builtin that found the same bytes already there reads `kept`
  instead of `wrote`. A `for_each` over an image builtin is not read yet.
