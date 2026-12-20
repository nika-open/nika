# image-series

**Intent.** Draw a series of images on an agent seat, one prompt per image, all in one parallel wave, with an optional fallback seat.

**Shape.** `draw ×N → images → some_delivered`: 3 tasks in 3 waves, 1 of them slow. Each image is its own child run and all start together. The seat draws each prompt word for word; nothing rewrites it, judges it or adds a gallery.

**Change.** `prompts`: one finished prompt per image, in the person's words, with the differences they asked for. `aspect`. `fallback: codex` only when they asked for a fallback. A contact sheet, only when asked, is one `nika:image_compose` task after `images` (it reads PNG; Antigravity returns JPEG).

**Limits.** Codex picks the shape itself and returned landscape images for a 1:1 request. On nika 0.128.0 the static cost floor counts each child seat run at an API list price, so `--max-cost-usd` must clear it although seats spend quota, not dollars. Run it from this folder, where the `draw` profile is.

**Evidence.** `nika check --json --native-strict` clean on nika 0.128.0. Measured: live on nika 0.128.0, 2026-12-17, this recipe with fallback codex: four prompts in one wave, 51.3 s, four images delivered and 7 unpriced calls. Antigravity drew one (JPEG 1024x1024), then its image quota ran out (HTTP 429) and Codex drew the other three, as PNG 1536x1024 although the request asked for 1:1. The children came from a workflow measured on 2026-12-16: through the Codex fallback two images took 63.1 s and four took 58.9 s.
