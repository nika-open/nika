- **A `case` arm's pattern is no command.** The guard judges the words
  on both sides of an arm's `)`, in the first arm and in every arm after
  it: a pattern such as `*` or `x` gets no opinion, and the body is judged
  as any command.
