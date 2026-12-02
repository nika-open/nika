- **A source build with `--features metal` runs local models on the Apple
  GPU.** The feature turned on candle's Metal device but not candle-nn's
  Metal kernels, so the quantized forward found no Metal rms-norm and
  failed at its first norm. It now enables both. Release binaries stay on
  the CPU: no Metal build is qualified for a release yet.
