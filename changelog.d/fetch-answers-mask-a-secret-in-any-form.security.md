- **Every form of a secret is masked in what a fetch records.** The
  addresses and answers a fetch shows (its output's `url`, each hop's URL,
  `Location`, type and header values on the output and in an error's
  details, the message of its failure, and the links its headers announce
  and `mode: metadata` and `mode: links` resolve, masked again once
  resolved) show a secret of the run as `***`. A secret of eight bytes or
  more, as resolved, is found as written or JSON-escaped, percent-encoded
  once or twice (`+` for a space) and in any letter case; a shorter one
  exactly as written or JSON-escaped. A connection's echo scan reads the
  answers as received first. A `Location` that names userinfo is shown
  resolved against its hop's URL without it, or with the userinfo of its
  authority cut as text when the URL parser refuses it.
