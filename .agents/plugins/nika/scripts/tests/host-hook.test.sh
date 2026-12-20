#!/usr/bin/env bash
# host-hook.test.sh · the host adapter rewrites payloads and answers, and
# judges nothing itself.
#
# The kit's hook scripts are replaced by stubs that record the payload they
# receive and answer the way the real ones do (exit 2 with the reason on
# stderr, or a context to add). The real adapter runs against them, so each
# case proves one translation: Codex's apply_patch becomes one edit payload
# per workflow file, and Antigravity's payloads become the ones the scripts
# read, their answers coming back as Antigravity's JSON. No case ever reads
# "allow" from the adapter: a guard that does not refuse gives no opinion.
#
# Usage: host-hook.test.sh  (exit 0 = all green)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ADAPTER="$HERE/../host-hook.py"
command -v python3 >/dev/null 2>&1 || {
  echo "FAIL host-hook.test: python3 is absent, so no translation was played" >&2
  exit 1
}
T="$(cd -P "$(mktemp -d)" && pwd)" # the real folder: the adapter resolves links
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/kit/scripts" "$T/log" "$T/work/dirty" "$T/work/clean" "$T/work/sub/inner" "$T/work/other" "$T/outside" \
  "$T/work/both" "$T/work/sub/both" "$T/work2/only2"
ln -s "$T/outside" "$T/work/link-out"
cp "$ADAPTER" "$T/kit/scripts/host-hook.py"
fails=0

# The stubs' bodies are shell text for the stub itself, so their $ stays
# unexpanded here on purpose.
# shellcheck disable=SC2016
stub() { # stub <name> <body>: a kit script that logs its payload, then runs body
  {
    printf '#!/bin/bash\nin="$(cat)"\nn=$(ls "%s/log" | wc -l | tr -d " ")\n' "$T"
    printf 'printf "%%s|%%s" "$(pwd -P)" "${CLAUDE_PROJECT_DIR:-}" > "%s/where-%s"\n' "$T" "$1"
    printf 'printf "%%s" "$in" > "%s/log/$n-%s.json"\n' "$T" "$1"
    printf '%s\n' "$2"
  } >"$T/kit/scripts/$1"
  chmod +x "$T/kit/scripts/$1"
}
# shellcheck disable=SC2016
stub check-on-edit.sh 'case "$in" in *bad*) echo "FINDING in the bad workflow" >&2; exit 2 ;; esac; echo "{}"'
# shellcheck disable=SC2016
stub guard-run.sh 'case "$in" in *"run bad"*) echo "DENIED: the check is red" >&2; exit 2 ;; *ask-me*) echo "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"say yes\"}}" ;; esac; exit 0'
# shellcheck disable=SC2016
stub stop-gate.sh 'case "$in" in *"\"stop_hook_active\": true"*) exit 0 ;; *dirty*) echo "fix the red workflow" >&2; exit 2 ;; esac; exit 0'
stub session-context.sh 'echo "{\"hookSpecificOutput\":{\"hookEventName\":\"SessionStart\",\"additionalContext\":\"CTX-LINE\"}}"'
stub session-status.sh 'echo "{\"hookSpecificOutput\":{\"hookEventName\":\"SessionStart\",\"additionalContext\":\"STATUS-LINE\"}}"'

