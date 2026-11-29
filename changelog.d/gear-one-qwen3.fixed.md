- **Every Gear One pick is a model `nika model serve` can load.** The pull
  `nika welcome` and `nika doctor` propose lands in the models dir the
  built-in server reads, and that server loads Qwen3 GGUFs only
  (`general.architecture: qwen3`). The standard pick (16 GB) was
  `gemma-3-12b-it` (`gemma3`) and the default (24 GB) and workstation
  (64 GB) picks were `Qwen3.8-27B` (`qwen35`), so all three were refused
  when served. They are now `Qwen3-8B` Q4_K_M (5.0 GB), `Qwen3-14B` Q4_K_M
  (9.0 GB) and `Qwen3-32B` Q5_K_M (23.2 GB); the lite pick is unchanged.
  None of the picks is marked verified.
