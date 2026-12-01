- **The Gear One picks are Qwen3 files, the one GGUF family `nika model
  serve` accepts.** The pull `nika welcome` and `nika doctor` propose lands
  in the models dir the built-in server reads, and that server accepts one
  family (`general.architecture: qwen3`). The standard pick (16 GB) was
  `gemma-3-12b-it` (`gemma3`) and the default (24 GB) and workstation (64
  GB) picks were `Qwen3.8-27B` (`qwen35`): files of families the server
  refuses. They are now `Qwen3-8B` Q4_K_M (5.0 GB), `Qwen3-14B` Q4_K_M (9.0
  GB) and `Qwen3-32B` Q5_K_M (23.2 GB), whose published metadata says
  `qwen3`. Each row of the table states its family, a row of another family
  is never the machine's pick, and a test holds every row to the family the
  server names and each tier to its pull. Those three picks are thinking
  models, and the built-in server sends plain ChatML and strips no think
  block. The lite pick is unchanged; its download now reads 2.5 GB, the
  size of its file (it read 5.5 GB). No pick is marked verified: no file of
  the table was loaded or served for this change.
