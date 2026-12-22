- **A value outside the `inputs:` of a child workflow is refused.** `nika
  check` judges the arguments written in the file; a computed one is judged
  by the child's declaration once its value is known, before the child
  starts. One that does not fit fails the task with `NIKA-COMP-004`, which
  names the task, the input, what the child declares and the kind of value
  it found. A text is read as `--var` reads it: `"5"` reaches an `integer`
  input as 5. A number or a boolean becomes its text where only a text can
  stand (`string`, an `enum:`, `string` or `null`), and the constraints are
  judged on that text: 1 fits `{ enum: ["1", "2"] }`. A list or an object is
  never turned into text: declare the type it has, or hand over its text
  with `tojson` in a `nika:jq`. `null`, the output of a skipped task, goes
  through an input that has a default or is not required; a required input
  with no default takes it only when it declares it, as
  `{ union: [string, "null"] }`.
