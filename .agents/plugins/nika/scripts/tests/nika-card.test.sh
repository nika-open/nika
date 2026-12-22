#!/usr/bin/env bash
# nika-card.test · the plan and review card, on a stub binary. No model,
# no run.
#
# Laws under test: every line is read off `nika check` and `nika inspect`,
# never off the YAML · a host, a write outside the project and a program
# are named as effects · a review is asked for above eight tasks or when an
# effect leaves the machine · an unpriced model is never called free · a
# model a task pins is named as called even on a mock run, the workflow's
# own model, which the mock replaces, is not · an effect the check could not
# pin (`permits.partial`) and a workflow the file calls are named, never read
# as « no » · paid media is spend and leaves the machine · a model in the
# cloud receives the task data, a local or mock one does not, and with no
# model chosen the card says the answer depends on it · the exit code tells a
# clean check (0) from a refused one (2), no card (3) and no binary (127).
#
# Usage: nika-card.test.sh  (exit 0 = all green)
set -uo pipefail

command -v python3 >/dev/null 2>&1 || {
  echo "FAIL nika-card.test: python3 is absent, so nothing was asserted" >&2
  exit 1
}
CARD="$(cd "$(dirname "$0")/.." && pwd)/nika-card.py"
ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
export HOME="$ROOT/home"
mkdir -p "$HOME"
FAILS=0
check() { # check <label> <haystack> <needle>
  if grep -qF -- "$3" <<<"$2"; then echo "ok   $1"; else
    echo "FAIL $1 — missing: $3"
    FAILS=$((FAILS + 1))
  fi
}
rc_is() { # rc_is <label> <want> <got>
  if [ "$2" -eq "$3" ]; then echo "ok   $1"; else
    echo "FAIL $1 — exit $3, wanted $2"
    FAILS=$((FAILS + 1))
  fi
}

mkdir -p "$ROOT/bin"
# The stub answers from the file's NAME: the YAML itself is never a source.
cat >"$ROOT/bin/nika" <<'STUB'
#!/usr/bin/env bash
# The local engines' rows as nika 0.129.0 prints them: an address stands on a row only when the
# environment gives the engine one that is not this machine's.
if [ "$1" = catalog ]; then
  [ -z "${STUB_NO_CATALOG:-}" ] || exit 3
  printf '%s\n' "◆ LOCAL (zero key)" \
    "│  ollama         ollama/qwen3.5:4b · ollama/llama3.2:3b · no key${STUB_OLLAMA_AT:+ → $STUB_OLLAMA_AT}" \
    "│  lmstudio       lmstudio/qwen3.5-4b · no key${STUB_LMSTUDIO_AT:+ → $STUB_LMSTUDIO_AT}" "" \
    "◆ CLOUD (key named by env var · the value is never read here)" \
    "│  mistral        mistral/mistral-large-latest · MISTRAL_API_KEY"
  exit 0
