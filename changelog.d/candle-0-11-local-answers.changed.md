- **A local model's answers can differ from 0.125.x for the same seed.**
  `nika model serve` now runs models on candle 0.11.1 instead of 0.10.2,
  whose CPU attention and quantized matrix kernels were rewritten and
  round differently: where two candidate tokens were nearly tied, the
  other one can come first, and the rest of the answer follows from it.
  The model files, the chat template and the sampling settings are
  unchanged.
