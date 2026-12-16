#!/usr/bin/env bash
# Scaffold for batch-extract-to-schema: 200 receipts as text files, in three
# layouts, eleven of them unreadable on purpose (no total). The case measures
# a bounded fan-out over the files, a typed extraction with a token cap,
# validation of every record, a batch that survives one bad item and a report.
set -eu
mkdir -p receipts
vendors=(Monoprix Fnac Darty Picard Leclerc Boulanger Decathlon Ikea Cultura Sephora)
currencies=(EUR EUR EUR USD GBP)
for i in $(seq 1 200); do
  v=${vendors[$((i % 10))]}
  c=${currencies[$((i % 5))]}
  d=$(printf '2026-%02d-%02d' $(((i % 12) + 1)) $(((i % 28) + 1)))
  t=$(printf '%d.%02d' $(((i * 37) % 400 + 3)) $(((i * 13) % 100)))
  f=$(printf 'receipts/r%03d.txt' "$i")
  if [ $((i % 19)) -eq 0 ]; then
    printf '%s\nthank you for your visit\n%s\n(total torn off)\n' "$v" "$d" >"$f"
  elif [ $((i % 3)) -eq 0 ]; then
    printf 'RECEIPT\nStore: %s\nDate: %s\nItems: 3\nTOTAL %s %s\n' "$v" "$d" "$t" "$c" >"$f"
  elif [ $((i % 3)) -eq 1 ]; then
    printf '%s - %s\n2 x article\nAmount due: %s (%s)\n' "$d" "$v" "$t" "$c" >"$f"
  else
    printf 'Merci pour votre achat chez %s\nle %s\nMontant: %s %s\n' "$v" "$d" "$t" "$c" >"$f"
  fi
done