fi
file="$2"
case "$1 $(basename "$file" .nika)" in
  "check small")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"hints":[],"verdicts":{"blockers":[]},"permits":{"needed":{"exec":false,"fs":{"read":["./in/a.json"],"write":[]},"net":{"http":[]},"tools":["nika:read"]}},"cost":{"bounded_total_usd":0,"tasks":[]},"data_journey":{"sources":[{"kind":"fs.read","target":"./in/a.json"}],"writes":[],"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   no model call" ;;
    esac
    ;;
  "inspect small") echo '{"workflow":"small","nodes":[{"id":"a","kind":"task","tool":"nika:read"},{"id":"b","kind":"task","tool":"nika:jq"}],"edges":[{"from":"a","to":"b","kind":"data"}]}' ;;
  "check overcap")
    case " $* " in
      *" --json "*)
        echo '{"clean":false,"findings":[{"kind":"model","gate":"MODELS","severity":"error","task":"t","message":"model `openai/gpt-4o-mini`: max_tokens above its cap"}],"verdicts":{"blockers":["capacity: openai/gpt-4o-mini · max_tokens above its cap"]},"permits":{"needed":{}},"cost":{"tasks":[]},"data_journey":{"model_endpoints":[]}}'
        exit 2
        ;;
      *) printf '%s\n' "  COST   no model call" ;;
    esac
    ;;
  "inspect overcap") echo '{"workflow":"overcap","nodes":[{"id":"t","kind":"task"}],"edges":[]}' ;;
  "check wide")
    case " $* " in
      *" --model mock/echo "*)
        echo '{"clean":false,"data_journey":{"model_endpoints":[{"model":"mock/echo","task":"draft","provider":"mock","priced":false},{"model":"home/tiny","task":"label","priced":false}]}}'
        exit 2
        ;;
      *" --json "*)
        echo '{"clean":false,"native_strict_clean":false,"paid_ready":false,"findings":[{"code":"NIKA-SEC-009","message":"private data, outside content and a way out"}],"hints":[{"kind":"unbounded_output","task":"draft"}],"verdicts":{"blockers":[]},"permits":{"needed":{"exec":["git"],"fs":{"read":["./state/seen.json"],"write":["./state/seen.json","/tmp/elsewhere.txt"]},"net":{"http":["api.example.com"]},"tools":["nika:fetch","nika:notify","mcp:tracker/create"]}},"cost":{"bounded_total_usd":0.42,"tasks":[{"task":"draft","unbounded_reason":"no max_tokens"}]},"data_journey":{"sources":[{"kind":"fs.read","target":"./state/seen.json"}],"writes":["./state/seen.json"],"model_endpoints":[{"model":"acme/large","task":"draft","priced":true},{"model":"home/tiny","task":"label","priced":false}]}}'
        exit 2
        ;;
      *) printf '%s\n' "  COST   ≤ \$0.42 bounded · 1 task without a ceiling" ;;
    esac
    ;;
  "inspect wide") echo '{"workflow":"wide","nodes":[{"id":"t1","kind":"task","tool":"nika:fetch"},{"id":"t2","kind":"task","tool":"nika:jq","when":"x"},{"id":"t3","kind":"task","fan_out":true},{"id":"t4","kind":"task","tool":"nika:prompt"},{"id":"t5","kind":"task"},{"id":"t6","kind":"task"},{"id":"t7","kind":"task"},{"id":"t8","kind":"task"},{"id":"t9","kind":"task","tool":"nika:write"}],"edges":[{"from":"t1","to":"t9","kind":"data"},{"from":"t2","to":"t9","kind":"data"},{"from":"t1","to":"t5","kind":"control","predicate":"failure"}]}' ;;
  "check seated" | "check launch")
    case "$(basename "$file" .nika)" in
      seated) ref='{"id":"codex"}' ;;
      *) ref='{"id":null}' ;;
    esac
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"hints":[],"verdicts":{"blockers":[]},"permits":{"needed":{"exec":false,"fs":{"read":[],"write":[]},"net":{"http":[]},"tools":[]}},"cost":{"bounded_total_usd":0,"tasks":[]},"data_journey":{"sources":[],"writes":[],"model_endpoints":[{"model":"ollama/llama3.2","task":"ask","provider":"ollama","locus":"local","priced":false,"seat":'"$ref"'}],"seats":[{"seat":'"$ref"',"tasks":["ask"],"terms_unknown_for":["ask"],"local_models":true}]}}' ;;
      *) printf '%s\n' "  COST   not priced" ;;
    esac
    ;;
  "inspect seated" | "inspect launch") echo '{"workflow":"seat","nodes":[{"id":"ask","kind":"task"}],"edges":[]}' ;;
  # What the check could not pin: the shapes of nika-verdict.test.sh.
  "check partialnet")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"permits":{"needed":{"exec":false,"tools":["nika:fetch"]},"declared":{"tools":["nika:fetch"],"net":{"http":["example.com"]}},"partial":{"exec":false,"net":true,"fs":false,"composed":false}},"cost":{"tasks":[]},"data_journey":{"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   no model call" ;;
    esac
    ;;
  "check partialfs")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"permits":{"needed":{"exec":false,"fs":{"read":["notes/week.md"]},"tools":["nika:read","nika:write"]},"declared":{"tools":["nika:read","nika:write"],"fs":{"read":["notes/**"],"write":["./out/**","/srv/shared/**"]}},"partial":{"exec":false,"net":false,"fs":true,"composed":false}},"cost":{"tasks":[]},"data_journey":{"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   no model call" ;;
    esac
    ;;
  "check partialexec")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"permits":{"needed":{"exec":true},"declared":{"exec":true},"partial":{"exec":true,"net":false,"fs":false,"composed":false}},"cost":{"tasks":[]},"data_journey":{"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   no model call" ;;
    esac
    ;;
  "check composed")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"permits":{"needed":{"exec":false},"declared":{"tools":["nika:write"],"fs":{"read":["./out/**"],"write":["./out/**"]}},"partial":{"exec":false,"net":false,"fs":false,"composed":true}},"cost":{"tasks":[],"composed":[{"task":"each","target":"./child.nika","has_unbounded":true}]},"data_journey":{"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   1 composed child call" ;;
    esac
    ;;
  "check media")
    case " $* " in
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"permits":{"needed":{"exec":false,"tools":["nika:image_generate"]},"declared":{"tools":["nika:image_generate"]},"partial":{"exec":false,"net":false,"fs":false,"composed":false}},"cost":{"tasks":[],"media":[{"task":"img","tool":"nika:image_generate","provider":"acme","model":"pic-2","priced":true,"usd_per_call":0.005},{"task":"say","tool":"nika:tts_generate","provider":"voices","priced":false,"usd_per_call":null},{"task":"any","tool":"nika:image_generate","provider":"${{ inputs.maker }}","priced":false,"usd_per_call":null,"run_decided":true}]},"data_journey":{"model_endpoints":[]}}' ;;
      *) printf '%s\n' "  COST   3 paid media calls" ;;
    esac
    ;;
  "inspect partialnet" | "inspect partialfs" | "inspect partialexec" | "inspect composed" | "inspect media") echo '{"workflow":"unpinned","nodes":[{"id":"t","kind":"task"}],"edges":[]}' ;;
  # One task reads a file, the next hands it to a model: the shapes nika 0.129.0 returns.
  "check tocloud" | "check tolocal" | "check tomock" | "check nomodel" | "check inputmodel" | "check unplaced" | "check routed" | "check seatonly" | "check aliased")
    cloud='{"locus":"cloud","model":"openai/gpt-4o-mini","priced":true,"provider":"openai","recognized":true,"retention":"30","task":"sum","trains":"no"}'
    local='{"locus":"local","model":"ollama/llama3.2","priced":false,"provider":"ollama","recognized":true,"retention":"none","task":"sum","trains":"no"}'
    seats=''
    case "$(basename "$file" .nika)" in
      seatonly) ends="" model=null seats=',"seats":[{"seat":{"id":"codex"},"tasks":["sum"],"terms_unknown_for":["sum"]}]' ;;
      tocloud) ends="$cloud,${cloud/sum/again}" model='"openai/gpt-4o-mini"' ;;
      tolocal) ends="$local" model='"ollama/llama3.2"' ;;
      aliased) ends="${local//ollama/lm-studio}" model='"lm-studio/llama3.2"' ;;
      tomock) ends='{"locus":"local","model":"mock/echo","priced":false,"provider":"mock","recognized":true,"retention":"none","task":"sum","trains":"no"}' model='"mock/echo"' ;;
      nomodel) ends="" model=null ;;
      inputmodel) ends="$local" model='"${{ inputs.m }}"' ;;
      unplaced) ends='{"locus":"unknown","model":"acme/large","priced":false,"provider":"acme","recognized":false,"retention":null,"task":"sum","trains":null}' model='"acme/large"' ;;
      routed) ends="$local,"'{"locus":"cloud","model":"mistral/mistral-small-latest","priced":true,"provider":"mistral","recognized":true,"retention":"unspecified","task":"sum","trains":"opt-out"}' model='"ollama/llama3.2"' ;;
    esac
    case " $* " in
      *" --model mock/echo "*) echo '{"clean":true,"data_journey":{"model_endpoints":[{"locus":"local","model":"mock/echo","provider":"mock","task":"sum"}]}}' ;;
      *" --json "*) echo '{"clean":true,"native_strict_clean":true,"paid_ready":true,"findings":[],"hints":[],"verdicts":{"blockers":[]},"permits":{"needed":{"exec":false,"fs":{"read":["notes.md"],"write":[]},"tools":["nika:read"]},"partial":{"exec":false,"net":false,"fs":false,"composed":false}},"cost":{"tasks":[{"task":"sum","model":'"$model"'}]},"data_journey":{"sources":[{"kind":"fs.read","target":"notes.md","tasks":["load"]}],"writes":[],"model_endpoints":['"$ends"']'"$seats"'}}' ;;
      *) printf '%s\n' "  COST   as the check prints it" ;;
    esac
    ;;
  "inspect tocloud" | "inspect tolocal" | "inspect tomock" | "inspect nomodel" | "inspect inputmodel" | "inspect unplaced" | "inspect routed" | "inspect seatonly" | "inspect aliased") echo '{"workflow":"sum","nodes":[{"id":"load","kind":"task","tool":"nika:read"},{"id":"sum","kind":"task"}],"edges":[{"from":"load","to":"sum","kind":"data"}]}' ;;
  "check mute") echo "this is not json" ;;
  *) exit 64 ;;
