# repurpose

**Intent.** One article becomes posts for LinkedIn, X, Bluesky and a newsletter, each with its own lead.

**Shape.** `article → source → leads → pairs → drafts ×8 (one wave) → laws → every_channel → judge → posts → save`: 11 tasks in 10 waves, 3 slow. `source` refuses a text under 1,000 characters (a page that only redirects) or with no `Source:` link, before any model call. A fast editor gives every channel a different lead finding and tells it which ones the others use; two angles per channel are drafted at once on the strong model; jq checks length, every number against the article and the link; a judge picks the four as a set. A draft that is empty, cut off or refused never reaches the judge; posts.md says « 1 of 2 drafts came back »; a channel with none fails the run, nothing written.

**Change.** `const.channels` (rule, limit, number of posts), `const.angles`, the editor's audiences; `max_items` to channels × angles, since the cost is judged on it. `max_tokens` counts the thinking of a reasoning model: a draft was cut at 9,000, a judge at 8,000.

**Limits.** Try one good prompt first: it can be enough. The laws look for each number in the article, so a small one nearly always passes, and none checks a claim: read the posts. No finding leads twice, so a channel may leave out the main news.

**Evidence.** Two articles, blind judges. On the first it beats the same model alone in both orders, 91 against 70, in 158 s against 176 s. On the second, with another model and three channels, one prompt wins 2 to 1 and 3 to 0 at a fifth of the price (recipe.yaml). The refusals were run on nika 0.129.0 with forced empty answers, no model.
