- **A seat's web search and page fetch are settled by `permits.net.http`.**
  A fetch of an http or https URL a harness asks for is allowed once when an
  entry of `permits.net.http` names its host exactly and the SSRF floor
  admits it; a host only `*` covers, a literal address included, is refused,
  since the harness resolves it itself (name the host, or use `nika:fetch`).
  A web search Claude Code runs through its provider is allowed only under
  `net: { http: ["*"] }`. Neither pauses the run: a refused one is answered
  no, the harness goes on, and `permit_checked` records why.
