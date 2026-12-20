- **A route can name the ones that take its place when it serves nothing.**
  `fallback:` in `run.access` or a task's own `access:` takes `none` or a
  list of 1 to 4 alternatives, each a closed `{ via, protocol, service_tier,
  profile, model, reasoning }` whose every value is a literal: `via:` is
  required and never reads an input, `protocol:` is required unless a
  `profile:` fixes `acp`, and an omitted `model:` is the task's while an
  omitted `reasoning:` asks no effort. A list needs a `via:` and its
  protocol beside it, every alternative states that protocol, and no two
  routes of a list are equal; each violation is `NIKA-PARSE`. `nika check`
  judges every alternative as if it were the selection (`vision:`,
  `images.draw`, a decision model, and its own `model:` through the provider
  prefix, the output cap, the sampling and thinking laws and the shape a
  declared-free route admits), lists each as a destination, names on its
  access line a route a launch would pass by its place in the list, and
  prices the ceiling at the dearest route. At launch a route of a list that
  cannot be admitted (no adapter or sign-in here, a route id no one knows,
  or a protocol, profile, model, tier or effort it does not offer, the
  effort of a task that rides it included) no longer refuses the run while
  another route of its list can, and is recorded as left at launch; a list
  none of whose routes can be admitted refuses the run as its selection
  alone would, with the same code. An `--access` is judged against the
  selection's own `via:`. A run takes the next route only when the route in
  force served nothing on every attempt: refused at launch, a session that
  refused the selection before its prompt, or an API's first request refused
  before any content by a typed answer (a billing refusal, a spent quota, a
  rate limit, a refused key, a permission the key lacks, a model the route
  does not serve) on the status its provider documents for it. A timeout, a
  lost session, any output, a seat's failure once its prompt went out (a
  selection its agent moved during the turn, or one a re-ask's session
  refused, included), a status alone, an answer that fails a schema and a
  refusal about the request's content hand nothing over, and no route
  changes once the run is stopped or its cost cap is crossed: a handover the
  cap cannot pay leaves the task failed on the route in force, with that
  route's code. `retry:` stays on the route in force, the task's `timeout:`
  bounds all its routes, and an alternative equal to the selection an input
  rendered is skipped. The task's terminal frame carries `routes_tried`,
  each route it reached with why it left it and the model asked of it, and
  `route_receipts`, the stamps of each route it left once it dispatched on
  it (what its session was sent and confirmed included), apart from the
  route in force. A seat task whose session refuses its selection before its
  prompt now also carries `access_selection` on its failed frame, an added
  field. Each `for_each` row carries its own `routes_tried`, and the task's
  frame keeps every row's receipts, each naming its iteration. The whole
  list enters the task's resume identity.
