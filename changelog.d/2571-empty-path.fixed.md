- **A refused read or write names what left its path empty.** When the path
  was an empty constant, NIKA-SEC-004 quoted nothing between two backticks
  and proposed to add `""` to the permits. The message now names the
  constant, the argument or the empty element of the list, and the repair is
  the path to write (#2571).
