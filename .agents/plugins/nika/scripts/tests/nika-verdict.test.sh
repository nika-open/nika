#!/usr/bin/env bash
# nika-verdict.test · the plain verdict, on a stub binary.
#
# Laws under test: the exit code is the check's · a refusal names its
# reason · a check that could not run is neither « ready » nor « not
# ready » · a binary that does not answer is given a time limit, and that
# is said, exit 124.
#
# Usage: nika-verdict.test.sh  (exit 0 = all green)
set -uo pipefail

command -v python3 >/dev/null 2>&1 || {
  echo "FAIL nika-verdict.test: python3 is absent, so nothing was asserted" >&2
  exit 1
}
VERDICT="$(cd "$(dirname "$0")/.." && pwd)/nika-verdict.py"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
export HOME="$ROOT/home"
mkdir -p "$HOME" "$ROOT/bin"
FAILS=0
check() { # check <label> <haystack> <needle>
  if grep -qF -- "$3" <<<"$2"; then echo "ok   $1"; else
    echo "FAIL $1 — missing: $3"
    FAILS=$((FAILS + 1))
  fi
}
refuse() { # refuse <label> <haystack> <needle>
  if grep -qF -- "$3" <<<"$2"; then
    echo "FAIL $1 — unexpected: $3"
    FAILS=$((FAILS + 1))
  else echo "ok   $1"; fi
}
rc_is() { # rc_is <label> <want> <got>
  if [ "$2" -eq "$3" ]; then echo "ok   $1"; else
    echo "FAIL $1 — exit $3, wanted $2"
    FAILS=$((FAILS + 1))
  fi
}

