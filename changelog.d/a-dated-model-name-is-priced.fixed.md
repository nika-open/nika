- **A reply that dates its model counts towards `--max-cost-usd`.** A
  provider may answer under a release of the model you asked for
  (`gpt-4o-2024-08-06` for `gpt-4o`), in another letter case or behind a
  `models/` prefix. Most such calls were recorded without a price, so no cap
  saw them. Such a call now counts at the charge its provider reports or,
  without one, at the catalogue's price for the model you asked for; when
  the catalogue also prices the dated name, at the dearer of the two. Where
  the catalogue holds only the lower of a vendor's two rates, a longer
  prompt than that rate covers now has no price, and the run counts the call
  as unpriced: above 272,000 input tokens on `gpt-5.4`, `gpt-5.4-pro`,
  `gpt-5.5-pro`, `gpt-5.6-terra` and `gpt-5.6-luna`, above 200,000 on
  `gemini-3.1-pro-preview-customtools`. Under its exact name, such a call
  was counted at the lower rate. Any other name still leaves the call
  without a price.
