- **`nika:chart` judges its `.vl.json` file at run.** Under `compile_to: vega_lite` the chart
  writes a `.vl.json` file beside its `out`. At run only `out` was judged against
  `permits.fs.write`; the `.vl.json` file is now judged and recorded too, before any folder is
  made, so a grant that admits the `.svg` and not the file beside it refuses the call with
  `NIKA-SEC-004` and writes neither file. `nika check` already judged that file beside an
  `out` it can judge.