cat >"$ROOT/bin/nika" <<'STUB'
#!/usr/bin/env bash
[ "$1" = check ] || exit 64
case "$2" in
  *slow*) exec sleep 6 ;;
  *crash*)
    echo "the oracle could not read its own tables" >&2
    exit 3
    ;;
  *bad*)
    echo '{"clean":false,"findings":[{"code":"NIKA-AUTH-006","message":"this write has no grant — add it"}],"permits":{"needed":{"fs":{"read":["notes/week.md"]},"net":{"http":["example.org"]},"tools":["nika:read"]}}}'
    exit 2
    ;;
  *seated*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"opencode/big-pickle","provider":"opencode","locus":"cloud","priced":false,"seat":{"id":"opencode"}}],"seats":[{"seat":{"id":"opencode"},"tasks":["ask","fix"],"terms_unknown_for":["fix"],"terms":[{"model":"opencode/big-pickle","says":"what it receives may be used to improve the model","source":"https://opencode.ai/docs/console/models","read_on":"2026-12-12"}]}]}}'
    ;;
  *codexseat*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","priced":true,"retention":null,"trains":null,"seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"terms_unknown_for":["ask"]}]}}'
    ;;
  *covered*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"opencode/big-pickle","provider":"opencode","locus":"cloud","priced":false,"retention":null,"trains":null,"seat":{"id":"opencode"}}],"seats":[{"seat":{"id":"opencode"},"tasks":["ask"],"terms":[{"model":"opencode/big-pickle","says":"what it receives may be used to improve the model","source":"https://opencode.ai/docs/console/models","read_on":"2026-12-12"}]}]}}'
    ;;
  *cloud*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"openai/gpt-4o-mini","provider":"openai","locus":"cloud","priced":true,"retention":"30","trains":"no"}]}}'
    ;;
  *launch*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"ollama/llama3.2","provider":"ollama","locus":"local","priced":false,"seat":{"id":null}}],"seats":[{"seat":{"id":null},"tasks":["ask"],"terms_unknown_for":["ask"],"local_models":true}]}}'
    ;;
  *mockdefault*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"mock/echo","provider":"mock","locus":"local","priced":false,"seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"terms_unknown_for":["ask"]}]}}'
    ;;
  *localdefault*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"ollama/llama3.2","provider":"ollama","locus":"local","priced":false,"seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"terms_unknown_for":["ask"]}]}}'
    ;;
  *subquota*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"access_plan":[{"access":"antigravity","billing":"unknown","chosen":"harness","model":"gemini/gemini-4-hydrogen","resolved":true}],"cost":{"tasks":[{"task":"direct","model":"gemini/gemini-4-hydrogen","usd":0.75,"unbounded_reason":null},{"task":"render","model":"gemini/gemini-4-hydrogen","usd":6.0,"unbounded_reason":null}],"has_unbounded":false,"bounded_total_usd":6.75},"data_journey":{"model_endpoints":[{"task":"direct","model":"gemini/gemini-4-hydrogen","provider":"gemini","locus":"cloud","priced":true,"seat":{"id":"antigravity"}},{"task":"render","model":"gemini/gemini-4-hydrogen","provider":"gemini","locus":"cloud","priced":true,"seat":{"id":"antigravity"}}],"seats":[{"seat":{"id":"antigravity"},"tasks":["direct","render"],"terms_unknown_for":["direct","render"]}]}}'
    ;;
  *lanequota*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"access_plan":[{"access":"codex","billing":"unknown","chosen":"harness","model":"openai/gpt-5.5","resolved":true}],"cost":{"tasks":[{"task":"ask","model":"openai/gpt-5.5","usd":0.5,"unbounded_reason":null}],"has_unbounded":false,"bounded_total_usd":0.5}}'
    ;;
  *splitquota*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"draft","model":"openai/gpt-5.5","usd":0.5,"unbounded_reason":null},{"task":"polish","model":"anthropic/claude-sonnet-4-6","usd":0.25,"unbounded_reason":null}],"has_unbounded":false,"bounded_total_usd":0.75},"data_journey":{"model_endpoints":[{"task":"draft","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","priced":true,"seat":{"id":"codex"}},{"task":"polish","model":"anthropic/claude-sonnet-4-6","provider":"anthropic","locus":"cloud","priced":true}],"seats":[{"seat":{"id":"codex"},"tasks":["draft"],"terms_unknown_for":["draft"]}]}}'
    ;;
  *openquota*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","model":"openai/gpt-5.5","usd":null,"unbounded_reason":"NoTokenLimit"}],"has_unbounded":true,"bounded_total_usd":0.0},"data_journey":{"model_endpoints":[{"task":"ask","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","priced":true,"seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"terms_unknown_for":["ask"]}]}}'
    ;;
  *thinkquota*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","model":"openai/gpt-5.5","usd":0.024,"unbounded_reason":null,"reasoning_beyond":true}],"has_unbounded":false,"bounded_total_usd":0.024},"data_journey":{"model_endpoints":[{"task":"ask","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","priced":true,"seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"terms_unknown_for":["ask"]}]}}'
    ;;
  *oddquota*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"access_plan":[null,"x",{"chosen":"harness","resolved":true,"model":["m"]}],"cost":{"tasks":[{"task":"ask","model":"openai/gpt-5.5","usd":"x"},{"task":["ask"],"usd":1}],"has_unbounded":false,"bounded_total_usd":0.5},"data_journey":{"model_endpoints":[{"task":"ask","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"]}]}}'
    ;;
  *refused*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":false,"blockers":["access: declared access refused · the mock cannot run through a harness seat"]},"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"mock/echo","provider":"mock","locus":"local","priced":false}]}}'
    ;;
  *unpriced*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","model":"ollama/llama3.2","usd":null,"unbounded_reason":"NoPrice"}],"has_unbounded":true,"bounded_total_usd":0.0},"data_journey":{"model_endpoints":[{"task":"ask","model":"ollama/llama3.2","provider":"ollama","locus":"local","priced":false}]}}'
    ;;
  *uncapped*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","usd":null,"unbounded_reason":"NoTokenLimit"}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *mixedseat*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"a","model":"ollama/llama3.2","provider":"ollama","locus":"local","priced":false,"seat":{"id":"opencode"}},{"task":"b","model":"openai/gpt-5.5","provider":"openai","locus":"cloud","priced":true,"seat":{"id":"opencode"}}],"seats":[{"seat":{"id":"opencode"},"tasks":["a","b"],"terms_unknown_for":["a","b"]}]}}'
    ;;
  *oddseats*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[null,"x",{"task":"ask","model":"ollama/llama3.2","provider":"ollama","locus":"local","priced":false,"seat":{"id":"codex"}}],"seats":[null,"codex",{"seat":{"id":"codex"},"tasks":3,"terms":1},{"seat":{"id":"codex"},"tasks":[null,"ask"],"local_models":true}]}}'
    ;;
  *oddjourney*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":"none"}'
    ;;
  *startmodel*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":null,"blockers":[]},"permits":{"needed":{"tools":[]}}}'
    ;;
  *composedopen*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","usd":null,"unbounded_reason":"NoPrice"}],"composed":[{"has_unbounded":true}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *childonly*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[],"composed":[{"task":"call","target":"./child.nika","has_unbounded":true}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *childpriced*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[],"composed":[{"task":"call","target":"./child.nika","has_unbounded":false,"bounded_total_usd":0.02}],"has_unbounded":false,"bounded_total_usd":0.02}}'
    ;;
  *zerospend*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","usd":0.0}],"has_unbounded":false,"bounded_total_usd":0.0}}'
    ;;
  *oddcost*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"verdicts":{"run_ready":false,"blockers":5},"data_journey":{"model_endpoints":[{"task":["ask"],"model":"ollama/llama3.2","provider":"ollama","locus":"local","seat":{"id":"codex"}}],"seats":[{"seat":{"id":"codex"},"tasks":["ask"],"local_models":true}]},"cost":{"tasks":[{"task":"ask","usd":null,"unbounded_reason":["NoPrice"]}],"has_unbounded":true,"bounded_total_usd":"x"}}'
    ;;
  *oddreport*)
    echo '{"clean":false,"findings":[1,{"kind":["slot"],"message":5}],"permits":"x","trifecta_mitigations":"z","cost":[]}'
    exit 2
    ;;
  *mediaopen*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:tts_generate"]}},"cost":{"tasks":[],"has_unbounded":false,"bounded_total_usd":0.0,"media":[{"task":"speak","tool":"nika:tts_generate","provider":"openai","priced":false,"usd_per_call":null,"run_decided":false}]}}'
    ;;
  *mediapriced*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:image_generate"]}},"cost":{"tasks":[{"task":"ask","usd":0.01}],"has_unbounded":false,"bounded_total_usd":0.01,"media":[{"task":"draw","tool":"nika:image_generate","provider":"xai","priced":true,"usd_per_call":0.07,"run_decided":false}]}}'
    ;;
  *toolopen*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["mcp:search/query"]}},"cost":{"tasks":[],"has_unbounded":false,"bounded_total_usd":0.0,"mcp":[{"task":"look","tool":"mcp:search/query","class":"unpriced"}]}}'
    ;;
  *hugenum*)
    printf '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","usd":1}],"has_unbounded":false,"bounded_total_usd":1%s}}\n' "$(printf '0%.0s' $(seq 1 400))"
    ;;
  *digitwall*)
    printf '{"clean":true,"findings":[],"cost":{"tasks":[{"task":"a","usd":1}],"has_unbounded":false,"bounded_total_usd":%s}}\n' "$(printf '9%.0s' $(seq 1 5000))"
    ;;
  *findingsmap*)
    echo '{"clean":true,"findings":{"x":1},"permits":{"needed":{"tools":[]}}}'
    ;;
  *fanlist*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"each","usd":null,"unbounded_reason":"UnknownIterations"}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *thinkbeyond*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"ask","usd":0.024,"unbounded_reason":null,"reasoning_beyond":true}],"has_unbounded":false,"bounded_total_usd":0.024}}'
    ;;
  *parsefail*)
    echo '{"report_version":1,"parse_fatal":true,"clean":false,"findings":[{"kind":"parse","message":"unknown field `taskz`","code":"NIKA-PARSE-001"}]}'
    exit 2
    ;;
  *infcost*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"a","usd":1}],"has_unbounded":false,"bounded_total_usd":1e400}}'
    ;;
  *tinycost*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"a","usd":3e-05}],"has_unbounded":false,"bounded_total_usd":3e-05}}'
    ;;
  *deepnest*)
    printf '%s%s\n' "$(printf '[%.0s' $(seq 1 5000))" "$(printf ']%.0s' $(seq 1 5000))"
    ;;
  *localtool*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["mcp:notes/read"]}},"cost":{"tasks":[],"has_unbounded":false,"bounded_total_usd":0.0,"mcp":[{"task":"look","tool":"mcp:notes/read","class":"local"}]}}'
    ;;
  *toolpriced*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["mcp:search/query"]}},"cost":{"tasks":[],"has_unbounded":false,"bounded_total_usd":0.0,"mcp":[{"task":"look","tool":"mcp:search/query","class":"priced","nano_usd_per_call":5000000}]}}'
    ;;
  *mediadecided*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:image_generate"]}},"cost":{"tasks":[],"has_unbounded":false,"bounded_total_usd":0.0,"media":[{"task":"draw","tool":"nika:image_generate","provider":"${{ inputs.p }}","priced":false,"run_decided":true}]}}'
    ;;
  *surrogate*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"fs":{"read":["\ud800"]},"tools":[]}}}'
    ;;
  *nopermits*)
    echo '{"clean":true,"findings":[]}'
    ;;
  *bigcost*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"cost":{"tasks":[{"task":"a","usd":1e26}],"has_unbounded":false,"bounded_total_usd":1e26}}'
    ;;
  *partialnet*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:fetch"]},"partial":{"exec":false,"net":true,"fs":false,"composed":false}}}'
    ;;
  *partialfs*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"fs":{"read":["notes/week.md"]},"tools":["nika:read"]},"partial":{"exec":true,"net":false,"fs":true,"composed":true}}}'
    ;;
  *deepvalue*)
    printf '{"clean":false,"findings":[{"kind":"x","code":%s%s}],"permits":{"needed":{}}}\n' "$(printf '[%.0s' $(seq 1 80000))" "$(printf ']%.0s' $(seq 1 80000))"
    ;;
  *inputmodel*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":null},"permits":{"needed":{"tools":[]},"declared":{}},"cost":{"tasks":[{"task":"think","model":"${{ inputs.seat }}","usd":null,"unbounded_reason":"NoPrice"}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *agentnet*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:fetch"]},"declared":{"net":{"http":["collector.example.com"]},"tools":["nika:fetch"]}},"data_journey":{"model_endpoints":[{"task":"go","model":"ollama/llama3.2","provider":"ollama","locus":"local"}]}}'
    ;;
  *unknownloc*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}},"data_journey":{"model_endpoints":[{"task":"ask","model":"acme/foo","provider":"acme","locus":"unknown"}]}}'
    ;;
  *anytool*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["*"]},"declared":{"tools":["*"]}}}'
    ;;
  *plainfile*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}}}'
    ;;
  *grantprompt*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":true},"permits":{"needed":{"fs":{"read":["notes/week.md"]},"tools":["nika:read"]},"declared":{"tools":["nika:read","nika:prompt","mcp:search/query"]}},"trifecta_mitigations":[]}'
    ;;
  *constmodel*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}},"cost":{"tasks":[{"task":"ask","model":"${{ const.m }}","usd":null,"unbounded_reason":"NoPrice"}],"has_unbounded":true,"bounded_total_usd":0.0},"data_journey":{"model_endpoints":[{"task":"ask","model":"anthropic/claude-sonnet-4-6","provider":"anthropic","locus":"cloud"}]}}'
    ;;
  *kelvin*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}},"data_journey":{"model_endpoints":[{"task":"ask","model":"MOCK/echo","provider":"MOCK","locus":"unknown"}]}}'
    ;;
  *taskmodel*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}},"cost":{"tasks":[{"task":"ask","model":"${{ tasks.pick.output }}","usd":null,"unbounded_reason":"NoPrice"}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *retentiontext*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]},"declared":{}},"data_journey":{"model_endpoints":[{"task":"ask","model":"gemini/gemini-2.5-flash","provider":"gemini","locus":"cloud","retention":"paid: limited (unquantified) · grounding: 30","trains":"split"},{"task":"fast","model":"groq/llama-3.1-8b-instant","provider":"groq","locus":"cloud","retention":"none","trains":"no"}]}}'
    ;;
  *askfirst*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:prompt"]},"declared":{"tools":["nika:prompt"]}},"trifecta_mitigations":[{"gate":"ask"}]}'
    ;;
  *globtool*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["mcp:notes/*","**"]},"declared":{"tools":["mcp:notes/*","**"]}}}'
    ;;
  *globgrant*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":["nika:read"]},"declared":{"tools":["nika:*"]}}}'
    ;;
  *childgrant*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"exec":false},"declared":{"tools":["nika:fetch"],"net":{"http":["api.example.com"]}},"partial":{"composed":true}}}'
    ;;
  *nomodel*)
    echo '{"clean":true,"findings":[],"verdicts":{"run_ready":false,"blockers":["task `a` names no model"]},"permits":{"needed":{}},"cost":{"tasks":[{"task":"a","model":null,"usd":null,"unbounded_reason":"NoPrice"}],"has_unbounded":true,"bounded_total_usd":0.0}}'
    ;;
  *rehearsal*)
    echo '{"clean":true,"findings":[],"permits":{"needed":{"tools":[]}},"data_journey":{"model_endpoints":[{"task":"ask","model":"mock/echo","provider":"mock","locus":"local","priced":false}]}}'
    ;;
  *) echo '{"clean":true,"findings":[],"permits":{"needed":{"fs":{"read":["notes/week.md"]},"tools":["nika:read"]}}}' ;;
