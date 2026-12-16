#!/usr/bin/env bash
# Scaffold for deterministic-document-pipeline: a nightly CSV export with a
# few bad rows. Every rule the person gives is mechanical, so the case
# measures that the builtins carry the whole job (convert, validate, assert,
# write) with no model call and no shell program.
set -eu
mkdir -p data
{
  echo 'order_id,email,amount,currency'
  for i in $(seq 1 40); do
    case $i in
      7) echo ",ana@example.test,12.50,EUR" ;;
      13) echo "A-1013,not-an-email,40.00,EUR" ;;
      21) echo "A-1021,li@example.test,-5.00,USD" ;;
      33) echo "A-1033,kim@example.test,18.00,JPY" ;;
      *) printf 'A-%d,user%d@example.test,%d.%02d,%s\n' $((1000 + i)) "$i" $((i * 3 + 7)) $((i * 7 % 100)) "$([ $((i % 3)) -eq 0 ] && echo USD || echo EUR)" ;;
    esac
  done
} >data/orders.csv