esac
STUB
chmod +x "$ROOT/bin/nika"
: >"$ROOT/small.nika"
: >"$ROOT/wide.nika"
: >"$ROOT/mute.nika"
: >"$ROOT/seated.nika"
: >"$ROOT/launch.nika"
for name in partialnet partialfs partialexec composed media tocloud tolocal tomock nomodel inputmodel unplaced routed seatonly aliased; do : >"$ROOT/$name.nika"; done
card() { env -u CARGO_TARGET_DIR NIKA_BIN="$ROOT/bin/nika" python3 "$CARD" "$@" 2>&1; }

out="$(card "$ROOT/small.nika")"
rc_is "a clean check is exit 0" 0 $?
check "a job that only reads is said to" "$out" "reads only            yes"
check "the depth counts come from inspect" "$out" "tasks 2 · builtins 2"
check "no gate is said in plain words" "$out" "none: a run never waits for a person"
check "the cost line is the one check prints" "$out" "COST   no model call"
check "a small local job leaves the review optional" "$out" "Review    optional"
check "a job with no model says no model is called on mock" "$out" "called even on mock   no"
if grep -qF "seat" <<<"$out"; then
  echo "FAIL a report without a seat names one"
  FAILS=$((FAILS + 1))
else echo "ok   a report without a seat names none"; fi

