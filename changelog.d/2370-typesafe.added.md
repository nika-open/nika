- **`typesafe` is a provider: the TypeSafe decision models answer
  `classify:` natively.** `typesafe/jev-1.14.0` and `typesafe/jev-1.13.0`
  (catalog interface `decision`, 64k tokens per request, $0.042 per million
  input tokens, output free) are asked one choice question over System One,
  the task's options as criteria and `none` sent as « none of the other
  options fits »; the reported probabilities and confidence become the
  answer's numbers. The key is `TYPESAFE_API_KEY` (or
  `NIKA_TYPESAFE_API_KEY`), sent only in the `Authorization` header; a
  refusal is read by its closed reason, never by its words, and no redirect
  is followed. A call is priced from the input tokens it reports. The
  transport-free wire form is shared with the compiler's decision seat.
