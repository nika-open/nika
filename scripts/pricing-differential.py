#!/usr/bin/env python3
# pricing-differential.py — two price catalogs, one verdict (NOBODY WINS).
#
# models.dev (our vendored snapshot) and LiteLLM (MIT · community-maintained)
# price the same models independently. Where both carry a row, they must
# agree; a disagreement is a FINDING with a name and a date, never a silent
# pick. This is oracle-differential applied to DATA (wave-1.5 ruling §3bis).
#
#   python3 scripts/pricing-differential.py [litellm.json]   # live fetch if absent
#   python3 scripts/pricing-differential.py --selftest       # prove the teeth
#
# Exit 0 · every comparable row agrees (or its skew is a named ledger row)
# Exit 2 · environment (fetch failed · file unreadable)
# Exit 4 · an unexplained skew — triage it: fix a catalog or name the row
#
# Scope is honest, never silent: only providers with an unambiguous
# LiteLLM mapping are compared; aggregators (openrouter · huggingface —
# route-dependent pricing) and nvidia (their NIM catalog is a different
# animal) are SKIPPED and the report says so. A model present in one
# catalog only is NOT a skew — catalogs cover different frontiers.
# LiteLLM files many rows under "<provider>/<model>" (gemini/, groq/,
# mistral/, xai/, deepseek/, moonshot/): those are read under the bare
# model name ours carries, never over a bare row of the same provider.
#
# The snapshot is judged as the engine prices it. A first-party USD
# admission tariff (inference-admission.toml) owns its route's rates and
# the codegen projects them onto the snapshot row of its exact model, or
# adds that row (catalog-codegen `project_pricing`). The same projection
# runs here first, so a tariff is compared at its owner and a snapshot
# figure the engine never reads cannot fail the door.
from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
OURS = ROOT / "crates/nika-catalog/data/model-pricing.toml"
ADMISSION = ROOT / "crates/nika-catalog/data/inference-admission.toml"
PROVIDERS = ROOT / "crates/nika-catalog/data/llm-providers.toml"
LITELLM_URL = (
    "https://raw.githubusercontent.com/BerriAI/litellm/main/"
    "model_prices_and_context_window.json"
)

# our engine provider id → LiteLLM's litellm_provider
PROVIDER_MAP = {
    "anthropic": "anthropic",
    "openai": "openai",
    "google": "gemini",
    # a tariff the snapshot lacks adds its row under the engine's own id
    "gemini": "gemini",
    "groq": "groq",
    "mistral": "mistral",
    "xai": "xai",
    "deepseek": "deepseek",
    "moonshot": "moonshot",
}
SKIPPED = ("openrouter", "huggingface", "nvidia")

# Relative tolerance for float dust; a real pricing skew is 1.5x-4x,
# never 0.5%.
TOL = 0.005

