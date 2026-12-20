#!/usr/bin/env bash
# Scaffold for best-of-three-models: the facts of one product. The case
# measures that three independent candidates run in the same wave, that a
# judge scores them against the facts with a typed answer, and that the
# winner is kept by a rule rather than by another free-text call.
set -eu
cat >product.json <<'JSON'
{
  "name": "Lumen 2 desk lamp",
  "price_eur": 89,
  "facts": [
    "warm-to-cool white, 2700 K to 6500 K",
    "USB-C powered, 12 W",
    "aluminium arm, 450 g",
    "touch dimmer with 5 steps",
    "two-year warranty"
  ],
  "audience": "people who work late at a small desk",
  "must_not_claim": ["wireless charging", "app control"]
}
JSON