out="$(card "$ROOT/wide.nika")"
rc_is "a refused check is exit 2" 2 $?
check "the refusal is named with its code" "$out" "NIKA-SEC-009"
check "a host leaves the machine" "$out" "host api.example.com"
check "the card does not guess what a call to a host does" "$out" "not whether a call there reads or sends"
check "a write outside the project leaves the machine" "$out" "write outside the project /tmp/elsewhere.txt"
check "a notification and an MCP tool leave the machine" "$out" "tool nika:notify, tool mcp:tracker/create"
check "a priced model is spend" "$out" "acme/large (draft)"
check "an unpriced model is never called free" "$out" "unpriced, never free  home/tiny (label)"
check "a model a task pins is called even on a mock run" "$out" "called even on mock   home/tiny (label)"
check "and the card says what that means for a rehearsal" "$out" "never rehearse it on the mock model"
if grep -qF "acme/large" < <(grep -F "called even on mock" <<<"$out"); then
  echo "FAIL the workflow's own model, which the mock replaces, is listed as called on mock"
  FAILS=$((FAILS + 1))
else echo "ok   the workflow's own model, which the mock replaces, is not listed"; fi
check "a program is named" "$out" "runs programs         git"
check "a path both read and written is state between runs" "$out" "./state/seen.json"
check "branches, failure routes, joins, fan-outs and gates are counted" "$out" "when: 1 · failure routes 1 · joins 1 · fan-outs 1 · gates 1"
check "a task without a ceiling is named" "$out" "draft (no max_tokens)"
check "nine tasks and an effect that leaves ask for a review" "$out" "Review    needed: 9 tasks, an effect leaves the machine, it runs a program"
data="$(card "$ROOT/wide.nika" --json)"
if printf '%s' "$data" | python3 -I -c 'import json,sys; d=json.load(sys.stdin); sys.exit(0 if d["depth"]["tasks"] == 9 and d["review"] and not d["verdict"]["clean"] else 1)'; then
  echo "ok   --json carries the same card as data"
