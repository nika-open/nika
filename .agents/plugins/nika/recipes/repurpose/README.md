# repurpose

**Intent.** One article becomes posts for LinkedIn, X, Bluesky and a newsletter, each with its own lead.

**Shape.** `article → leads → pairs → drafts ×8 (one wave) → laws → judge → posts → save`: 9 tasks in 8 waves, 3 slow. A fast editor gives every channel a different lead finding and tells it which ones the others use; two angles per channel are drafted at once on the strong model; jq checks length, every number against the article and the link; a judge picks the four as a set.

**Change.** `const.channels` (rule, limit, number of posts), `const.angles`, the editor's audiences.

**Limits.** Measured on one article; the laws check numbers, not paraphrased claims.

**Evidence.** Beats the same model alone in both orders of a blind Gemini judge, 91 against 70, in 158 s against 176 s (recipe.yaml).
