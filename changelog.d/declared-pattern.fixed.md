- **A value outside its declared `pattern:` is refused.** The pattern is read
  as spec 09 defines it: a search anywhere in the text unless `^` and `$`
  anchor it, in linear time, where `$` is the end of the text, so a text that
  ends with a newline does not match `^[0-9]+$`. It is judged with the type
  it belongs to: an input at launch, its fields and list items, a default or
  a typed constant at check, an argument of a child workflow, a task's
  `returns:` (`NIKA-TYPE-101`) and a typed output (`NIKA-VAR-009`). The
  refusal names the place and the pattern; the value itself is shown only for
  `--var`. A pattern the engine cannot read, such as `a{2,1}`, or too large
  once compiled, such as `^(\w{1,100}){1,100}$`, is refused by the check
  (`NIKA-TYPE-006`) where it is declared. `--var` hands a patterned input the
  text as typed: `1234` fits `^[0-9]{4}$`.