else
  echo "FAIL --json is not the expected shape"
  FAILS=$((FAILS + 1))
fi

# ── a declared seat receives the task data whatever model it runs
out="$(card "$ROOT/seated.nika")"
check "a named seat leaves the machine, even with a local model" "$out" "seat codex (ask)"
check "and the card says what it cannot know of a seat" "$out" "a seat receives the task data; check cannot know whether it sends it on"
check "and asks for a review" "$out" "an effect leaves the machine"
out="$(card "$ROOT/launch.nika")"
check "a seat a launch chooses is named so" "$out" "a seat chosen at launch (ask)"

# ── what the check could not pin is named, never read as « no »
lacks() { # lacks <label> <haystack> <needle>
  if grep -qF -- "$3" <<<"$2"; then
    echo "FAIL $1 — found: $3"
    FAILS=$((FAILS + 1))
  else echo "ok   $1"; fi
}
out="$(card "$ROOT/partialnet.nika")"
rc_is "a check with a computed address is still exit 0" 0 $?
check "a computed address leaves the machine" "$out" "leaves the machine    hosts only the run knows, among example.com"
check "and the job does not only read" "$out" "reads only            no"
check "and the review is needed" "$out" "Review    needed: an effect leaves the machine, an effect only the run knows"
out="$(card "$ROOT/partialfs.nika")"
check "a computed path is read" "$out" "reads                 notes/week.md, paths only the run knows, under notes/**"
check "a computed path is written, under what the file admits" "$out" "writes in the project paths only the run knows, under ./out/**"
check "a computed path may land outside the project when the file admits it" "$out" "paths only the run knows, outside the project under /srv/shared/**"
check "and the job does not only read" "$out" "reads only            no"
check "and the review is needed" "$out" "an effect only the run knows"
out="$(card "$ROOT/partialexec.nika")"
check "a program only the run names is a program" "$out" "runs programs         programs only the run names"
check "and it may reach any host" "$out" "leaves the machine    hosts only the run knows"
check "and it may write any path" "$out" "writes in the project paths only the run knows"
check "and the review is needed" "$out" "it runs a program"
out="$(card "$ROOT/composed.nika")"
check "a workflow the file calls may write" "$out" "writes in the project what a workflow it calls writes, under ./out/**"
check "a workflow the file calls may read" "$out" "reads                 what a workflow it calls reads, under ./out/**"
check "a workflow the file calls may send" "$out" "leaves the machine    what a workflow it calls reaches or sends"
check "a workflow the file calls may call its own model on a mock run" "$out" "called even on mock   the models a workflow it calls pins"
check "and the card says where its effects are read" "$out" "a workflow it calls has effects of its own: draw its card too"
check "and the job does not only read" "$out" "reads only            no"
check "and the review is needed" "$out" "Review    needed: it calls a workflow with effects of its own"

# ── paid media is spend, and what it is given goes to its provider
out="$(card "$ROOT/media.nika")"
check "a priced media call is spend" "$out" "spends                acme/pic-2 (img)"
check "a media call with no price is never called free" "$out" "unpriced, never free  voices (say), a media provider the run names (any)"
check "a paid media call leaves the machine" "$out" "leaves the machine    media provider acme (img), media provider voices (say), a media provider the run names (any)"
check "the mock model does not replace a media provider" "$out" "called even on mock   acme/pic-2 (img), voices (say)"
check "and the job does not only read" "$out" "reads only            no"
check "and the review is needed" "$out" "Review    needed: an effect leaves the machine"

