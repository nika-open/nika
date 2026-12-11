- **A rehearsal runs on a thread with a stack of its own.** A compile's
  rehearsal, and each round of the copy gate, runs on a thread of 8 MiB,
  the size of a process's main thread, whatever executor asks for it; the
  rehearsal's run is held on the heap rather than in the thread's frame.
