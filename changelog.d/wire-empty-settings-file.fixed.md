- **`nika wire` fills a settings file that holds nothing.** A host can
  leave its settings file empty: no byte, or blanks only. `nika wire`
  refused such a JSON file as malformed, so `nika wire detected` ended
  on the environment exit code on a machine with nothing to repair, and
  it handed a Zed, Amp or Hermes one back as a snippet to paste. Every
  writer now fills the file and reports an update, as the Codex and Grok
  writers already did. A file holding text `nika wire` cannot parse is
  still left as it is, with its reason.