# ── a model in the cloud receives what the job reads: the person decides on that row
leaves_is() { # leaves_is <label> <card> <the whole row>
  local got
  got="$(sed -n 's/^  leaves the machine    //p' <<<"$2")"
  if [ "$got" = "$3" ]; then echo "ok   $1"; else
    echo "FAIL $1 — the row says: $got"
    FAILS=$((FAILS + 1))
  fi
}
out="$(card "$ROOT/tocloud.nika")"
rc_is "a job that calls a cloud model is still exit 0" 0 $?
leaves_is "the provider that receives the task data is named once, with its terms" "$out" "task data to openai · retention 30 days · training no"
check "and the job does not only read" "$out" "reads only            no"
check "and the review line does not call it local" "$out" "Review    optional: small, and only a model may receive the task data"
check "the mock stands in for it on a rehearsal" "$out" "called even on mock   no"
out="$(card "$ROOT/tolocal.nika")"
leaves_is "a model on this machine sends nothing" "$out" "no"
check "and the job only reads" "$out" "reads only            yes"
check "and stays small and local" "$out" "Review    optional: small and local"
at="http://gpu-box:11434/v1/chat/completions (lan)"
out="$(STUB_OLLAMA_AT="$at" card "$ROOT/tolocal.nika")"
leaves_is "a local engine at another machine's address receives the task data there" "$out" "task data to ollama · it answers at gpu-box:11434 (lan)"
out="$(STUB_OLLAMA_AT="http://***@192.0.2.7:11434/v1/chat/completions (remote)" card "$ROOT/tolocal.nika")"
leaves_is "its address is named without what stands before the host" "$out" "task data to ollama · it answers at 192.0.2.7:11434 (remote)"
out="$(STUB_OLLAMA_AT="http://0.0.0.0:11434/v1/chat/completions (remote)" card "$ROOT/tolocal.nika")"
leaves_is "an address that means every interface of this machine sends nothing" "$out" "no"
out="$(STUB_OLLAMA_AT="$at" card "$ROOT/tomock.nika")"
leaves_is "an engine the job does not call is not named" "$out" "no"
out="$(STUB_LMSTUDIO_AT="http://box:1234/v1/chat/completions (lan)" card "$ROOT/aliased.nika")"
leaves_is "an engine called by its other name is found" "$out" "task data to lm-studio · it answers at box:1234 (lan)"
out="$(STUB_NO_CATALOG=1 card "$ROOT/tolocal.nika")"
leaves_is "an address the binary did not give is never « no »" "$out" "task data to ollama · the address it answers at was not read"
out="$(card "$ROOT/tomock.nika")"
leaves_is "the mock model sends nothing" "$out" "no"
out="$(card "$ROOT/nomodel.nika")"
leaves_is "with no model chosen the answer depends on it" "$out" "depends on the model: none is chosen yet"
check "and the job is not said to only read" "$out" "reads only            no"
out="$(card "$ROOT/inputmodel.nika")"
leaves_is "a local default does not answer for the model a launch names" "$out" "depends on the model the launch names"
out="$(card "$ROOT/unplaced.nika")"
leaves_is "a model whose place the check does not know is never « no »" "$out" "task data to acme · where it runs is not known to the check"
out="$(card "$ROOT/routed.nika")"
leaves_is "a cloud route beside a local one is named" "$out" "task data to mistral · retention unspecified · training opt-out"
out="$(card "$ROOT/seated.nika")"
lacks "a call through a seat is the seat's, never its API's" "$out" "task data to"
out="$(card "$ROOT/seatonly.nika")"
leaves_is "a seat with no model is the seat's item, not an open question" "$out" "seat codex (sum)"

out="$(card "$ROOT/small.nika")"
lacks "a job the check pins whole names nothing the run decides" "$out" "only the run"
lacks "and no workflow it calls" "$out" "a workflow it calls"

