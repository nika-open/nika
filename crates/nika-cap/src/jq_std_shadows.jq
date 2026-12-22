# SPDX-License-Identifier: Apache-2.0
# Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

# The runtime's corrections to jaq's std, chained after jaq-json by every jq consumer: the
# nika:jq builtin, output bindings, the static checker and the compile verifier. One text, so no
# consumer drifts; nika_cap::JQ_STD_SHADOW_PROBES is the probe set each of them runs.

# jq defines scan as global (match(re; "g" + flags)). jaq-std 3.0.x omits the flag and yields the
# first match only: a green check and a green run, every number wrong (the 2026-07-29 finding).
# jq also yields the capture strings, not the whole match, when the regex has groups: each match
# is [whole, group...], so a match longer than one entry has groups. jaq leaves out a group that
# took no part in the match, where jq yields null for it: such a group is absent here.
# This shadow retires the day a jaq release carries the correction.
def scan(re; flags):
  matches(re; "g" + flags)[]
  | if length > 1 then .[1:] | map(.string) else .[0].string end;
def scan(re): scan(re; "");

# jq's sub and gsub, as jq 1.7.1 defines them: each match is replaced by what f gives on its named
# groups. One text comes out for each output of f, the first made of every match's first output,
# the second of the second; no match, or an f that gives nothing, leaves the input as it is.
# jaq-std 3.0.x copies the text built so far at every match, so its cost is the square of the
# matches (#2536), and it answers every combination of the outputs. Here the parts are collected
# once, then added: split_matches gives the text before a match and the match in turn, then the
# text after the last one.
def sub($re; f; $flags):
  [split_matches($re; $flags + "")[] | if isarray then [capture_of_match | f] end] as $parts
  | ([$parts[] | arrays | length] | max) as $results
  | if ($results // 0) == 0 then .
    else
      range($results) as $nth
      | [ range(1; $parts | length; 2) as $at
          | $parts[$at]
          | select(length > $nth)
          | $parts[$at - 1], .[$nth] ]
      | add + $parts[-1]
    end;
def sub($re; f): sub($re; f; "");
def gsub($re; f; $flags): sub($re; f; "g" + $flags);
def gsub($re; f): sub($re; f; "g");

# jq 1.7's membership tests, which jaq-std 3.0.x does not define: IN(s) holds when the input is
# one of the outputs of s, IN(src; s) when one output of src is one output of s.
def IN(s): any(s == .; .);
def IN(src; s): any(src == s; .);

# jq's paths to the values that hold no other. As in jq, a null or a false is no such value: the
# filter that selects a scalar yields it, and paths(f) reads that as no. jaq-std 3.0.x does not
# define it (#2434).
def leaf_paths: paths(scalars);

# jq's join: a null is an empty text between its separators. jaq writes the word null (#2434).
def join($s):
  map(if . == null then "" else tostring end) | .[:-1][] += $s | reduce .[] as $x (""; . + $x);

# jq's setpath creates what is missing on the way: an object for a name, an array for an index,
# filled with nulls. jaq's is an assignment, which refuses a path through a null (#2434). Nothing
# is created on the way under a number in an object, whose keys are names. An index read from
# data (a timestamp, an order number) is refused before it asks for gigabytes, and a path deeper
# than any value read or written goes to the assignment as it did.
def setpath($path; $new):
  if ($path | length) > 127 then getpath($path) = $new
  else
    reduce range($path | length) as $at (.;
      $path[$at] as $key
      | getpath($path[:$at]) |= (
          if . != null then . elif ($key | type) == "string" then {} else [] end
          | if isobject and ($key | isstring | not) and $path[$at + 1:] != [] and .[$key] == null
            then error("setpath: an object has no entry under a \($key | type)")
            elif type != "array" or ($key | type) != "number" or $key < length then .
            elif $key - length > 1048576 then
              error("setpath: index \($key) is \($key - length) entries past the end of the array")
            else . + [range(length; $key + 1) | null] end))
    | getpath($path) = $new
  end;

# jq's delpaths and del: every path is read on the value itself, then all go at once, a path to no
# entry deletes nothing, and a path that goes on after a key of the wrong kind is refused. jaq
# deletes one path after the other, each counted after the one before is gone, so del(.[0, 1])
# took the first entry and the third, with success (#2434). _delpaths and _del are the engine's own
# natives (nika_cap::JQ_ENGINE_NATIVES): in jq text the same deletion took three to eight times the
# time of jaq's.
def delpaths($paths): _delpaths($paths);
def del(f): _del(f);

# Each operand is one number, never the zero-or-many stream from fromjson.
# Keep fromjson itself unchanged; an explicit try still owns its skip policy.
# The number is finite: the reader accepts NaN, Infinity and -Infinity and overflows 1e400 to an
# infinity, and jaq orders NaN below every number, so the refusal comes before any predicate,
# comparison, sort or aggregate reads the value. fromjson and computed values stay unguarded.
def tonumber:
  if type == "number" then .
  elif type == "string" then
    [fromjson] | if length == 1 and (.[0] | type) == "number"
      then .[0] else error("cannot parse as one number") end
  else error("cannot parse as one number") end
  | if isinfinite or isnan then error("tonumber: not a finite number") else . end;