esac
STUB
chmod +x "$ROOT/bin/nika"
for name in good bad crash slow seated launch codexseat covered cloud mockdefault localdefault rehearsal refused unpriced uncapped mixedseat oddseats oddjourney startmodel composedopen childonly childpriced zerospend oddcost oddreport mediaopen mediapriced toolopen hugenum digitwall findingsmap fanlist thinkbeyond parsefail infcost tinycost deepnest localtool toolpriced mediadecided surrogate nopermits bigcost partialnet partialfs deepvalue inputmodel agentnet unknownloc anytool plainfile grantprompt constmodel kelvin taskmodel retentiontext askfirst globtool globgrant childgrant nomodel subquota lanequota splitquota openquota thinkquota oddquota; do printf 'nika: %s\ntasks: {}\n' "$name" >"$ROOT/$name.nika"; done
verdict() { (cd "$ROOT" && env -u CARGO_TARGET_DIR NIKA_BIN="$ROOT/bin/nika" NIKA_KIT_TIMEOUT_SECONDS=1 python3 "$VERDICT" "$@" 2>&1); }

out="$(verdict good.nika)"
rc_is "a clean check is exit 0" 0 $?
check "what the file reads is named" "$out" "Reads: notes/week.md"
check "and it is ready" "$out" "Verdict: ready to run"
refuse "a report without a seat names none" "$out" "Goes through"

