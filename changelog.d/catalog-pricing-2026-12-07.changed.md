- **The embedded model pricing snapshot is refreshed from models.dev as of
  2026-12-07.** 663 priced rows replace 681: 74 added (among them four
  GPT-6 healthcare models and Z.ai's GLM 5.4 on Mistral), 92 removed
  because models.dev no longer lists them (among them OpenAI's
  `gpt-image-1.5` and `chatgpt-image-latest` and Google's two Lyria 3
  previews), and 17 status changes from models.dev recorded. Among them,
  `gemini-4-argon` is now `deprecated` (Google routes it to Gemini 4
  Carbon from 2026-12-15), so model choices stop offering it. `gpt-5.6`
  and `gpt-daybreak-blue-latest` move to $5 input and $30 output per
  million tokens, as GPT-5.6 Sol does.
  The four DeepSeek names no admission tariff covers, all served by Flash
  (`deepseek-v4-flash`, its vision preview and the retired `deepseek-chat`
  and `deepseek-reasoner`), are priced at Flash's peak rate, $0.30 input
  and $1.20 output, read from its tariff, where they carried the off-peak
  half; `deepseek-flash` and `deepseek-v4-pro` keep their tariffs' peak
  rates. Four measured energy figures were dropped with their rows. A
  trace that pinned the 2026-11-24 table (`sha256_16 32e77823e43dd1d5`)
  now refuses its cost replay on this engine: an unknown table version is
  never re-priced silently.
