- **`nika doctor` says when an installed seat's release is outside the measured range.** An agent
  application whose adapter is installed and answers, with a release outside the range this nika
  measured (a Codex adapter 2.x today), was told « installed, ACP speaker missing » and to
  install what it already had. The row now says the release is outside what this nika measured,
  in the probe's own words (the version, the range and, on a seat with a measured boundary, the
  release to install), and its fix names the adapter's package. `AdapterProbeRow` gains
  `outside_pin()`.