# (provider, pattern, field) → (ours, theirs, why) — tolerated skews.
# DIRECTIONAL like the oracle ledger: the row forgives exactly these two
# values; if either catalog moves, the row re-fails and gets re-triaged.
# Keep it EMPTY unless a skew has a name; a row here is a debt, not a
# dispensation.
_DEEPSEEK = (
    "read 2026-12-07 on DeepSeek's pricing page: it lists deepseek-flash "
    "and deepseek-v4-pro only, and both retired aliases were last seen "
    "served by deepseek-flash (2026-09-23), so ours carry Flash's peak "
    "rate (0.3/1.2), read from its admission tariff. LiteLLM's 0.28/0.42 "
    "is the pre-V4 list. Rows die when LiteLLM drops or reprices the "
    "aliases."
)
_IMAGE = (
    "read 2026-12-07 on Google's pricing page: Gemini 3.1 Flash Image and "
    "Gemini 3 Pro Image bill text and thinking output at $3 and $12 per "
    "million tokens and image output at $60 and $120. Our two preview rows "
    "carry the image rate, the one these models mostly bill; LiteLLM's is "
    "the text one. Rows die when LiteLLM prices image output."
)
_PROMO = (
    "read 2026-12-07 on Google's pricing page: Gemini 3.6 Flash and 3.8 "
    "Flash cost $0.75 input and $3.75 output per million tokens through "
    "2026-12-31, then $1.50 and $7.50 from 2027-01-01. Our admission "
    "tariffs carry the 2027 price, over-stating a call for those days "
    "rather than under-stating one after them. Rows die when LiteLLM "
    "moves to the 2027 price."
)
LEDGER: dict[tuple[str, str, str], tuple[float, float, str]] = {
    ("deepseek", "deepseek-reasoner", "input_per_million"): (0.3, 0.28, _DEEPSEEK),
    ("deepseek", "deepseek-reasoner", "output_per_million"): (1.2, 0.42, _DEEPSEEK),
    ("deepseek", "deepseek-chat", "input_per_million"): (0.3, 0.28, _DEEPSEEK),
    ("deepseek", "deepseek-chat", "output_per_million"): (1.2, 0.42, _DEEPSEEK),
    ("google", "gemini-3.1-flash-image-preview", "output_per_million"): (60.0, 3.0, _IMAGE),
    ("google", "gemini-3-pro-image-preview", "output_per_million"): (120.0, 12.0, _IMAGE),
    ("google", "gemini-3.6-flash", "input_per_million"): (1.5, 0.75, _PROMO),
    ("google", "gemini-3.6-flash", "output_per_million"): (7.5, 3.75, _PROMO),
    ("google", "gemini-3.8-flash", "input_per_million"): (1.5, 0.75, _PROMO),
    ("google", "gemini-3.8-flash", "output_per_million"): (7.5, 3.75, _PROMO),
}
# The LEDGER keys that forgave a skew in this run; the others are named
# as unused, so a row whose disagreement healed is seen and removed.
LEDGER_HITS: set[tuple[str, str, str]] = set()


def load_ours() -> list[dict]:
    return tomllib.load(open(OURS, "rb"))["rules"]


def load_admission() -> tuple[list[dict], dict[str, list[str]]]:
    """The admission tariffs, and each catalog provider's aliases."""
    with open(ADMISSION, "rb") as f:
        tariffs = tomllib.load(f)["tariffs"]
    with open(PROVIDERS, "rb") as f:
        providers = tomllib.load(f)["providers"]
    return tariffs, {p["id"]: p.get("aliases", []) for p in providers}


def project(
    ours: list[dict], tariffs: list[dict], aliases: dict[str, list[str]]
) -> tuple[list[dict], int]:
    """The rows the engine prices from, and how many a tariff set.

    Mirrors catalog-codegen `project_pricing`: a USD tariff its own
    provider bills replaces the rates of the row of its exact model under
    the provider's id or an alias, or adds a row first when none exists."""
    rows = [dict(r) for r in ours]
    owned = 0
    for t in tariffs:
        if t["currency"] != "USD" or t["provider"] != t["billing_provider"]:
            continue
        names = {t["provider"], *aliases.get(t["provider"], [])}
        rates = {
            "input_per_million": t["input_nano_per_token"] / 1000,
            "output_per_million": t["output_nano_per_token"] / 1000,
        }
        row = next(
            (r for r in rows
             if r["provider"] in names and r["model_pattern"] == t["model"]),
            None,
        )
        if row is None:
            rows.insert(0, {"provider": t["provider"], "model_pattern": t["model"], **rates})
        else:
            row.update(rates)
        owned += 1
    return rows, owned


def load_litellm(path: str | None):
    if path:
        return json.load(open(path))
    try:
        raw = subprocess.run(
            ["curl", "-sL", "--max-time", "60", LITELLM_URL],
            capture_output=True, check=True,
        ).stdout
        return json.loads(raw)
    except (subprocess.CalledProcessError, json.JSONDecodeError) as e:
        print(f"environment: cannot fetch LiteLLM table ({e})", file=sys.stderr)
        sys.exit(2)


def index_litellm(theirs: dict) -> dict[tuple[str, str], dict]:
    """LiteLLM by (provider, key), each prefixed key also under its bare name.

    A "<provider>/<model>" key whose prefix is its own litellm_provider is
    reachable as (provider, model) too, unless a bare row already holds that
    pair: the bare row wins."""
    idx = {}
    for key, v in theirs.items():
        if isinstance(v, dict) and "litellm_provider" in v:
            idx[(v["litellm_provider"], key)] = v
    for key, v in theirs.items():
        if isinstance(v, dict) and "litellm_provider" in v:
            prefix, sep, bare = key.partition("/")
            if sep and prefix == v["litellm_provider"]:
                idx.setdefault((prefix, bare), v)
    return idx


