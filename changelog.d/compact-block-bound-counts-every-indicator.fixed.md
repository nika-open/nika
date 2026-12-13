- **The compact block depth bound counts every indicator that opens a
  level.** The leading run of `- `, `? ` and `: ` indicators on a line,
  in any mix, separated by spaces or tabs and after any leading blanks,
  counts toward the same limit of 512 levels, and a line past it is
  refused with the bound's own message.
