- **`nika check` judges the paths of a `for_each` collection it knows before the run.** A path
  known before the run is judged like a literal. When the argument that names a file builtin's
  target is the whole `${{ item }}` (the `path` of `nika:read`, `nika:grep`, `nika:write`,
  `nika:remove_file` and `nika:edit`, the root a `nika:glob` pattern walks, the `out` or
  `output_dir` a media tool writes) and the task's collection is a literal `items:` list of
  strings or of whole `${{ const.<name> }}` strings, or one whole `${{ const.<name> }}` naming
  an array of strings, each distinct element is judged against `permits.fs` as a literal path
  is: `NIKA-SEC-004` outside a declared boundary, and with no `permits:` block the effect is
  `NIKA-AUTH-006`, as for a literal. The `.vl.json` file `nika:chart` writes beside its `out`
  under `compile_to: vega_lite` is judged beside each element, and beside an `out` that is one
  whole `${{ const.<name> }}`. The verdict is the literal's, whatever the run would make of the
  element: a task that recovers a failed iteration (`on_error:`) or runs behind a `when:` gate
  is refused at check when one element sits outside the grant. `--infer-permits` lists each
  element, with the chart's second file beside each `out` it writes into the block, and prints
  no dynamic-path note for a task whose known collection holds at least one element. The run
  still judges a collection read from `inputs.*` or from a task, an `item.<field>`, text around
  the island, an item carried through `with:`, a collection longer than `max_items:`, and an
  item that names anything else (a URL, an `exec:` operand, a file a media tool reads, the
  `bundle` of `nika:decide`).
