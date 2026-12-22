# Notices · Nika knowledge release knowledge-0.129.0-r3.6-foundry-20261222

Release policy `policy-additive-1`, profile `nika-knowledge-release-profile/r2`. Every row and every body of release
`knowledge-0.123.0-r3.5-foundry-20261016` is here byte for byte, except those a correction below names.

Each row of this payload is a projection of the material listed below: the fields the release policy
keeps, never a copy of an original file except the body files a row names and pins (a block, example
or counterexample `.nika` program, a skill text). Every source row states its licence and ownership;
the licence texts are in LICENSES/.

## Sources

- Nika Foundry: original business procedure scenarios of the project · 1 source row(s) · ownership project · licence AGPL-3.0-or-later (LICENSES/AGPL-3.0-or-later.txt)
  - attribution: Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
  - modification: Projected by the Nika project: procedure contracts as candidate patterns.
- Nika engine: the language capability manifest of the pinned candidate · 3 source row(s) · ownership project · licence AGPL-3.0-or-later (LICENSES/AGPL-3.0-or-later.txt)
  - attribution: Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
  - modification: Projected by the Nika project: selected fields, normalized identifiers.
- Nika Foundry ontology: the project's own vocabularies · 1 source row(s) · ownership project · licence AGPL-3.0-or-later (LICENSES/AGPL-3.0-or-later.txt)
  - attribution: Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
  - modification: Projected by the Nika project from its ontology module.
- Nika language pack: specification examples and templates of the pinned candidate · 1 source row(s) · ownership project · licence Apache-2.0 (LICENSES/Apache-2.0.txt)
  - attribution: 2026 SuperNovae Studio <nika@supernovae.studio>
  - modification: Projected by the Nika project: structural analysis rows of the pack, and its foundation examples verbatim as example bodies with their own header as intent.
- Nika construct probes: project programs checked on a pinned candidate · 1 source row(s) · ownership project · licence AGPL-3.0-or-later (LICENSES/AGPL-3.0-or-later.txt)
  - attribution: Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
  - modification: Projected by the Nika project from the studio's construct probes.
- Nika specification conformance corpus at the pinned specification · 1 source row(s) · ownership project · licence Apache-2.0 (LICENSES/Apache-2.0.txt)
  - attribution: 2026 SuperNovae Studio <nika@supernovae.studio>
  - modification: Projected by the Nika project: each static-check negative of the corpus as a counterexample with its declared code and the target verifier's observed verdict.
- Nika specification pages at the pinned specification · 1 source row(s) · ownership project · licence Apache-2.0 (LICENSES/Apache-2.0.txt)
  - attribution: 2026 SuperNovae Studio <nika@supernovae.studio>
  - modification: Projected by the Nika project: rows citing the pages, not the pages themselves.

## Added

- `block:amounts-added-in-cents` · Amounts of money → added or compared in whole cents → totals per group, the largest first, written with two decimals · Des montants → additionnés ou comparés en centimes → le total par groupe, du plus grand au plus petit, écrit avec deux décimales
- `block:model-names-then-labels` · Free texts → a short list of themes → one theme of that list per item → exact counts, the most frequent, examples word for word · Des textes libres → une courte liste de sujets → un sujet de la liste par message → des comptes exacts, les plus fréquents, des exemples mot pour mot
- `block:printed-rule-recomputed` · Documents → a table of the asked columns, and the ones whose figure breaks its own printed rule · Des documents → un tableau des colonnes demandées, et ceux dont le chiffre est faux selon leur propre règle imprimée
- `block:quotes-checked-against-source` · A folder of texts → facts with their exact quote → each quote found in its own file or left out · Un dossier de textes → des faits avec leur citation exacte → chaque phrase retrouvée dans son fichier, ou écartée
- `counterexample:authored:amounts-added-in-cents` · Decimal amounts added as they are · WRONG_OUTCOME
- `counterexample:authored:model-names-then-labels` · The model counts and quotes · WRONG_OUTCOME
- `counterexample:authored:printed-rule-recomputed` · A sum tested in place of the rule · WRONG_OUTCOME
- `counterexample:authored:quotes-checked-against-source` · The model's quotes written without a check · WRONG_OUTCOME
- `pattern:facts-a-test-reads` · List the facts a test reads before extracting
- `pattern:model-names-then-labels` · Name the themes first, label with them, count in code
- `pattern:quote-found-in-source` · A quote is checked against its own file

## Corrections

- neutral-zone · The examples of a time zone name Europe/Paris. In the program the zone stands in a comment: the program is the same. 3 row(s): `block:feeds-items-on-local-date`, `block:watch-export-notify`, `pattern:scheduled-run`.
- dates-measured-again · The ten observations of the date builtin were measured again on the target binary, three of them with Europe/Paris in their arguments. 1 row(s): `callable:nika:date`.
- empty-folder · On an empty folder the first for_each is skipped, and the next one stopped the run on its null output. The block now guards it and writes that there was no file; on a folder with files its result is the same. The pattern says the rule. Seen on 0.129.0. 2 row(s): `block:multi-csv-group-totals`, `pattern:per-item-map`.
- money-in-cents · Decimal money added as it is loses cents (64.10 + 5.07 + 120.30 is 189.46999999999997), and an amount times 100, rounded, gives its exact cents. The two lines now say so, as the block amounts-added-in-cents does. 2 row(s): `pattern:aggregate-number`, `pattern:integer-cents`.
- checked-on-target · The target was a preview binary that is no longer available; it is now a published release, and every checked body was checked again there with the same verdict and the same codes. The pin of each row still names the binary it was derived on. 127 row(s): every checked body.
- proof-on-former-binary · Proven on recorded worlds with the binary its pin names, not run again on the target: the level is now CHECKED, and the row still states the worlds, the oracle and the result under guarantees.outcome. 17 row(s): `block:csv-clean-dedupe-report`, `block:feeds-items-on-local-date`, `block:feeds-weekly-reading-list`, `block:hn-digest-gated-post`, `block:inbox-move-processed`, `block:json-threshold-report`, `block:monthly-report-previous-month`, `block:orders-report-parent`, `block:orders-summary-child`, `block:records-dedupe-by-key`, `block:records-group-totals`, `block:records-join-by-key`, `block:summarize-translate-write`, `block:translate-folder-isolated`, `block:validate-quarantine-total`, `block:watch-api-state-notify`, `block:watch-export-notify`.
