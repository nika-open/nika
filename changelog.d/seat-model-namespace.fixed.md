- **A seat takes a model named under its own provider id.** On a lane a
  seat serves, `nika check` and the run no longer refuse a model whose
  prefix is the id the seat serves when that id is a namespace of models
  of its own: `opencode/big-pickle` under `run.access.via: opencode`,
  `github/gpt-5` under `via: copilot`. The seat's session accepts or
  refuses the name, as it does any model it does not list, and the lane
  stays billed by its seat. The Antigravity seat keeps refusing a model
  named `antigravity/<id>`: its models keep `gemini/<id>`. The access line
  of a seat that needs no account (OpenCode) now says so instead of
  claiming a sign-in, and a refusal no longer says a provider the catalog
  lists nowhere is listed under CATALOG ONLY.
  `nika_types::access::HarnessRuntime` gains
  `served_id_is_model_namespace`.
