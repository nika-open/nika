- **Four recipes of the plugin no longer end green over a hole.**
  `repurpose` could write an empty post: a channel with no usable draft now
  fails the run and says what to change, a lost draft is said on the page,
  and a text too short to be an article is refused before any model reads
  it. `pr-review` names the reviewers that gave no answer and fails when
  none did, `research-brief` lists the pages it could not use, and
  `ensemble-judge` the drafts that never came back.
