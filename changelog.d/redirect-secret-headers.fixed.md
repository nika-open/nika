- **`nika:fetch` and `nika:notify` keep the run's secrets to the origin a
  request names**, whether an `invoke:` task or an `agent:` task's tool loop
  calls them. On a redirect to another origin, a header that carries a
  secret is dropped, whatever its name. The redirect is refused when the body
  it would resend carries a secret (a 307 or 308, and a 301 or 302 for every
  method but `POST`), or when its URL carries one of eight bytes or more. A
  secret is also recognised percent-encoded, as a form body or a query
  carries it. The refusal names the host, never the secret, and is
  `NIKA-SEC-004`. A redirect on the same origin is unchanged.
