- **The plugin has a recipe for one document per group of rows, with no
  model.** `group-documents` reads a CSV, groups and adds up its rows in one
  `nika:jq`, and writes one text per group and a recap. Each run has its own
  folder, so a reminder for an invoice paid since never stays beside the new
  ones.