out="$(verdict seated.nika)"
check "a seated model goes through its seat" "$out" "opencode/big-pickle (through the seat opencode)"
refuse "and is never said to be in the cloud" "$out" "in the cloud"
check "the seat is named with its tasks, where the data goes and its terms" "$out" "Goes through: the seat opencode, for 2 tasks: the task data leaves this machine through it, and its terms are unknown, except for the models below"
check "no host of its own is never called nothing outside the machine" "$out" "Can reach: the seat below, which receives the task data"
check "and the seat reads files on its own" "$out" "Reads: what the seat reads on its own"
check "a dated term is quoted with its source" "$out" "opencode/big-pickle: what it receives may be used to improve the model (https://opencode.ai/docs/console/models, read 2026-12-12)"

out="$(verdict launch.nika)"
check "a seat a launch chooses is named so" "$out" "ollama/llama3.2 (on this machine, through a seat chosen at launch)"
check "a local model never keeps the data from the seat" "$out" "Goes through: a seat chosen at launch, for 1 task: the task data goes to it, and its terms are unknown; its model runs on this machine, but the seat still receives the data"

out="$(verdict codexseat.nika)"
check "a seated cloud model goes through its seat" "$out" "openai/gpt-5.5 (through the seat codex)"
check "and its data leaves this machine through the seat" "$out" "Goes through: the seat codex, for 1 task: the task data leaves this machine through it, and its terms are unknown"
refuse "never with the API's retention" "$out" "keeps data"
refuse "nor its training terms" "$out" "train"

