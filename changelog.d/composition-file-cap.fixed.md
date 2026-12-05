- **`nika check` refuses a call graph past its file cap with
  `NIKA-COMP-001`.** A direct `workflow:` call whose static call graph
  reaches more than 64 files is refused at that call, once, as a call
  whose graph cannot be verified whole.
