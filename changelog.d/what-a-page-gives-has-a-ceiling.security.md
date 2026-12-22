- **What a page gives has a ceiling.** `mode: markdown` and `mode: article`
  return at most 8 times the size of the page, and 1 MiB; past that the page
  is refused with that size and the two ways out, `mode: text` or a part of
  the page with `mode: selector`. A table whose padding would take more than
  its share comes whole, its columns not padded. The addresses of
  `mode: links`, those `mode: article` completes and the structured data of
  `mode: metadata` stop at 32 times the page and 1 MiB, 64 MiB at most, in
  the same way.