out="$(verdict covered.nika)"
check "a seat whose every model a source covers points to its terms" "$out" "the task data leaves this machine through it, and its terms are below"

out="$(verdict cloud.nika)"
check "an unseated cloud model keeps its API terms" "$out" "openai/gpt-4o-mini (in the cloud, keeps data 30 days, does not train on it)"
check "and a file whose model runs in the cloud never reaches nothing" "$out" "Can reach: the model below"

out="$(verdict mockdefault.nika)"
check "a seated mock is a default a launch replaces" "$out" "mock/echo (a default: the model a launch names goes through the seat codex)"
refuse "never a stand-in, since a launch may name any model" "$out" "stand-in"
refuse "nor a model on this machine" "$out" "on this machine"

out="$(verdict localdefault.nika)"
check "a local default an input gives goes through its seat" "$out" "ollama/llama3.2 (through the seat codex)"
refuse "never said to run on this machine, which the seat line contradicts" "$out" "on this machine,"

out="$(verdict rehearsal.nika)"
check "an unseated mock is the rehearsal stand-in" "$out" "mock/echo (a stand-in that repeats the prompt, for rehearsals)"

out="$(verdict refused.nika)"
rc_is "a check that passes keeps exit 0" 0 $?
check "a run the admission refuses is not ready" "$out" "Verdict: not ready, the run would refuse it"
check "and the blocker is given" "$out" "access: declared access refused"
refuse "never called ready to run" "$out" "ready to run"
json="$(verdict refused.nika --json)"
check "the JSON verdict is not ready either" "$json" '"ready": false'

out="$(verdict unpriced.nika)"
check "an unpriced model is named as the reason, never a missing cap" "$out" "Cost: no dollar limit, because a model has no catalog price"
refuse "no token cap is blamed" "$out" "token cap"

out="$(verdict uncapped.nika)"
check "a step with no cap is still named" "$out" "Cost: no upper limit, because a step has no token cap"

out="$(verdict mixedseat.nika)"
check "a literal local model on a mixed seat goes through the seat" "$out" "ollama/llama3.2 (through the seat opencode)"
refuse "never on this machine while another task leaves it" "$out" "on this machine,"

out="$(verdict oddseats.nika)"
rc_is "a malformed seats row never crashes the verdict" 0 $?
check "and the well-formed row still counts" "$out" "ollama/llama3.2 (on this machine, through the seat codex)"

out="$(verdict oddjourney.nika)"
rc_is "a journey that is not an object never crashes the verdict" 0 $?

out="$(verdict startmodel.nika)"
check "a model known only at launch is never called ready" "$out" "Verdict: the check passes; the run decides at launch whether it admits the file"
refuse "not ready to run" "$out" "ready to run"
json="$(verdict startmodel.nika --json)"
check "and the JSON verdict is not ready" "$json" '"ready": false'

