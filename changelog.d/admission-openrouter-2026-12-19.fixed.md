- **Two OpenRouter routes are admitted at the prices listed on
  2026-12-19.** The admission tariffs of `z-ai/glm-5.3-flash` and
  `xiaomi/mimo-v2.6-flash` dated from 2026-10-12 and no longer matched
  the public endpoint listing. GLM 5.3 Flash is now admitted at $0.40
  input, $1.30 output and $0.08 cached input per million tokens (it was
  $0.225, $1.60 and $0.099), with 524,288 tokens of context and 131,072
  of output. MiMo V2.6 Flash is admitted at $0.35 input, $0.80 output and
  $0.06 cached input (it was $0.19, $0.35 and $0.05), and at most 32,768
  output tokens, the smallest limit among its endpoints today. A call
  under a ceiling reserves the whole context at the input rate: about
  $0.21 on GLM 5.3 Flash (it was about $0.06) and $0.35 on MiMo V2.6
  Flash (it was $0.19), so a ceiling below that amount now refuses
  before the call, and a MiMo task that asks for more than 32,768 output
  tokens is no longer admitted. The two models' rows in the catalog
  carry the same limits, so `nika check` reports such a `max_tokens`
  before the run and `nika catalog --json` prints what admission
  applies. `openai/gpt-6-luna` keeps its rates.
  Three routes the listing no longer names keep their older rows:
  `stepfun/step-5-preview`, `tencent/hy4-preview` and
  `nvidia/nemotron-3-super-120b-a12b:free`.