def compare(ours: list[dict], theirs: dict) -> tuple[int, int, list[str], int]:
    """(compared, agreed, unexplained-lines, ledger-hits).

    Every LEDGER key that forgave a skew is added to LEDGER_HITS."""
    idx = index_litellm(theirs)
    compared = agreed = ledgered = 0
    bad: list[str] = []
    for r in ours:
        lp = PROVIDER_MAP.get(r["provider"])
        if lp is None:
            continue
        t = idx.get((lp, r["model_pattern"]))
        if t is None:
            continue
        for field, their_key in (
            ("input_per_million", "input_cost_per_token"),
            ("output_per_million", "output_cost_per_token"),
        ):
            mine = r.get(field)
            their_tok = t.get(their_key)
            if mine is None or their_tok is None:
                continue
            their_m = their_tok * 1_000_000
            compared += 1
            if their_m == 0 and mine == 0:
                agreed += 1
                continue
            denom = max(abs(mine), abs(their_m))
            if denom == 0 or abs(mine - their_m) / denom <= TOL:
                agreed += 1
                continue
            key = (r["provider"], r["model_pattern"], field)
            row = LEDGER.get(key)
            if row is not None and abs(row[0] - mine) < 1e-12 and abs(row[1] - their_m) / max(their_m, 1e-12) <= TOL:
                ledgered += 1
                LEDGER_HITS.add(key)
                print(f"LEDGER {r['provider']}/{r['model_pattern']} {field} · {row[2]}")
                continue
            bad.append(
                f"SKEW {r['provider']}/{r['model_pattern']} {field}: "
                f"ours {mine} · litellm {their_m:.6g}"
            )
    return compared, agreed, bad, ledgered


def main() -> int:
    args = sys.argv[1:]
    if "--selftest" in args:
        return selftest()
    tariffs, aliases = load_admission()
    ours, owned = project(load_ours(), tariffs, aliases)
    theirs = load_litellm(args[0] if args else None)
    compared, agreed, bad, ledgered = compare(ours, theirs)
    for line in bad:
        print(line)
    unused = unused_ledger()
    for line in unused:
        print(line)
    print(
        f"\npricing-differential · {owned} rows priced by their admission tariff · "
        f"{compared} prices compared · {agreed} agree · "
        f"{ledgered} ledgered · {len(bad)} unexplained · "
        f"{len(unused)} unused ledger row(s) · "
        f"skipped providers: {', '.join(SKIPPED)} (aggregators/NIM · by design)"
    )
    return 4 if bad else 0


def unused_ledger() -> list[str]:
    """One line per LEDGER row that forgave no skew in this run."""
    return [
        f"LEDGER UNUSED {p}/{m} {f}: it forgave no skew in this run; "
        "remove it, or correct it if its skew is listed above"
        for (p, m, f) in sorted(LEDGER)
        if (p, m, f) not in LEDGER_HITS
    ]