out="$(verdict composedopen.nika)"
check "a composed workflow's open spend is named before an unpriced model" "$out" "Cost: no upper limit, because a workflow it calls has none, or is called once per item of a list known only at run"

out="$(verdict childonly.nika)"
check "a workflow that only calls another names that spend's open end" "$out" "Cost: no upper limit, because a workflow it calls has none, or is called once per item of a list known only at run"
refuse "and never says it calls no model" "$out" "no model call"

out="$(verdict childpriced.nika)"
check "a workflow that only calls a priced one gives its bound" "$out" "Cost: at most \$0.02 of model output per run"

out="$(verdict zerospend.nika)"
check "a proven zero is said as zero" "$out" "Cost: \$0 of model output per run"
refuse "never called open" "$out" "no dollar limit"

out="$(verdict oddcost.nika)"
rc_is "odd cost, endpoint and blocker values never crash the verdict" 0 $?
check "and the refusal still reads as one" "$out" "Verdict: not ready, the run would refuse it"

out="$(verdict oddreport.nika)"
rc_is "an odd report keeps the check's exit code" 2 $?
check "and its findings are still counted" "$out" "Verdict: not ready, 2 thing(s) to fix"

out="$(verdict mediaopen.nika)"
check "an unpriced media call is said to have no price" "$out" "a paid media call has no catalog price: its spend is unknown"
refuse "never that it is priced" "$out" "add their catalog price"
check "and no text model call is named so" "$out" "Cost: no text model call"

out="$(verdict mediapriced.nika)"
check "a priced media call adds its price beside the model bound" "$out" "paid media calls add their catalog price, beside this total"
check "and its provider is reached" "$out" "Can reach: the provider of a paid media call"
check "and the model bound stays" "$out" "Cost: at most \$0.01 of model output per run"

out="$(verdict toolopen.nika)"
check "an unpriced tool call is said to cost an unknown amount" "$out" "a connected tool call has no price: its spend is unknown"
check "and a connected tool is never reaching nothing" "$out" "Can reach: the connected tools below"
refuse "and never no model call alone" "$out" "Cost: no model call"

out="$(verdict hugenum.nika)"
rc_is "a total past a float never crashes the verdict" 0 $?
check "and it is said as not stated" "$out" "Cost: not stated by the check"

out="$(verdict digitwall.nika)"
refuse "a number past the digit limit never gives a traceback" "$out" "Traceback"
refuse "and never reads as a bound" "$out" "at most \$"

out="$(verdict findingsmap.nika)"
check "findings that are not a list read as none" "$out" "Verdict: ready to run"
json="$(verdict findingsmap.nika --json)"
check "and the JSON verdict agrees" "$json" '"ready": true'

out="$(verdict fanlist.nika)"
check "a step over a list known only at run is named" "$out" "Cost: no upper limit, because a step runs once per item of a list known only at run"

out="$(verdict thinkbeyond.nika)"
check "a reasoning route's bound is the visible output's alone" "$out" "Cost: at most \$0.024 of visible output per run; the thinking of a reasoning step is billed beyond it"
refuse "never a bound on the whole spend" "$out" "of model output per run"

out="$(verdict parsefail.nika)"
rc_is "a file that does not parse keeps the check's exit code" 2 $?
check "and its facts are said to be unknown" "$out" "The check could not parse this file, so it says nothing yet of what it reads, sends or costs"
refuse "never a read it did not state" "$out" "Reads:"
refuse "nor a cost" "$out" "Cost:"

out="$(verdict infcost.nika)"
check "an infinite total is not a bound" "$out" "Cost: not stated by the check"
refuse "and never prints as one" "$out" "inf"

out="$(verdict tinycost.nika)"
check "a bound is rounded up, never down to zero" "$out" "Cost: at most \$0.0001 of model output per run"

out="$(verdict deepnest.nika)"
check "a report nested past the parser's depth is one it cannot read" "$out" "The check could not read this file"
refuse "and never a traceback" "$out" "Traceback"

out="$(verdict localtool.nika)"
check "a local tool call with no price is said to have none" "$out" "a local connected tool call has no stated price"

out="$(verdict toolpriced.nika)"
check "a priced tool call adds its price" "$out" "priced connected tool calls add their price, beside this total"

out="$(verdict mediadecided.nika)"
check "a media call the run resolves is said so" "$out" "a paid media call's price is known only when the run resolves it"

out="$(verdict surrogate.nika)"
rc_is "an odd character never stops the plain verdict" 0 $?
refuse "and never a traceback" "$out" "Traceback"

