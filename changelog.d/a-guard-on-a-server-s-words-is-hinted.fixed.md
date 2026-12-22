- **`nika check` hints when a guard reads the server's words in an error.**
  A `when:` on an error's `message`, or on the redirects in its `details`,
  is hinted like one on the output (`branch-steering`). What the engine
  writes of its own stays a plain observation: `code`, `transient`, whether
  there is an error, and in `details` the `status_code`, `failure`,
  `challenge` and `access`.
