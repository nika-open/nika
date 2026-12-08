#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Move the engine from AGPL-3.0-or-later to Apache-2.0.

    python3 -P scripts/relicense/relicense.py              apply to this checkout
    python3 -P scripts/relicense/relicense.py --dry-run    print the plan, write nothing
    python3 -P scripts/relicense/relicense.py --root DIR   another tree (a checkout or
                                                           an unpacked `git archive`)

It changes only:

  a. the SPDX header of every file (its first five lines), keeping the rest
     of the expression: `AGPL-3.0-or-later AND MIT` becomes `Apache-2.0 AND MIT`;
  b. LICENSE, replaced by the Apache License 2.0 text stored beside this
     script, whose sha256 is checked first;
  c. the `license` value of every Cargo.toml that names AGPL-3.0-or-later
     (a crate with `license.workspace = true` inherits the root's), of every
     package.json, and of the root entry of every package-lock.json;
  d. the exact strings of TABLE, the whole lines DIGEST_ROWS finds by their
     sha256, and the line rules of LINE_RULES: licence statements in
     documents and metadata, the container labels, and the checks that read
     the licence back.

It plans every change before writing any. It writes nothing and exits 1 when
an expected string is missing (the tree moved: update the table), or when a
mention of the AGPL is left that no rule changes and KEPT does not list. On a
tree it already relicensed it changes nothing and exits 0.

Paths are relative to the root. In a git checkout the files are the tracked
ones; elsewhere every file except .git/, target/ and node_modules/.

Exit codes: 0 done or nothing to do · 1 drift, nothing written · 2 usage.
"""
from __future__ import annotations

import argparse
import fnmatch
import hashlib
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11: the Cargo.toml read-back is skipped
    tomllib = None

OLD = "AGPL-3.0-or-later"
NEW = "Apache-2.0"
HERE = Path(__file__).resolve().parent
LICENSE_TEXT = HERE / "LICENSE-2.0.txt"
# https://www.apache.org/licenses/LICENSE-2.0.txt, 11,358 bytes.
LICENSE_SHA256 = "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30"
HEADER_LINES = 5
TOKEN = re.compile(r"(?<![\w.+-])AGPL-3\.0-or-later(?![\w.+-])")
SPDX = re.compile(
    r"^(?P<lead>\s*(?://|#|<!--|/\*|\*|--|;)\s*SPDX-License-Identifier:\s*)"
    r"(?P<expr>.*?)(?P<tail>\s*(?:-->|\*/)?\s*)$"
)
CARGO_LICENSE = re.compile(r'^(?P<lead>\s*license\s*=\s*)"AGPL-3\.0-or-later"(?P<tail>\s*(?:#.*)?)$')
JSON_LICENSE = '"license": "AGPL-3.0-or-later"'
MENTION = re.compile(r"\bagpl|\baffero", re.IGNORECASE)

# Never changed and never scanned.
EXCLUDED = (
    "estate.yaml",  # written by release prep and two bots, never by a pull request
    "scripts/relicense/*",  # this script and its copy of the licence text
    # The bundled knowledge releases and the fixtures of their format declare
    # the licence of their own data, pinned by sha256 in each manifest.
    "crates/nika-onboard-knowledge/assets/*",
    "crates/nika-onboard-knowledge/tests/knowledge-r1/*",
    "crates/nika-onboard-knowledge/tests/knowledge-r2/*",
)


@dataclass(frozen=True)
class Kept:
    glob: str
    needle: str | None  # None: every mention in the file
    reason: str


KNOWLEDGE = "the licence the knowledge-release format declares for its data"
RECORD = "a dated record"
KEPT = (
    Kept("crates/nika-onboard-knowledge/src/admission/profile.rs",
         'const LICENCES: [&str; 2] = ["AGPL-3.0-or-later", "Apache-2.0"];', KNOWLEDGE),
    Kept("crates/nika-onboard-knowledge/src/bundled.rs", '"LICENSES/AGPL-3.0-or-later.txt",', KNOWLEDGE),
    Kept("crates/nika-onboard-knowledge/src/fixture.rs", 'pub const LICENCE: &str = "AGPL-3.0-or-later";', KNOWLEDGE),
    Kept("crates/nika-onboard-knowledge/src/fixture.rs",
         'pub const LICENCE_FILE: &str = "LICENSES/AGPL-3.0-or-later.txt";', KNOWLEDGE),
    Kept("crates/nika-compile-seats/src/foundry/release/PROFILE-R2.json", None, KNOWLEDGE),
    Kept("crates/nika-compile-seats/src/foundry/entry/tests.rs",
         '"licence": "AGPL-3.0-or-later", "ownership": "project", "upstream": ""}', KNOWLEDGE),
    Kept("crates/nika-compile-seats/src/foundry/entry/tests.rs",
         "src:engine (Nika engine examples; licence AGPL-3.0-or-later; project; upstream none)", KNOWLEDGE),
    Kept("docs/adr/*", None, RECORD),
    Kept("docs/plans/*", None, RECORD),
    Kept("docs/architecture/BLUEPRINT_2036.md", None, RECORD),
    Kept("CHANGELOG.md", None, RECORD),
    Kept("changelog.d/*", None, RECORD),
)


@dataclass(frozen=True)
class Row:
    path: str
    old: str
    new: str
    count: int = 1


@dataclass(frozen=True)
class DigestRow:
    """Whole lines found by the sha256 of their text, so this file does not
    have to quote what it removes. `new` empty removes them."""

    path: str
    lines: int
    sha256: str
    new: str


TABLE = (
    # Documents.
    Row("README.md",
        '<img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg" alt="AGPL-3.0-or-later">',
        '<img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="Apache-2.0">'),
    Row("README.md",
        "local-first and fully open source (AGPL-3.0).",
        "local-first and fully open source (Apache-2.0)."),
    Row("README.md",
        "maintained. The engine is\n"
        "[AGPL-3.0-or-later](LICENSE); the specification and the TypeScript SDK are\n"
        "Apache-2.0.\n",
        "maintained. The engine is\n"
        "[Apache-2.0](LICENSE), like the specification and the TypeScript SDK.\n"),
    Row("llms.txt", "(`nika`, AGPL-3.0-or-later)", "(`nika`, Apache-2.0)"),
    Row("CONTRIBUTING.md",
        "you have the right to submit the change under AGPL-3.0-or-later.",
        "you have the right to submit the change under Apache-2.0."),
    Row("CLA.md",
        "later without hunting down every past contributor. The engine ships under\n"
        "AGPL-3.0-or-later today, and a review point can move it. Under the DCO alone\n"
        "that move needs the individual consent of every copyright holder; under this\n"
        "agreement it needs none.\n",
        "later without hunting down every past contributor. The engine ships under\n"
        "Apache-2.0, and a release published before that move keeps the licence it\n"
        "shipped with. Under the DCO alone a later change of licence can need the\n"
        "individual consent of every copyright holder; under this agreement it needs\n"
        "none.\n"),
    Row("docs/MANIFESTO.md", "Rust. AGPL. Paris. SuperNovae.", "Rust. Apache-2.0. Paris. SuperNovae."),
    Row("docs/architecture/VISION_2040_intelligence-layer.md",
        "invoke · agent`), AGPL, local-first, multi-provider",
        "invoke · agent`), Apache-2.0, local-first, multi-provider"),
    Row("docs/architecture/VISION_2040_intelligence-layer.md",
        "provenance. Single binary. AGPL. Local.",
        "provenance. Single binary. Apache-2.0. Local."),
    Row("docs/architecture/VISION_2040_intelligence-layer.md",
        "| single AGPL binary, multi-provider, portable RDF dumps |",
        "| single Apache-2.0 binary, multi-provider, portable RDF dumps |"),
    Row("docs/crate-specs/nika-catalog-codegen.md",
        "// crates/nika-catalog/build.rs (post-extraction)\n// SPDX-License-Identifier: AGPL-3.0-or-later\n",
        "// crates/nika-catalog/build.rs (post-extraction)\n// SPDX-License-Identifier: Apache-2.0\n"),
    Row("crates/nika-check-wasm/README.md",
        "[AGPL-3.0-or-later](https://www.gnu.org/licenses/agpl-3.0.html) — the\n"
        "engine's license; compiling to wasm changes nothing. Using it in your\n"
        "application makes the AGPL's terms apply to the combined work, including\n"
        "the network-use provision (section 13). Every published byte is built\n",
        "[Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) — the engine's\n"
        "license; compiling to wasm changes nothing. Every published byte is built\n"),
    Row("crates/nika-extract/src/zones.rs",
        "//! from scratch · AGPL-3.0), which tops",
        "//! from scratch · Apache-2.0), which tops"),
    Row(".agents/plugins/nika/README.md",
        "· Site: <https://nika.sh> · Engine (AGPL-3.0-or-later):",
        "· Site: <https://nika.sh> · Engine (Apache-2.0):"),
    Row("scripts/estate_rules.py",
        "the code — SPDX AGPL-3.0-or-later headers ·",
        "the code — SPDX Apache-2.0 headers ·"),
    # Metadata, plugin manifests and the container image labels.
    Row("CITATION.cff", "\nlicense: AGPL-3.0-or-later\n", "\nlicense: Apache-2.0\n"),
    Row(".github/FUNDING.yml",
        "# Nika is AGPL-3.0-or-later, crafted in the open by SuperNovae Studio.",
        "# Nika is Apache-2.0, crafted in the open by SuperNovae Studio."),
    Row("security-insights.yml",
        "comment: Reference engine (Rust · AGPL-3.0-or-later).",
        "comment: Reference engine (Rust · Apache-2.0)."),
    Row("security-insights.yml", "    expression: AGPL-3.0-or-later\n", "    expression: Apache-2.0\n"),
    Row("flake.nix", "license = nixpkgs.lib.licenses.agpl3Plus;", "license = nixpkgs.lib.licenses.asl20;"),
    Row(".agents/plugins/nika/plugin.json", '"license": "AGPL-3.0-or-later",', '"license": "Apache-2.0",'),
    Row(".agents/plugins/nika/.claude-plugin/plugin.json",
        '"license": "AGPL-3.0-or-later",', '"license": "Apache-2.0",'),
    Row(".agents/plugins/nika/.codex-plugin/plugin.json",
        '"license": "AGPL-3.0-or-later",', '"license": "Apache-2.0",'),
    Row(".agents/plugins/nika/.cursor-plugin/plugin.json",
        '"license": "AGPL-3.0-or-later",', '"license": "Apache-2.0",'),
    Row("Dockerfile",
        'org.opencontainers.image.licenses="AGPL-3.0-or-later"',
        'org.opencontainers.image.licenses="Apache-2.0"'),
    Row(".github/workflows/release.yml",
        "org.opencontainers.image.licenses=AGPL-3.0-or-later\n",
        "org.opencontainers.image.licenses=Apache-2.0\n"),
    # The release barrier reads the image label back: it changes with the label.
    Row("scripts/release/oci-coordinate-immutable.sh",
        '."org.opencontainers.image.licenses" == "AGPL-3.0-or-later"',
        '."org.opencontainers.image.licenses" == "Apache-2.0"'),
    Row("scripts/release/tests/publication-barrier.test.sh",
        '"org.opencontainers.image.licenses":"AGPL-3.0-or-later"}',
        '"org.opencontainers.image.licenses":"Apache-2.0"}'),
    Row("scripts/release/tests/test-oci-index.py",
        '"org.opencontainers.image.licenses": "AGPL-3.0-or-later"}',
        '"org.opencontainers.image.licenses": "Apache-2.0"}'),
    # The checks that read the licence: hygiene vector 10 reads LICENSE, and
    # cargo-deny no longer needs to allow a licence no dependency uses.
    Row("scripts/hygiene/check-license.sh",
        "# Vector 10: LICENSE file present and is AGPL-3.0-or-later.\n",
        "# Vector 10: LICENSE file present and is Apache-2.0.\n"),
    Row("scripts/hygiene/check-license.sh",
        "grep -qi 'AFFERO' < <(head -1 LICENSE) || {\n"
        '  echo "RED: LICENSE is not AGPL (first line: $(head -1 LICENSE))"\n'
        "  exit 2\n"
        "}\n"
        'echo "OK (AGPL-3.0-or-later confirmed)"\n',
        "# The Apache text opens with a blank line, then its title and its version.\n"
        'head_lines="$(head -3 LICENSE)"\n'
        "if ! grep -q 'Apache License' <<<\"$head_lines\""
        " || ! grep -q 'Version 2.0, January 2004' <<<\"$head_lines\"; then\n"
        '  echo "RED: LICENSE is not Apache-2.0 (first lines: $(tr -s \' \\n\' \' \' <<<"$head_lines"))"\n'
        "  exit 2\n"
        "fi\n"
        'echo "OK (Apache-2.0 confirmed)"\n'),
    Row("scripts/hygiene/check-all.sh",
        'run_check "10 license-agpl          " "check-license.sh"',
        'run_check "10 license-apache        " "check-license.sh"'),
    Row("scripts/hygiene/README.md",
        "| LICENSE file present + AGPL-3.0-or-later (renamed from",
        "| LICENSE file present + Apache-2.0 (renamed from"),
    Row("scripts/hygiene/README.md",
        "licenses (SPDX/AGPL-compat allowlist)",
        "licenses (SPDX allowlist compatible with Apache-2.0)"),
    Row("scripts/hygiene/check-cargo-deny.sh",
        "— SPDX allowlist (AGPL-compatible only, deny.toml [licenses])",
        "— SPDX allowlist (compatible with Apache-2.0, deny.toml [licenses])"),
    Row("deny.toml", 'allow = [\n  "AGPL-3.0-or-later",\n', "allow = [\n"),
)

# Licence statements the move takes out entirely or rewrites as a whole.
DIGEST_ROWS = (
    DigestRow("DIAMOND.md", 3, "2d54afa06cacb4864c43fdcb9b95b2de63195fea50bf49d71d57c7a6de5d2007",
              "Apache-2.0 — see [`LICENSE`](LICENSE).\n"),
    DigestRow("ROADMAP.md", 1, "776c61447c65f79c231b990bf1b50cd3e083c69128495716d566504ccb1a1db1", ""),
    DigestRow("ROADMAP.md", 1, "b72e6e281f47989fa1ed7da7e569620dd5e4fc63d875e632c8ddd2c3b0dd2ba2", ""),
    DigestRow("ROADMAP.md", 4, "e1f0021cbea38f6a1344a402b543650c8eb9dd78a336fe17857840ea423fd05d",
              "Nika is open source under Apache-2.0. **Benevolent dictator model**: Thibaut\n"
              "Melen (SuperNovae Studio) is the final arbiter on architecture, scope, and\n"
              "release. Community contributes via pull request.\n"),
    DigestRow("SECURITY.md", 1, "86d4bd209385a49edc10e394dfdbb2ed5202fc480636fdf4685fa55e79e07ccd", ""),
)


@dataclass(frozen=True)
class LineRule:
    glob: str
    line: re.Pattern[str]
    old: str
    new: str


LINE_RULES = (
    # The licence row of each crate spec's metadata table.
    LineRule("docs/crate-specs/*.md",
             re.compile(r"^\| (?:License|Crate version|Version / edition / license) \|"), OLD, NEW),
    # The signature line some crate specs end with.
    LineRule("docs/crate-specs/*.md",
             re.compile(r"^🦋 Nika — workflow engine for AI, AGPL, SuperNovae Studio\.$"), "AGPL", NEW),
    # The licence footer of a crate README.
    LineRule("crates/*/README.md", re.compile(r"^AGPL-3\.0-or-later(?: ·|\.) "), OLD, NEW),
)


@dataclass
class Plan:
    root: Path
    texts: dict[str, str | None] = field(default_factory=dict)
    changed: dict[str, str] = field(default_factory=dict)
    log: list[str] = field(default_factory=list)
    drift: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)

    def text(self, rel: str) -> str | None:
        if rel in self.changed:
            return self.changed[rel]
        if rel not in self.texts:
            self.texts[rel] = read_text(self.root / rel)
        return self.texts[rel]

    def set(self, rel: str, text: str) -> None:
        self.changed[rel] = text

    def count(self, key: str, n: int = 1) -> None:
        self.counts[key] = self.counts.get(key, 0) + n


def read_text(path: Path) -> str | None:
    if path.is_symlink() or not path.is_file():
        return None
    data = path.read_bytes()
    if b"\0" in data[:8192]:
        return None
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def excluded(rel: str) -> bool:
    return any(fnmatch.fnmatchcase(rel, glob) for glob in EXCLUDED)


def kept(rel: str, line: str) -> Kept | None:
    for entry in KEPT:
        if fnmatch.fnmatchcase(rel, entry.glob) and (entry.needle is None or entry.needle in line):
            return entry
    return None


def list_files(root: Path) -> list[str]:
    if (root / ".git").exists():
        out = subprocess.run(["git", "-C", str(root), "ls-files", "-z"],
                             capture_output=True, check=True).stdout
        return sorted(os.fsdecode(p) for p in out.split(b"\0") if p)
    files = []
    for base, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in {".git", "target", "node_modules"})
        files.extend(os.path.relpath(os.path.join(base, name), root) for name in names)
    return sorted(files)


def first_line(text: str) -> str:
    return text.strip("\n").split("\n", 1)[0]


def describe(old: str, new: str) -> str:
    """The lines a row changes, without the context lines it keeps."""
    left, right = old.split("\n"), new.split("\n")
    while left and right and left[0] == right[0]:
        left.pop(0)
        right.pop(0)
    while left and right and left[-1] == right[-1]:
        left.pop()
        right.pop()
    before = " / ".join(line for line in left if line)
    after = " / ".join(line for line in right if line)
    return f"{before!r} -> {after!r}" if after else f"{before!r} -> (removed)"


def plan_license(plan: Plan) -> None:
    apache = LICENSE_TEXT.read_bytes()
    current = (plan.root / "LICENSE").read_bytes() if (plan.root / "LICENSE").is_file() else b""
    if current == apache:
        plan.log.append("b  LICENSE  already the Apache License 2.0 text")
    elif b"GNU AFFERO GENERAL PUBLIC LICENSE" in current[:200]:
        plan.set("LICENSE", apache.decode("ascii"))
        plan.count("b LICENSE replaced")
        plan.log.append("b  LICENSE  GNU AGPL v3 text -> Apache License 2.0 text")
    else:
        plan.drift.append("LICENSE: neither the GNU AGPL v3 text nor the Apache License 2.0 text")


def plan_spdx(plan: Plan, files: list[str]) -> None:
    for rel in files:
        text = plan.text(rel)
        if text is None or "SPDX-License-Identifier" not in text[:4096]:
            continue
        lines = text.split("\n")
        touched = False
        for i in range(min(HEADER_LINES, len(lines))):
            match = SPDX.match(lines[i])
            if not match or not TOKEN.search(match["expr"]):
                continue
            expr = TOKEN.sub(NEW, match["expr"])
            lines[i] = match["lead"] + expr + match["tail"]
            plan.log.append(f"a  {rel}:{i + 1}  {match['expr']} -> {expr}")
            plan.count("a SPDX headers")
            touched = True
        if touched:
            plan.set(rel, "\n".join(lines))
            plan.count("a files")


def plan_manifests(plan: Plan, files: list[str]) -> None:
    for rel in files:
        name = rel.rsplit("/", 1)[-1]
        text = plan.text(rel)
        if text is None or "node_modules/" in rel:
            continue
        if name == "Cargo.toml":
            lines = text.split("\n")
            hits = [i for i, line in enumerate(lines) if CARGO_LICENSE.match(line)]
            for i in hits:
                match = CARGO_LICENSE.match(lines[i])
                lines[i] = match["lead"] + f'"{NEW}"' + match["tail"]
                plan.log.append(f"c  {rel}:{i + 1}  license = \"{OLD}\" -> license = \"{NEW}\"")
                plan.count("c Cargo.toml license")
            if hits:
                plan.set(rel, "\n".join(lines))
        elif name in ("package.json", "package-lock.json"):
            try:
                data = json.loads(text)
            except json.JSONDecodeError as error:
                plan.drift.append(f"{rel}: not JSON ({error})")
                continue
            entry = data if name == "package.json" else data.get("packages", {}).get("", {})
            if entry.get("license") != OLD:
                continue
            if text.count(JSON_LICENSE) != 1:
                plan.drift.append(f"{rel}: expected one {JSON_LICENSE!r}, found {text.count(JSON_LICENSE)}")
                continue
            plan.set(rel, text.replace(JSON_LICENSE, f'"license": "{NEW}"'))
            where = "license" if name == "package.json" else 'packages[""].license'
            plan.log.append(f"c  {rel}  {where} {OLD} -> {NEW}")
            plan.count(f"c {name} license")


def plan_table(plan: Plan, files: list[str]) -> None:
    for row in TABLE:
        text = plan.text(row.path)
        if text is None:
            plan.drift.append(f"{row.path}: missing, or not a UTF-8 text file")
            continue
        found = text.count(row.old)
        if found == row.count:
            plan.set(row.path, text.replace(row.old, row.new))
            plan.log.append(f"d  {row.path}  {describe(row.old, row.new)}")
            plan.count("d table rows applied")
        elif found == 0 and row.new in text:
            plan.log.append(f"d  {row.path}  already: {describe(row.old, row.new)}")
            plan.count("d table rows already applied")
        else:
            plan.drift.append(f"{row.path}: the old text of {describe(row.old, row.new)}"
                              f" occurs {found} time(s), expected {row.count}")
    for row in DIGEST_ROWS:
        text = plan.text(row.path)
        if text is None:
            plan.drift.append(f"{row.path}: missing, or not a UTF-8 text file")
            continue
        lines = text.splitlines(keepends=True)
        starts = [i for i in range(len(lines) - row.lines + 1)
                  if hashlib.sha256("".join(lines[i:i + row.lines]).encode("utf-8")).hexdigest() == row.sha256]
        what = f"{row.lines} line(s) of sha256 {row.sha256[:12]}"
        after = repr(first_line(row.new)) if row.new else "(removed)"
        if len(starts) == 1:
            i = starts[0]
            plan.set(row.path, "".join(lines[:i]) + row.new + "".join(lines[i + row.lines:]))
            plan.log.append(f"d  {row.path}:{i + 1}  {what} -> {after}")
            plan.count("d table rows applied")
        elif not starts and (not row.new or row.new in text):
            plan.log.append(f"d  {row.path}  already: {what} -> {after}")
            plan.count("d table rows already applied")
        else:
            plan.drift.append(f"{row.path}: {what} found {len(starts)} time(s), expected 1")
    for rule in LINE_RULES:
        for rel in files:
            if not fnmatch.fnmatchcase(rel, rule.glob):
                continue
            text = plan.text(rel)
            if text is None or rule.old not in text:
                continue
            lines = text.split("\n")
            touched = False
            for i, line in enumerate(lines):
                if rule.line.search(line) and rule.old in line:
                    lines[i] = line.replace(rule.old, rule.new)
                    plan.log.append(f"d  {rel}:{i + 1}  {line.strip()!r} -> {lines[i].strip()!r}")
                    plan.count("d line-rule lines")
                    touched = True
            if touched:
                plan.set(rel, "\n".join(lines))


def check_manifests(plan: Plan, files: list[str]) -> None:
    """Read back what (c) and (d) wrote: valid JSON and TOML, the licence named."""
    for rel in plan.changed:
        if rel.endswith(".json"):
            try:
                json.loads(plan.changed[rel])
            except json.JSONDecodeError as error:
                plan.drift.append(f"{rel}: no longer JSON after the change ({error})")
    if tomllib is None:
        plan.log.append("c  Cargo.toml read-back skipped (tomllib needs Python 3.11)")
        return
    for rel in files:
        if rel.rsplit("/", 1)[-1] != "Cargo.toml" or plan.text(rel) is None:
            continue
        try:
            data = tomllib.loads(plan.text(rel))
        except tomllib.TOMLDecodeError as error:
            plan.drift.append(f"{rel}: not TOML ({error})")
            continue
        workspace = data.get("workspace", {}).get("package", {})
        if "license" in workspace and workspace["license"] != NEW:
            plan.drift.append(f"{rel}: [workspace.package] license is {workspace['license']!r}")
        package = data.get("package")
        if package is not None:
            licence = package.get("license")
            if licence != NEW and licence != {"workspace": True}:
                plan.drift.append(f"{rel}: [package] license is {licence!r}")


def scan_leftovers(plan: Plan, files: list[str]) -> dict[str, int]:
    kept_counts: dict[str, int] = {}
    for rel in files:
        text = plan.text(rel)
        if text is None or not MENTION.search(text):
            continue
        for i, line in enumerate(text.split("\n")):
            if not MENTION.search(line):
                continue
            entry = kept(rel, line)
            if entry is None:
                plan.drift.append(f"{rel}:{i + 1}: an AGPL mention no rule changes: {line.strip()[:140]!r}")
            else:
                key = f"{entry.reason} · {rel}"
                kept_counts[key] = kept_counts.get(key, 0) + 1
    return kept_counts


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--root", type=Path, default=HERE.parents[1], help="the tree to relicense")
    parser.add_argument("--dry-run", action="store_true", help="print the plan, write nothing")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    if not (root / "Cargo.toml").is_file():
        print(f"relicense: {root} has no Cargo.toml: not the engine tree", file=sys.stderr)
        return 2
    if hashlib.sha256(LICENSE_TEXT.read_bytes()).hexdigest() != LICENSE_SHA256:
        print(f"relicense: {LICENSE_TEXT} is not the Apache License 2.0 text (sha256)", file=sys.stderr)
        return 2

    files = [rel for rel in list_files(root) if not excluded(rel)]
    plan = Plan(root)
    plan_license(plan)
    plan_spdx(plan, files)
    plan_manifests(plan, files)
    plan_table(plan, files)
    check_manifests(plan, files)
    kept_counts = scan_leftovers(plan, files)

    for line in plan.log:
        print(line)
    for key, n in sorted(kept_counts.items()):
        print(f"kept  {n} line(s)  {key}")
    print("summary")
    print(f"  root               {root}")
    print(f"  files scanned      {len(files)} (excluded: {', '.join(EXCLUDED)})")
    for key in sorted(plan.counts):
        print(f"  {key:<30} {plan.counts[key]}")
    print(f"  files to write     {len(plan.changed)}")
    print(f"  kept mentions      {sum(kept_counts.values())} line(s) in {len(kept_counts)} file(s)")
    if plan.drift:
        print(f"DRIFT: {len(plan.drift)} problem(s); nothing written", file=sys.stderr)
        for problem in plan.drift:
            print(f"  {problem}", file=sys.stderr)
        return 1
    if args.dry_run:
        print("dry run: nothing written")
        return 0
    for rel, text in sorted(plan.changed.items()):
        with open(root / rel, "w", encoding="utf-8", newline="") as handle:
            handle.write(text)
    print(f"written: {len(plan.changed)} file(s)" if plan.changed else "nothing to change")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