send() { cat >"$T/in"; } # send : the next payload, from stdin
play() {                 # play <args...> : the sent payload -> "$T/out" "$T/err", rc in $rc
  rm -f "$T"/log/* "$T"/where-*
  rc=0
  python3 -I "$T/kit/scripts/host-hook.py" "$@" <"$T/in" >"$T/out" 2>"$T/err" || rc=$?
}
expect() { # expect <name> <condition-result 0/1> <detail>
  if [ "$2" -eq 0 ]; then printf 'ok    %s\n' "$1"; else
    printf 'FAIL  %s\n      %s\n' "$1" "$3" >&2
    fails=$((fails + 1))
  fi
}
jget() { # jget <file> <key>... : one value of a JSON file, read key by key
  python3 -I -c 'import json,sys
d = json.load(open(sys.argv[1]))
for k in sys.argv[2:]:
    d = d.get(k) if isinstance(d, dict) else None
print("" if d is None else d)' "$@" 2>/dev/null
}
logs() { # logs : how many payloads the stubs recorded
  local n=0 f
  for f in "$T"/log/*.json; do [ -e "$f" ] && n=$((n + 1)); done
  echo "$n"
}

# --- Codex: apply_patch --------------------------------------------------
patch='*** Begin Patch\n*** Add File: flows/new.nika\n+nika: new\n*** Update File: bad.nika\n@@\n-a\n+b\n*** Update File: README.md\n@@\n*** Update File: old.nika\n*** Move to: moved/nika.yaml\n*** Delete File: gone.nika\n*** End Patch'
printf '{"hook_event_name":"PostToolUse","session_id":"s1","cwd":"%s","tool_name":"apply_patch","tool_input":{"command":"%s"}}' \
  "$T/work" "$patch" | send
play codex-edit
expect "codex · a patch with findings exits 2" "$([ "$rc" -eq 2 ] && echo 0 || echo 1)" "rc=$rc"
expect "codex · the findings reach stderr" "$(grep -q 'FINDING in the bad workflow' "$T/err" && echo 0 || echo 1)" "$(cat "$T/err")"
expect "codex · one check per workflow the patch adds, updates or moves to (3), none for README or a deletion" \
  "$([ "$(logs)" -eq 3 ] && echo 0 || echo 1)" "$(ls "$T/log")"
first="0-check-on-edit.sh.json"
expect "codex · the edit payload is Claude Code's, with an absolute file_path" \
  "$([ "$(jget "$T/log/$first" tool_input file_path)" = "$T/work/flows/new.nika" ] && [ "$(jget "$T/log/$first" hook_event_name)" = PostToolUse ] && echo 0 || echo 1)" \
  "$(cat "$T/log/$first")"
expect "codex · a move is judged at its new path" "$(grep -l "moved/nika.yaml" "$T"/log/* >/dev/null 2>&1 && echo 0 || echo 1)" "$(cat "$T"/log/*)"

printf '{"hook_event_name":"PostToolUse","cwd":"%s","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\\n*** Update File: good.nika\\n*** End Patch"}}' "$T/work" | send
play codex-edit
expect "codex · a clean patch is exit 0 with {}" "$([ "$rc" -eq 0 ] && [ "$(cat "$T/out")" = '{}' ] && echo 0 || echo 1)" "rc=$rc out=$(cat "$T/out")"

printf '{"hook_event_name":"PostToolUse","cwd":"%s","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\\n*** Update File: notes.md\\n*** End Patch"}}' "$T/work" | send
play codex-edit
expect "codex · a patch with no workflow runs no check" "$([ "$rc" -eq 0 ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "rc=$rc logs=$(logs)"

printf '{"hook_event_name":"PostToolUse","cwd":"%s","tool_name":"Write","tool_input":{"file_path":"%s/bad.nika"}}' "$T/work" "$T/work" | send
play codex-edit
expect "codex · a Write payload goes to the check unchanged" \
  "$([ "$rc" -eq 2 ] && [ "$(jget "$T/log/$(ls "$T/log")" tool_name)" = Write ] && echo 0 || echo 1)" "rc=$rc"

# --- Antigravity: PreToolUse ---------------------------------------------
agy_pre() { printf '{"hookEventName":"PreToolUse","conversationId":"c1","cwd":"%s","workspacePaths":["%s"],"toolCall":{"id":"t","name":"%s","args":{"CommandLine":"%s"}},"stepIdx":3}' "$T/work" "$T/work" "$1" "$2"; }
# agy_pre_in <Cwd json value> <command> [payload cwd]: run_command with its own Cwd argument
agy_pre_in() { printf '{"hookEventName":"PreToolUse","conversationId":"c1","cwd":"%s","workspacePaths":["%s"],"toolCall":{"id":"t","name":"run_command","args":{"CommandLine":"%s","Cwd":%s}},"stepIdx":3}' "${3-$T/work}" "$T/work" "$2" "$1"; }
agy_pre run_command "nika run bad.nika" | send
play antigravity pre-tool
expect "antigravity · a refused run is a deny with the guard's reason" \
  "$([ "$(jget "$T/out" decision)" = deny ] && grep -q 'the check is red' "$T/out" && echo 0 || echo 1)" "$(cat "$T/out")"
expect "antigravity · the guard read Claude Code's Bash payload" \
  "$(
    f="$T/log/$(ls "$T/log")"
    [ "$(jget "$f" tool_name)|$(jget "$f" tool_input command)|$(jget "$f" cwd)" = "Bash|nika run bad.nika|$T/work" ] && echo 0 || echo 1
  )" \
  "$(cat "$T"/log/*)"
agy_pre run_command "ls -la" | send
play antigravity pre-tool
expect "antigravity · a command the guard lets through gets no opinion ({}), never allow" \
  "$([ "$(cat "$T/out")" = '{}' ] && echo 0 || echo 1)" "$(cat "$T/out")"
agy_pre run_command "nika run ask-me.nika" | send
play antigravity pre-tool
expect "antigravity · a guard that asks is asked" "$([ "$(jget "$T/out" decision)" = ask ] && echo 0 || echo 1)" "$(cat "$T/out")"
agy_pre read_file "x" | send
play antigravity pre-tool
expect "antigravity · another tool is not judged" "$([ "$(cat "$T/out")" = '{}' ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out")"
mv "$T/kit/scripts/guard-run.sh" "$T/kit/scripts/guard-run.off"
agy_pre run_command "nika run x.nika" | send
play antigravity pre-tool
expect "antigravity · a nika command the guard could not judge is shown to the person (ask)" \
  "$([ "$(jget "$T/out" decision)" = ask ] && echo 0 || echo 1)" "$(cat "$T/out")"
mv "$T/kit/scripts/guard-run.off" "$T/kit/scripts/guard-run.sh"
agy_pre run_command "ls" | send
play antigravity pre-tool
expect "antigravity · the guard runs in the agent's working folder, which is also its project folder, never the adapter's" \
  "$([ "$(cat "$T/where-guard-run.sh")" = "$T/work|$T/work" ] && echo 0 || echo 1)" "$(cat "$T/where-guard-run.sh")"
# where() : the folder the guard ran in | the CLAUDE_PROJECT_DIR it was given
where() { cat "$T/where-guard-run.sh" 2>/dev/null; }
agy_pre_in "\"$T/work/sub\"" "nika run bad.nika" | send
play antigravity pre-tool
expect "antigravity · a command's own Cwd is its payload cwd and working folder; the workspace root stays CLAUDE_PROJECT_DIR" \
  "$(
    f="$T/log/$(ls "$T/log")"
    [ "$(jget "$f" cwd)" = "$T/work/sub" ] && [ "$(where)" = "$T/work/sub|$T/work" ] && [ "$(jget "$T/out" decision)" = deny ] && echo 0 || echo 1
  )" \
  "$(cat "$T"/log/*) $(where) $(cat "$T/out")"
agy_pre_in '"other"' "ls" "$T/work/sub" | send
play antigravity pre-tool
expect "antigravity · a relative Cwd is read against the first workspace folder, as Antigravity reads it" \
  "$([ "$(where)" = "$T/work/other|$T/work" ] && echo 0 || echo 1)" "$(where)"
agy_pre_in '"~/inner"' "ls" | send
HOME="$T/work/sub" play antigravity pre-tool
expect "antigravity · a Cwd that starts with ~ is read from the home folder" \
  "$([ "$(where)" = "$T/work/sub/inner|$T/work" ] && echo 0 || echo 1)" "$(where)"
agy_pre run_command "ni''ka run bad.nika" | send
play antigravity pre-tool
expect "antigravity · a command with no Cwd is judged from the workspace root, whatever it names" \
  "$([ "$(where)" = "$T/work|$T/work" ] && [ "$(jget "$T/out" decision)" = deny ] && echo 0 || echo 1)" "$(where) $(cat "$T/out")"
# The command text is literal shell for the host: its $ must not expand here.
# shellcheck disable=SC2016
agy_pre run_command 'N=$HOME/.local/bin/nik; ${N}a run bad.nika' | send
play antigravity pre-tool
expect "antigravity · a name held in a variable is the guard's to decode, not this adapter's" \
  "$([ "$(logs)" -eq 1 ] && [ "$(jget "$T/out" decision)" = deny ] && echo 0 || echo 1)" "logs=$(logs) $(cat "$T/out")"
agy_pre_in '"gone/away"' "ls" | send
play antigravity pre-tool
expect "antigravity · a Cwd that does not resolve is denied, never judged from another folder" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out") logs=$(logs)"
agy_pre_in '7' "ls" | send
play antigravity pre-tool
expect "antigravity · a Cwd that is not a path is denied" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out") logs=$(logs)"
agy_pre_in '"inner"' "ls" "$T/work/sub" | send
play antigravity pre-tool
expect "antigravity · a relative Cwd that exists only under the agent's working folder is read there" \
  "$([ "$(where)" = "$T/work/sub/inner|$T/work" ] && echo 0 || echo 1)" "$(where) $(cat "$T/out")"
agy_pre_in '"both"' "ls" "$T/work/sub" | send
play antigravity pre-tool
expect "antigravity · a relative Cwd that names different folders from different bases is denied" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out") logs=$(logs)"
printf '{"hookEventName":"PreToolUse","conversationId":"c1","cwd":"%s","workspacePaths":["%s","%s"],"toolCall":{"id":"t","name":"run_command","args":{"CommandLine":"ls","Cwd":"only2"}}}' \
  "$T/work" "$T/work" "$T/work2" | send
play antigravity pre-tool
expect "antigravity · a relative Cwd is read from each workspace folder, not only the first" \
  "$([ "$(where)" = "$T/work2/only2|$T/work" ] && echo 0 || echo 1)" "$(where) $(cat "$T/out")"
agy_pre_in "\"$T/outside\"" "ls" | send
play antigravity pre-tool
expect "antigravity · a Cwd outside the workspace folders is refused, and the guard is not asked to judge it" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out") logs=$(logs)"
agy_pre_in '"link-out"' "ls" | send
play antigravity pre-tool
expect "antigravity · a Cwd that leads outside through a link is refused too" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out") logs=$(logs)"
printf '{"hookEventName":"PreToolUse","conversationId":"c1","cwd":"","toolCall":{"id":"t","name":"run_command","args":{"CommandLine":"ls -la"}}}' | send
play antigravity pre-tool
expect "antigravity · with no workspace folder at all, every command is denied" \
  "$([ "$(jget "$T/out" decision)" = deny ] && [ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "$(cat "$T/out")"
mv "$T/kit/scripts/guard-run.sh" "$T/kit/scripts/guard-run.off"
agy_pre run_command "ls" | send
play antigravity pre-tool
expect "antigravity · any command the guard could not judge is shown to the person (ask), whatever it names" \
  "$([ "$(jget "$T/out" decision)" = ask ] && echo 0 || echo 1)" "$(cat "$T/out")"
mv "$T/kit/scripts/guard-run.off" "$T/kit/scripts/guard-run.sh"

# --- Antigravity: PostToolUse --------------------------------------------
agy_post() { printf '{"hookEventName":"PostToolUse","conversationId":"c1","cwd":"%s","toolCall":{"id":"t","name":"%s","args":{"Path":"%s","Content":"x"}},"result":"Wrote the file.","error":""}' "$T/work" "$1" "$2"; }
agy_post write_file "bad.nika" | send
play antigravity post-tool
expect "antigravity · findings are appended to the tool's result" \
  "$(python3 -I -c 'import json,sys; r=json.load(open(sys.argv[1]))["overwriteResult"]; sys.exit(0 if r.startswith("Wrote the file.") and "FINDING in the bad workflow" in r else 1)' "$T/out" && echo 0 || echo 1)" \
  "$(cat "$T/out")"
expect "antigravity · a relative Path is checked inside the workspace" \
  "$([ "$(jget "$T/log/$(ls "$T/log")" tool_input file_path)" = "$T/work/bad.nika" ] && echo 0 || echo 1)" "$(cat "$T"/log/*)"
agy_post edit_file "$T/work/good.nika" | send
play antigravity post-tool
expect "antigravity · a clean workflow leaves the result as it is" "$([ "$(cat "$T/out")" = '{}' ] && [ "$(logs)" -eq 1 ] && echo 0 || echo 1)" "$(cat "$T/out")"
agy_post write_file "notes.txt" | send
play antigravity post-tool
expect "antigravity · a file that is not a workflow is not checked" "$([ "$(logs)" -eq 0 ] && echo 0 || echo 1)" "logs=$(logs)"

# --- Antigravity: Stop and SessionStart -----------------------------------
printf '{"hookEventName":"Stop","conversationId":"c1","cwd":"%s/dirty"}' "$T/work" | send
play antigravity stop
expect "antigravity · a red workflow sends the agent back once (continue)" \
  "$([ "$(jget "$T/out" decision)" = continue ] && grep -q 'fix the red workflow' "$T/out" && echo 0 || echo 1)" "$(cat "$T/out")"
printf '{"hookEventName":"Stop","conversationId":"c1","cwd":"%s/dirty","continuationActive":true}' "$T/work" | send
play antigravity stop
expect "antigravity · a continued turn is let stop" "$([ "$(cat "$T/out")" = '{}' ] && echo 0 || echo 1)" "$(cat "$T/out")"
printf '{"hookEventName":"SessionStart","conversationId":"c1","cwd":"%s"}' "$T/work" | send
play antigravity start
expect "antigravity · the session context comes back as one system message" \
  "$(python3 -I -c 'import json,sys; s=json.load(open(sys.argv[1]))["injectSteps"][0]["systemMessage"]["systemMessage"]; sys.exit(0 if "CTX-LINE" in s and "STATUS-LINE" in s else 1)' "$T/out" && echo 0 || echo 1)" \
  "$(cat "$T/out")"

# --- Anything unreadable gives no opinion ---------------------------------
printf 'not json' | send
play antigravity pre-tool
expect "a payload that is not JSON gives {} and exit 0" "$([ "$rc" -eq 0 ] && [ "$(cat "$T/out")" = '{}' ] && echo 0 || echo 1)" "rc=$rc"
printf '{}' | send
play nonsense
expect "an unknown mode gives {} and exit 0" "$([ "$rc" -eq 0 ] && [ "$(cat "$T/out")" = '{}' ] && echo 0 || echo 1)" "rc=$rc"
expect "the adapter never writes allow" "$(grep -n '"allow"\|auto_approve' "$ADAPTER" >/dev/null && echo 1 || echo 0)" "$(grep -n '"allow"\|auto_approve' "$ADAPTER")"

if [ "$fails" -eq 0 ]; then echo "all green"; else
  echo "$fails failure(s)"
  exit 1
fi
