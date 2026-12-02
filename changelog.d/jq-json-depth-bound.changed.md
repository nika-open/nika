- **`fromjson` and the jq results a run reads refuse a value nested deeper
  than 127 levels, as `serde_json` does, with a typed error.** In a task's
  output bindings, in the `nika:jq` builtin (which the `mode: jq`
  extraction of `nika:fetch` uses) and in the compiler's verification of a
  transform, `fromjson` refuses a text that nests arrays and objects deeper
  than 127 levels with a jq error `try` catches (`cannot parse JSON nested
  deeper than 127 levels`); within the bound it reads as before. The input
  an evaluation reads, the value it emits and the value an error carries
  are held to the same depth: a binding fails with `NIKA-VAR-004`, the
  builtin with `NIKA-BUILTIN-JQ-001` and the compiler's seat gets a refusal
  it repairs from, each naming which of the three nests too deep. An
  isolated `nika:jq` evaluation reads and answers the same 127 levels as
  one in process, in the same words. Behaviour change: two values that
  were read before are now refused, a `fromjson` text deeper than 127
  levels and an input the engine assembles deeper than 127 levels (for
  example `{rows: …}` around a value already 127 levels deep). New public
  items in `nika_dataflow::jq`: `natives`, `check_input`, `render`,
  `render_error` and `TooNested`.
