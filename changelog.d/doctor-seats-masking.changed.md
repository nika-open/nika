- **`nika doctor --seats` masks Unicode variation selectors.** It now cleans
  what an adapter wrote with the kernel's fold for received names
  (`nika_kernel::ai::text::shown`), the same one `nika mcp approve` prints
  tool names with. Every control and invisible character becomes U+FFFD as
  before, and so do the variation selectors (U+FE00 to U+FE0F and U+E0100 to
  U+E01EF), which the previous table let through. New public item:
  `nika_kernel_ai::text::shown`.