def selftest() -> int:
    ours = [
        {"provider": "openai", "model_pattern": "m1",
         "input_per_million": 2.5, "output_per_million": 10.0},
        {"provider": "openai", "model_pattern": "m2",
         "input_per_million": 1.0, "output_per_million": 4.0},
        {"provider": "openrouter", "model_pattern": "m3",
         "input_per_million": 9.0, "output_per_million": 9.0},
    ]
    theirs = {
        "m1": {"litellm_provider": "openai",
               "input_cost_per_token": 2.5e-6, "output_cost_per_token": 1e-5},
        "m2": {"litellm_provider": "openai",
               "input_cost_per_token": 2e-6, "output_cost_per_token": 4.000001e-6},
        "m3": {"litellm_provider": "openrouter",
               "input_cost_per_token": 1e-6, "output_cost_per_token": 1e-6},
    }
    cases = []
    c, a, bad, led = compare(ours, theirs)
    cases.append(("agree + tolerance + skew + skip", c == 4 and a == 3 and len(bad) == 1 and led == 0))
    cases.append(("the skew names the field", bad and "m2 input_per_million" in bad[0]))
    LEDGER[("openai", "m2", "input_per_million")] = (1.0, 2.0, "selftest row")
    c, a, bad, led = compare(ours, theirs)
    cases.append(("ledger row absorbs the named skew", led == 1 and not bad))
    LEDGER[("openai", "m2", "input_per_million")] = (1.0, 3.0, "stale row")
    c, a, bad, led = compare(ours, theirs)
    cases.append(("a moved value re-fails its ledger row", led == 0 and len(bad) == 1))
    del LEDGER[("openai", "m2", "input_per_million")]
    tariff = {"provider": "gemini", "billing_provider": "gemini", "currency": "USD",
              "model": "m1", "input_nano_per_token": 4000, "output_nano_per_token": 20000}
    snapshot = [{"provider": "google", "model_pattern": "m1",
                 "input_per_million": 2.0, "output_per_million": 10.0}]
    rows, owned = project(snapshot, [tariff], {"gemini": ["google"]})
    cases.append(("a tariff replaces its row under an alias",
                  owned == 1 and len(rows) == 1 and snapshot[0]["input_per_million"] == 2.0
                  and (rows[0]["input_per_million"], rows[0]["output_per_million"]) == (4.0, 20.0)))
    rows, owned = project(snapshot, [{**tariff, "model": "m9"}], {"gemini": ["google"]})
    cases.append(("a tariff the snapshot lacks adds its row first",
                  owned == 1 and len(rows) == 2 and rows[0]["model_pattern"] == "m9"))
    rows, owned = project(snapshot, [{**tariff, "currency": "EUR"},
                                     {**tariff, "billing_provider": "scaleway"}],
                          {"gemini": ["google"]})
    cases.append(("a EUR or resold tariff projects nothing",
                  owned == 0 and rows == snapshot))
    prefixed = {
        "gemini/m5": {"litellm_provider": "gemini",
                      "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6},
        "m6": {"litellm_provider": "openai",
               "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6},
        "openai/m6": {"litellm_provider": "openai",
                      "input_cost_per_token": 9e-6, "output_cost_per_token": 9e-6},
        "vertex_ai/m7": {"litellm_provider": "gemini",
                         "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6},
    }
    mine = [{"provider": p, "model_pattern": m,
             "input_per_million": 1.0, "output_per_million": 2.0}
            for p, m in (("google", "m5"), ("openai", "m6"), ("google", "m7"))]
    c, a, bad, led = compare(mine, prefixed)
    cases.append(("a key prefixed by its own provider is compared, a bare row wins",
                  c == 4 and a == 4 and not bad))
    shapes = {
        "m8": {"litellm_provider": "vertex_ai-language-models",
               "input_cost_per_token": 9e-6, "output_cost_per_token": 9e-6},
        "gemini/m8": {"litellm_provider": "gemini",
                      "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6},
        "groq/openai/m9": {"litellm_provider": "groq",
                           "input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6},
    }
    mine = [{"provider": p, "model_pattern": m,
             "input_per_million": 1.0, "output_per_million": 2.0}
            for p, m in (("google", "m8"), ("groq", "openai/m9"))]
    c, a, bad, led = compare(mine, shapes)
    cases.append(("another provider's bare key hides no prefixed one, the first slash splits",
                  c == 4 and a == 4 and not bad))
    mine = [{"provider": "gemini", "model_pattern": "m8",
             "input_per_million": 1.0, "output_per_million": 2.0}]
    c, a, bad, led = compare(mine, shapes)
    cases.append(("a row under the engine's own provider id is compared",
                  c == 2 and a == 2 and not bad))
    LEDGER_HITS.clear()
    LEDGER[("openai", "m2", "input_per_million")] = (1.0, 2.0, "selftest row")
    LEDGER[("openai", "m1", "output_per_million")] = (5.0, 10.0, "healed row")
    compare(ours, theirs)
    unused = [u for u in unused_ledger() if "/m1 " in u or "/m2 " in u]
    cases.append(("a ledger row no skew needed is named unused, a used one is not",
                  len(unused) == 1 and "openai/m1 output_per_million" in unused[0]))
    del LEDGER[("openai", "m2", "input_per_million")]
    del LEDGER[("openai", "m1", "output_per_million")]
    ok = all(v for _, v in cases)
    for name, v in cases:
        print(f"{'ok  ' if v else 'FAIL'}  {name}")
    print(f"selftest · {sum(v for _, v in cases)}/{len(cases)}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
