- **The `glob-readme` hint looks for the README.** `nika check` lists the
  folder a markdown glob walks and stays silent when no README is there. It
  opens no file and stays below the project folder. A folder it cannot read
  whole, or one that does not exist yet, keeps the hint, as does a door that
  reads no file.
