- **Local models decode faster on the CPU and keep more memory.** Measured
  on one Apple Silicon machine with Qwen3 models: with short prompts, in a
  test process that loads the model twice, the 0.6B and 4B models decoded
  1.7 to 3.3 times as fast on average and peaked 0.46 to 1.1 GiB higher.
  Behind that memory, as read in candle's code and not measured: a
  repacked copy of each quantized weight, kept beside the original. After
  a long prompt, `nika model serve` stays larger: with the 0.6B Q8_0, a
  5,687-token prompt left the server 2.1 GiB above its earlier size
  through the next short prompts in one run, against 0.5 and 1.6 GiB in
  two runs of 0.125.2, while the peak during that prompt fell from 7.2
  and 8.3 GiB to 5.3 GiB. In candle's code, each layer's key and value
  buffer starts at 4,096 positions, doubles when full and keeps its size
  when a request clears the cache, so the server holds it until it stops.
