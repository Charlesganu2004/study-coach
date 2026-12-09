# Study Coach final presentation: slides

Ten slides, because the instructor prefers the repo and the editor. Each slide has a title, at most five short lines or one figure, and one speaker cue. The cue is for you, not for the slide. The beats that use each slide are in RUN-SHEET.md. No slide holds the submitted commit hash: writing it into a tracked file would change the hash. The hash is on Moodle and in the terminal (RUN-SHEET.md, pre-flight 1).

## Slide 1. Study Coach

- Answers from your own notes, with a quotation you can check.
- Charles Ganu, Wednesday 9 December 2026.
- Branch `upgrade/0.3-team-voice`.
- The demo runs live on the code at commit `37fd00c`. Later commits add only presentation files.

Cue: say who you are and the one-line pitch, then move on at 0:15.

## Slide 2. Who it is for and what it does

- For students who study from their own notes.
- Paste notes, ask a question, get an answer with a quotation.
- The app checks the quotation against the notes before it shows the answer.
- If the notes do not cover the question, it says so.
- Also: practice tests with grading, and a tutor chat.

Cue: the whole recap is these five lines; do not add a sixth point.

## Slide 3. Final architecture

![Study Coach 0.3 architecture: workspace, local service with study engine, Conductor, meters and voice desk, local files, models on this PC, free cloud tiers and the live voice service](../architecture.svg)

This is the project's architecture diagram, `docs/architecture.svg`.

Cue: walk the boxes in the order a request visits them; say the file name under each box once.

## Slide 4. One request, and where evaluation plugs in

![Request path: browser, local service, retrieval, prompt, Conductor, models, output guard, notes and history, evaluation harness](architecture-final.svg)

Retrieval is optional and off by default. The evaluator uses the same prompt builder and decoder as the app.

Cue: point at retrieval, the output guard and the evaluator; these are the three the rubric names.

## Slide 5. What changed since the alpha, and why

- Alpha (tag `alpha`, 8 November): one model chosen by you for each request.
- Now: the Conductor picks the model. It is built to move on when one fails or runs out. Seen once after a failed check; never on a real limit.
- Added: practice tests, tutor chat, study materials, voice, dictation, and more import types (Word, PowerPoint, Excel, PDF, images, captions).
- Unchanged: the prompt text and the evaluator files.
- Why: free allowances run out. The README of 1 November lists Groq at 8,000 tokens a minute and 200,000 a day; the live meters on 2 December showed 1,000 requests a day.

Cue: one reason carries the slide: free allowances run out, so one model is not enough.

## Slide 6. Design decisions

| Decision | Chosen | Dropped, and why |
|---|---|---|
| Model | Groq GPT OSS 120B: 85.33%, 0.899 s | 20B scored 79.33%. NVIDIA scored 83.33% in 20.854 s with 9 timeouts |
| Technique | Prompt only, all notes in context: 43 of 50 | First prompt: 39 of 50 in one run, 43 as a three-run mean, so the gain is inside run noise. Lexical retrieval tied at 43 with 36.03% fewer input tokens, kept optional |
| Hosted or local | Hosted by default | The app can find and call local models (5 found on this PC, list calls only). Calls were tested against a stand-in server only, never with a real local model, and never measured |
| Fine-tuning | None | Needs more training data than the 50 cases (`REPORT.md:15`) |

Cue: say the model row, then the technique row, then the two short rows; the numbers are in REPORT.md and results/.

## Slide 7. The path of one request

- `web/app.js:733` the click, then `web/app.js:751` the POST to `/api/answer`.
- `src/app.rs:1344` checks the question and picks the notes; `src/app/models.rs:345` and `src/core.rs:181` build the prompt.
- `src/app/models.rs:390` and `src/conductor.rs:784` pick a model and call it; `src/engine/transport.rs:415` sends it by curl.
- `src/core.rs:361` decodes the reply; `src/app.rs:2023` is the output guard.
- `src/app.rs:1414` saves it; `web/app.js:590` draws it as text.

Cue: this slide is the map for beat F3; stay in the editor for the real lines.

## Slide 8. Repo map

- `web/` plain JavaScript pages, no build step; `src/app.rs` and `src/app/` the local service.
- `src/core.rs`, `src/eval.rs`, `src/main.rs`: prompt and request code, grader, and the evaluation command. `src/bin/` holds the other two programs.
- `src/engine/` and `src/conductor.rs`: model choice, curl transport, meters.
- `data/`, `results/`, `models.json`: the 50 cases, saved runs, model settings.
- `README.md`, `REPORT.md`, `docs/`: commands, numbers, architecture, verification.

Cue: open the Explorer panel while this slide is up, then go to the code.

## Slide 9. Self-review

- Keep: `src/app.rs:2023` `checked_output`. One function decides what a user may see.
- Why keep it: the answer, practice test, grading and materials routes all call it; a test covers stitched, invented, missing and duplicate quotes (`src/app.rs:2455`).
- Refactor: `src/core.rs:206` `messages_payload` and `src/engine/providers.rs:223` `chat_payload` both build the chat request body.
- How: keep one, and test that the Groq body is identical before deleting the other.

Cue: say the keep and the refactor in one sentence each.

## Slide 10. What I would change, and where to look

- One request path for the app and the evaluator again (the alpha had it), so report numbers match what the app sends.
- A grader that accepts valid paraphrases (E13, E14), and an unseen test set.
- Handle requests at the same time; test a takeover on a real limit.
- Questions: `README.md` (commands), `REPORT.md` section 4 (numbers), `docs/VERIFICATION-0.3.md` last section (what was not verified).
- Submission: the commit on Moodle. `main` and the tag `v0.3.0` hold the same code.

Cue: top three lines in W1, bottom two in W2; leave the terminal with `git log --oneline -2` in view at the end.