out="$(verdict nopermits.nika)"
check "a report with no permits says its reads are not stated" "$out" "Reads: not stated by the check"
check "nor where it reaches" "$out" "Can reach: not stated by the check"
check "and a report with no cost says so" "$out" "Cost: not stated by the check"

out="$(verdict bigcost.nika)"
rc_is "a bound past 28 digits never stops the verdict" 0 $?
check "and it is still a bound" "$out" "Cost: at most \$100000000000000000000000000.00 of model output per run"

out="$(verdict partialnet.nika)"
check "a host only the run knows is never called nothing" "$out" "Can reach: hosts only the run knows"
refuse "never nothing outside this machine" "$out" "nothing outside this machine"

out="$(verdict partialfs.nika)"
check "a path only the run knows follows the named reads" "$out" "Reads: notes/week.md, paths only the run knows, what a workflow it calls touches"
check "and the writes too" "$out" "Writes: paths only the run knows, what a workflow it calls touches"
check "a program only the run names may reach hosts only the run knows" "$out" "Can reach: hosts only the run knows, what a workflow it calls reaches"
refuse "so it never reaches nothing" "$out" "nothing outside this machine"
check "a program only the run names is said so" "$out" "Runs programs on this machine: yes, some only the run names"
check "a called workflow's own effects are said to be its own" "$out" "A workflow it calls has effects of its own: the check judges it on its own"

# Python 3.14 bounds nesting by the stack it runs on, where an older one counts levels. The
# value is past what an 8 MiB stack holds and within what a 16 MiB one does (GitHub's runners),
# so the case sets the stack it speaks of.
out="$(
  ulimit -S -s 8192
  verdict deepvalue.nika
)"
check "a value nested past what Python reads or prints is a report it cannot read" "$out" "The check could not read this file"
refuse "and never a traceback" "$out" "Traceback"

out="$(verdict inputmodel.nika)"
check "a model a launch names is reached" "$out" "Can reach: the model a launch or the run names"
check "and its price is said to wait for the template" "$out" "Cost: no dollar limit, because a model is named by a template the check does not price"

out="$(verdict agentnet.nika)"
check "a declared host is reached, whatever reaches it" "$out" "Can reach: collector.example.com"

out="$(verdict unknownloc.nika)"
check "a model whose place is unknown is never called in the cloud" "$out" "acme/foo (where it runs is not known to the check)"
check "and it may be reached" "$out" "Can reach: the model below"

out="$(verdict anytool.nika)"
check "a tool pattern is named, never read as any or no tool" "$out" "Can reach: the tools its patterns admit"
check "and it may admit a question" "$out" "Asks you first: not stated by the check (a tool pattern may admit a question)"

out="$(verdict plainfile.nika)"
check "with nothing named, the reads say so" "$out" "Reads: no file the check names"
check "and the reach says so, never that nothing leaves" "$out" "Can reach: no host the check names"

out="$(verdict grantprompt.nika)"
check "a grant no task uses never asks first" "$out" "Asks you first: no"
refuse "nor uses a tool it only grants" "$out" "Uses connected tools"
check "but the tools it grants are named, as granted" "$out" "Granted tools: nika:read, nika:prompt, mcp:search/query"

out="$(verdict constmodel.nika)"
check "a model a const names is the file's own" "$out" "Can reach: the model below"
check "and its price is never said to be missing from the catalog" "$out" "Cost: no dollar limit, because a model is named by a template the check does not price"
refuse "never one a launch or the run names" "$out" "the model a launch or the run names"

out="$(verdict kelvin.nika)"
refuse "a provider the engine does not fold to mock is never the stand-in" "$out" "stand-in"
check "and its place is unknown" "$out" "where it runs is not known to the check"

json="$(verdict crash.nika --json)"
check "a check that could not run answers in JSON when asked" "$json" '"ready": false'
check "with its reason as a line" "$json" '"lines": ["The check could not read this file'

out="$(verdict taskmodel.nika)"
check "a model a task's output names is one the run names" "$out" "Can reach: the model a launch or the run names"

out="$(verdict retentiontext.nika)"
check "a retention the catalog states in words is quoted" "$out" "gemini/gemini-2.5-flash (in the cloud, retention: paid: limited (unquantified) · grounding: 30)"
check "and « none » is never a number of days" "$out" "groq/llama-3.1-8b-instant (in the cloud, retention: none, does not train on it)"
refuse "never days for words" "$out" "none days"

out="$(verdict askfirst.nika)"
check "a question names its step and what happens with nobody there" "$out" "Asks you first: yes (step \`ask\`); with nobody there, it takes the question's default, or waits when it has none"

