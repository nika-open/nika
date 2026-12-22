- **`nika:fetch` bounds what a page costs to read, and a `timeout:` stops the
  reading.** Every `mode:` that reads HTML or a feed, and a crawl, count what
  the body makes the parser build and refuse one that goes far past its own
  size, or past four million elements and texts (`NIKA-BUILTIN-FETCH-001`;
  `mode: raw` still returns it). The cap of 2048 nested levels holds on the
  page as it is parsed, a tag holds at most 4096 attributes, and an address
  longer than 8 KB is not a base for the others: an HTML page is read without
  it, a feed is refused. `mode: article` does without its finest cleaning on
  a page nested far past what its size allows, and refuses one whose nested
  elements hold too many attributes. When the task times out or the run is
  cancelled the work stops with it; only the search for an article and the
  parse of a feed, once begun, run to their end.
