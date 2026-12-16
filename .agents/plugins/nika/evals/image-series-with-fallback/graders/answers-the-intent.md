---
type: llm
focus: { source: file, path: butterflies.nika }
---

Read the workflow file (the entry point; it may call child .nika files, which you cannot see: judge what it delegates by the paths and arguments it passes).

PASS if all of these hold: one step turns the single idea into four distinct takes (light, angle, mood) as typed data rather than four hand-copied prompts; the four images are drawn in parallel (a bounded fan-out or four independent tasks, never a chain where one image waits for another); each image that fails or hits a quota on Antigravity is drawn by Codex instead, image by image, not the whole series restarted; the contact sheet is assembled by a builtin from the four saved files; the image prompts are specific (subject, material, light, framing, no text in the image) rather than a bare repetition of the idea; and nothing is sent or published that the person did not ask for.
FAIL if the renders run one after another, if there is no fallback or it only covers the whole run, if the four takes are not derived from the one idea, or if the prompts are vague.
