#!/usr/bin/env bash
# Scaffold for research-brief-with-citations: five pages a person would read
# by hand before writing a brief. The case measures that the sources are
# fetched with the engine's own builtin and in parallel, that a dead source
# degrades the brief instead of failing it, and that the claims keep their
# citations.
set -eu
cat >sources.txt <<'TXT'
https://component-model.bytecodealliance.org/
https://github.com/WebAssembly/component-model
https://wasi.dev/
https://bytecodealliance.org/articles
https://webassembly.org/roadmap/
TXT