# ── the plan the person approved, and what was added since
export CLAUDE_PLUGIN_DATA="$ROOT/data"
mkdir -p "$ROOT/data"
out="$(card "$ROOT/small.nika" --since-plan)"
rc_is "with no remembered plan the exit code is the check's" 0 $?
check "and it is said" "$out" "no plan was remembered for this file"
card "$ROOT/small.nika" --plan >/dev/null
out="$(card "$ROOT/small.nika" --since-plan)"
rc_is "a file that kept to its plan is exit 0" 0 $?
check "and it is said" "$out" "no effect was added"
if ls "$ROOT"/*.json >/dev/null 2>&1; then
  echo "FAIL the remembered plan was written beside the workflow"
  FAILS=$((FAILS + 1))
else echo "ok   the remembered plan stays out of the project"; fi
sed -i.bak 's|"net":{"http":\[\]}|"net":{"http":["new.example.org"]}|' "$ROOT/bin/nika"
out="$(card "$ROOT/small.nika" --since-plan)"
rc_is "an effect added since the plan is exit 4" 4 $?
check "and the added effect is named" "$out" "leaves the machine: host new.example.org"
# Recording the plan again replaces it. That cannot be prevented from here,
# so it is made visible: the card names what the earlier plan did not have.
out="$(card "$ROOT/small.nika" --plan)"
check "a plan recorded again says it replaced the earlier one" "$out" "REPLACED the plan remembered for this file"
check "and names the effect the earlier plan did not have" "$out" "leaves the machine: host new.example.org"
out="$(card "$ROOT/small.nika" --plan)"
check "the same plan recorded twice adds nothing" "$out" "no effect was added"
mv "$ROOT/bin/nika.bak" "$ROOT/bin/nika"
# An address computed after the plan is an effect the plan did not have.
card "$ROOT/small.nika" --plan >/dev/null
sed -i.bak 's|"tools":\["nika:read"\]}}|"tools":["nika:read"]},"partial":{"exec":false,"net":true,"fs":false,"composed":false}}|' "$ROOT/bin/nika"
out="$(card "$ROOT/small.nika" --since-plan)"
rc_is "an address computed since the plan is exit 4" 4 $?
check "and it is named" "$out" "leaves the machine: hosts only the run knows"
sed -i 's|"net":true,"fs":false,"composed":false|"net":false,"fs":false,"composed":true|' "$ROOT/bin/nika" 2>/dev/null \
  || sed -i '' 's|"net":true,"fs":false,"composed":false|"net":false,"fs":false,"composed":true|' "$ROOT/bin/nika"
out="$(card "$ROOT/small.nika" --since-plan)"
rc_is "a workflow called since the plan is exit 4" 4 $?
check "and it is named" "$out" "leaves the machine: what a workflow it calls reaches or sends"
mv "$ROOT/bin/nika.bak" "$ROOT/bin/nika"

out="$(card "$ROOT/mute.nika")"
rc_is "output that is not JSON is exit 3" 3 $?
check "and it is said plainly" "$out" "No card: nika check printed no JSON"
out="$(card "$ROOT/absent.nika")"
rc_is "a file that is not there is exit 3" 3 $?
out="$(NIKA_BIN="$ROOT/bin/absent" PATH="/usr/bin:/bin" python3 "$CARD" "$ROOT/small.nika" 2>&1)"
rc_is "a missing binary is exit 127" 127 $?
check "and it is said plainly" "$out" "nika is not installed"

# ── a row with no code, and the capacity blocker that would repeat it
: >"$ROOT/overcap.nika"
out="$(card "$ROOT/overcap.nika")"
check "a row with no code is named by its kind" "$out" "model: model \`openai/gpt-4o-mini\`"
if grep -qF "None:" <<<"$out" || grep -qF "blocker: capacity:" <<<"$out"; then
  echo "FAIL a codeless row reads None, or its capacity blocker repeats it"
  FAILS=$((FAILS + 1))
else echo "ok   a codeless row is never None, and its capacity blocker is not said twice"; fi

if [ "$FAILS" -eq 0 ]; then echo "all green"; else
  echo "$FAILS failure(s)"
  exit 1
fi