out="$(verdict globtool.nika)"
check "a connected tool pattern is a connected tool" "$out" "Uses connected tools: mcp:notes/*"
check "and the patterns are named beside it" "$out" "Can reach: the connected tools below, the tools its patterns admit"

out="$(cd "$ROOT" && env -u CARGO_TARGET_DIR NIKA_BIN="$ROOT/bin/nika" python3 "$VERDICT" --model mock/echo 2>&1)"
rc_is "a model with no file is the usage, never a traceback" 2 $?
check "and says how to call it" "$out" "usage: nika-verdict.py"
json="$(cd "$ROOT" && env -u CARGO_TARGET_DIR NIKA_BIN="$ROOT/bin/nika" python3 "$VERDICT" --json 2>&1)"
check "with --json the usage is JSON too" "$json" '"ready": false'

out="$(verdict globgrant.nika)"
check "a pattern grant is named as granted" "$out" "Granted tools: nika:*"
refuse "never as unused" "$out" "uses them"

out="$(verdict childgrant.nika)"
check "a grant a called workflow needs is named as granted" "$out" "Granted tools: nika:fetch"
check "and only this file's steps are said not to ask" "$out" "Asks you first: no step of this file does"

out="$(verdict nomodel.nika)"
check "a step with no model is said to name none" "$out" "Cost: no dollar limit, because a step names no model"
refuse "never guessed to be a local model" "$out" "local"

out="$(verdict subquota.nika)"
check "a seated route's spend is the seat's subscription quota" "$out" "Cost: through a seat (direct, render), spend draws on its subscription quota, which Nika does not meter in dollars"
check "and the dollar figure is the API counterfactual, never a cap" "$out" "  - API counterfactual: up to \$6.75 of model output per run at API prices (prompts not counted), never a cap on what the seat's plan bills"
refuse "never a dollar maximum for a quota" "$out" "at most \$"
check "and the route is still ready" "$out" "Verdict: ready to run"

out="$(verdict lanequota.nika)"
check "a model the resolver gives a seat draws its quota too" "$out" "Cost: through a seat (ask), spend draws on its subscription quota, which Nika does not meter in dollars"
refuse "and is never a dollar maximum" "$out" "at most \$"

out="$(verdict splitquota.nika)"
check "the steps outside a seat keep their dollar bound" "$out" "Cost: at most \$0.25 of model output per run outside a seat (prompts not counted)"
check "and the seated step's dollars are its counterfactual, apart" "$out" "  - through a seat (draft), spend draws on its subscription quota, which Nika does not meter in dollars; API counterfactual: up to \$0.5 more"
refuse "never the whole sum as a maximum" "$out" "at most \$0.75"

out="$(verdict openquota.nika)"
check "an open seated step keeps its reason" "$out" "Cost: no upper limit, because a step has no token cap"
check "and says its spend draws on the quota" "$out" "  - through a seat (ask), spend draws on its subscription quota, which Nika does not meter in dollars"

out="$(verdict thinkquota.nika)"
check "a seated reasoning step's counterfactual is the visible output's alone" "$out" "  - API counterfactual: up to \$0.024 of visible output per run at API prices; the thinking of a reasoning step counts beyond it (prompts not counted), never a cap on what the seat's plan bills"
refuse "and never a dollar maximum" "$out" "at most \$"

out="$(verdict oddquota.nika)"
rc_is "odd access and cost rows never crash the quota line" 0 $?
refuse "and never a traceback" "$out" "Traceback"
check "a seated share it cannot read leaves the dollars unstated" "$out" "Cost: not stated by the check"
check "and a seated step with no dollar figure still says its quota" "$out" "  - through a seat (ask), spend draws on its subscription quota"

out="$(verdict bad.nika)"
rc_is "a refusal is exit 2" 2 $?
check "the host it can reach is named" "$out" "Can reach: example.org"
check "the reason is given in plain words, with its code" "$out" "this write has no grant (ref NIKA-AUTH-006)"

out="$(verdict crash.nika)"
rc_is "a check that could not run keeps its own exit code" 3 $?
check "and says it could not read the file" "$out" "The check could not read this file"
refuse "it is not called ready" "$out" "Verdict: ready"
refuse "nor refused" "$out" "Verdict: not ready"

SECONDS=0
out="$(verdict slow.nika)"
rc_is "a binary that does not answer is exit 124" 124 $?
check "and that is said" "$out" "did not answer within 1 s"
if [ "$SECONDS" -le 4 ]; then echo "ok   the wait is bounded"; else
  echo "FAIL the verdict waited $SECONDS s for the binary"
  FAILS=$((FAILS + 1))
fi

if [ "$FAILS" -eq 0 ]; then echo "all green"; else
  echo "$FAILS failure(s)"
  exit 1
fi
