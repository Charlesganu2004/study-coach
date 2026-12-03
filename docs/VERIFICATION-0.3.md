# Verification of version 0.3

Run on **2026-12-02** in the build worktree (branch `lane/app`, tip `23cfb19`; the code last changed in `5d272db`, and the three commits after it touch only a test, the package test script and its receipt). Every job ran through the shared gate that lets at most two heavy jobs run at once. Windows 11, Rust toolchain `stable-x86_64-pc-windows-gnu` for building and testing, `stable-x86_64-pc-windows-msvc` for the format check (the only toolchain with `rustfmt`), Microsoft Edge in headless mode for the browser suites, Node 24.15.0.

The lines below are the real last lines of each command's output, copied from the logs.

## What changed since the first run today

- Adding a free model needs only a key. The key check reads the provider's model list and the connection is saved with the best allowed model from that list. No retired starter name remains, and a test fails if one comes back. Details are in [PROVIDERS.md](PROVIDERS.md).
- `tests/models-meters.mjs` was updated to that flow: the key check sends no model name, the connection is saved with the model the check returns, a network refusal and a missing model are not blamed on the key.
- `tests/upgrade-e2e.mjs` now reaches the Models page at phone width through the More tab and the menu, as a learner does. It failed on that step in the first run and none of its checks were weakened.
- `scripts/test-package.ps1` expected sample notes on first launch. Version 0.3 starts with an empty workspace and offers the samples as a choice, so the script now checks for the empty start and then adds the samples through the guarded route.

## Rust

| Check | Command | Result |
|---|---|---|
| Format | `cargo +stable-x86_64-pc-windows-msvc fmt --all -- --check` | exit 0, no output |
| Lints | `cargo +stable-x86_64-pc-windows-gnu clippy --locked --all-targets -- -D warnings` | exit 0, `Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.40s` |
| Tests | `cargo +stable-x86_64-pc-windows-gnu test --locked` | exit 0, last line `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s` |
| Release build | `cargo +stable-x86_64-pc-windows-gnu build --locked --release --bin study-coach-app` | exit 0, `Finished `release` profile [optimized] target(s) in 0.02s` (the binary had been built in the same session by `build --release --locked`, which also exited 0) |

The last line of `cargo test` belongs to the final, empty documentation-test target. Across all test targets the nine `test result` lines add up to 341 passed and 0 failed: 322 in the first target, then 11, 0, 0, 1, 2, 3, 2 and 0. New tests cover the key check through the model list, the best-model choice for Groq, OpenRouter and Gemini, the separate sentences for a refused key, network trouble and a missing model, a provider without a list, and the rule that no starter or suggested name is one the research marks retired.

## Browser suites

Each suite ran with `STUDY_COACH_APP` pointing at the release executable, through the gate, one at a time. All eleven exited 0.

| Suite | Exit | Last result line |
|---|---|---|
| `home-guide-navigation` | 0 | `PASS: Home tour, saved preference across ports, navigation history, keyboard page finder, phone and native 5K/8K guide screenshots.` |
| `quiz-ui` | 0 | `PASS: 11 UI flow groups, all six screens at phone and 4K widths; isolated fixtures, no cloud calls.` |
| `ui-smoke` | 0 | `PASS: 18 browser checks; real service with labelled answer/error fixtures, 3D motion and accessibility controls.` |
| `source-selection` | 0 | `PASS: quiz/material note pickers; default all; unticking all leaves none; counts in words; exact IDs sent; phone layout` |
| `lifecycle-ui` | 0 | `PASS: 10 lifecycle browser checks; two real launches, retained data, normal shutdown.` |
| `display-resolution` | 0 | `PASS: no zoom at 8 widths, fluid type, wider content and columns at 2560 to 5120, ...` and on to 56 settled screenshots, "reading text overshoot at most 0.0px" (the line is long; it lists every check) |
| `models-meters` | 0 | `PASS: 34 check groups; mocked service for every state, then the real service with two stand-in providers.` |
| `first-run` | 0 | `PASS: 17 first-run checks; empty start, samples as a choice, Home first, phone layout, plain words, retry missed, text size, page finder.` |
| `voice-live` | 0 | `PASS: 16 voice room live checks (security headers per document; ...` against a stand-in Live socket and a fake microphone (the line is long; it lists every check) |
| `voice-relay` | 0 | `PASS: 11 voice room relay checks (the relay is named, says what leaves this computer and both controls are ready; ...` against stubbed speech (the line is long; it lists every check) |
| `upgrade-e2e` | 0 | `PASS: 49 full-chain upgrade checks; 16 actual loopback model requests; no cloud calls.` |

## Package

`scripts/package.ps1` built `StudyCoach-0.3.0-x86_64-pc-windows-gnu.zip` and `scripts/test-package.ps1` checked it.

- Archive: `dist/StudyCoach-0.3.0-x86_64-pc-windows-gnu.zip` (`dist` is not tracked by git).
- SHA-256 from its `.sha256` file: `9201f3688f87e1aed26430e72a5921db1770b8ca58feb55f28a28053db52f6e3`. A rebuild gives a different hash, because the archive stores file times.
- Last lines of the package test: `Package checks PASS`, then the six checks: exactly six program files and no credential files; Windows system libraries only; isolated installation with the binary hash matching; an empty start, the sample notes added on request and a blank key file; a damaged package rejected before installation; removal that keeps unrelated files and the app data. The receipt is `docs/PACKAGE_VERIFICATION.json`.

## Documentation figures

This section is from the earlier run on the same day and was not repeated.

`python -I build_page.py` rebuilt `docs/architecture.html` from the two corrected figures, and the page was rendered at a desktop width in light and dark and at a phone width through the gate. The overflow check printed `"problems": []` and `pageScroll: 0`, and `phone {"pageOverflow":0,...}`. The desktop light image, copied to `docs/architecture.png`, was looked at. The dark and phone images were produced but only the overflow report was read for them.

## Live check with real keys, 2026-12-02

One check was made with the owner's real Groq and NVIDIA keys. These are the facts.

- The app loaded the owner's Groq and NVIDIA keys itself. The check script never opened the key file. It used temporary data folders, and every response was scanned and held no key-shaped text.
- Refresh found Ollama on this PC with 5 models and added 4 Groq and 8 NVIDIA models, using list calls only.
- The Conductor chose NVIDIA nemotron-3-ultra-550b (quality estimate 0.97): a grounded answer with an exact quotation in 3.6 s.
- Pinned to the bundled NVIDIA Lightning model, the answer failed the output check twice. The Conductor moved to the next model by itself and answered (38 s in total). Why NVIDIA Lightning fails the check is not yet known.
- A three-question multiple-choice practice test was generated in 32 s. Grading a choice needed no model call.
- The tutor's best-model reply took 2.4 s.
- Groq 120B and Groq 20B answered in 0.8 s and 0.5 s with quotations, and the meters then showed Groq's own limits (1,000 requests a day, 8,000 tokens a minute).
- Groq speech to text: a 1.2 s test tone sent through the dictation route came back in 0.4 s.
- Defects found and fixed in this lane:
  1. Refresh added models that cannot hold a conversation: two Groq speech models, an NVIDIA calibration model and a code-completion model. It now keeps only models that can chat.
  2. A found model that the provider refuses for chat was rested and tried again. It is now switched off, remembered, and not added back by a refresh.
  3. The overall headline averaged a per-minute window into "today": it said about 90% of today's allowance was left when 99.9% of the day's requests were. Day windows now decide, and a nearly empty per-minute window is said separately.
  4. With only NVIDIA in use, the top-bar meter said only "Limit not published". It now also shows what was counted, for example "6 requests today, limit not published".
  5. An answer that failed the output check was recorded with 0 tokens although the provider reported usage. It now records the reported tokens.

## Tutor voice picker, 2026-12-02

What was built: a "Tutor voice" panel in the voice room with a Gemini Live voice picker (30 voices, saved in the workspace, a restart offer during a session), a relay picker for the browser's own voices with speed, pitch and a sample, Groq studio voices for the relay, and one change to model discovery (entity-extraction models such as `fastino/gliner2-pii` no longer count as chat models). Commits are on `lane/app`.

What was run, with the real last lines:

- Format check (msvc toolchain): `FMT-EXIT 0`.
- `cargo clippy --locked --all-targets -- -D warnings`: `Finished` then `CLIPPY-EXIT 0`.
- `cargo test --locked`: `test result: ok. 341 passed; 0 failed` for the library, then 11, 1, 2, 3 and 2 passed in the other test binaries; `TEST-EXIT 0`. The new tests cover the served voice table, a saved choice that is checked and survives a restart, the voice in the setup message, refusal of an unknown voice with a sentence, the saved key appearing in no response, the studio route (length limit, voice names, secrets, usage, refusals) and the refused ids of model discovery, including `fastino/gliner2-pii`.
- Release build: `BUILD-EXIT 0`.
- Browser suites, each ending `SUITE-EXIT 0`: home-guide-navigation, quiz-ui, ui-smoke, source-selection, lifecycle-ui, display-resolution, models-meters, first-run, voice-live (21 checks), voice-relay (19 checks), upgrade-e2e (49 checks). After the last full pass one label was shortened ("Automatic (best for your language)" so it fits a 390 px phone); voice-live and voice-relay were run again on that build and passed (21 and 19 checks); the other nine suites were not repeated after that one-string change.
- Windows package rebuilt with `scripts/package.ps1` (`PACKAGE-EXIT 0`): `dist/StudyCoach-0.3.0-x86_64-pc-windows-gnu.zip`, SHA-256 `4C542496F3127A729458E2A7D7EE2B6CC399F51C2AA233649DC6D72A7F362325`. `scripts/test-package.ps1` printed `Package checks PASS` (`TESTPACKAGE-EXIT 0`) and refreshed `docs/PACKAGE_VERIFICATION.json`.
- Screenshots of the Tutor voice panel at 390 and 1440 px wide, light and dark, for the relay and for Gemini Live, were looked at through the test-user kit (files under `scratch/voice-picker/me/shots`). One defect found that way: the automatic voice label was cut off at 390 px; it was shortened.

What was not verified:

- **No voice was heard through a real Gemini Live session.** The Live picker, the saved voice and the setup message were tested against a stand-in socket that checks only that the setup message carries the chosen name. Whether Google's live service accepts each of the 30 names was not tried.
- **The list of 30 voices is read from the speech generation guide, not from a Live page.** The Live pages say the live model has "30 preset voices" and do not name them, and say the guide's voices differ slightly. If the live service refuses a name the page says so when the session opens. The call that would list the live voices (`GET /v1beta/voices?type=prebuilt`) needs a key and was not made. The place of `voiceName` in the setup message follows the generation config of Google's API reference and was not confirmed by a live session.
- **No real browser voice was listened to and no real Groq studio voice was requested.** Browser voices, their late arrival, speed and pitch were tested with a stand-in speech synthesis; the studio route was tested against a local stand-in service and a mocked route in the browser. The free-plan allowance for Groq speech (10 requests and 100 a day in the table the research read) was not confirmed to belong to the free plan.
- Only headless Microsoft Edge on Windows was used; no screen reader.

## Dictation, 2026-12-02

Built as Study Coach's own feature, modelled on what the Hex dictation app does (hold a key, speak, the text appears at the cursor). No code, asset or program from Hex is installed, called or copied.

Results (gated runs on the lane worktree):

- `cargo +stable-x86_64-pc-windows-msvc fmt --all -- --check`: `FMT-EXIT 0`.
- `cargo clippy --locked --all-targets -- -D warnings`: `CLIPPY-EXIT 0`.
- `cargo test --locked`: `test result: ok. 357 passed; 0 failed` for the library, `TEST-EXIT 0`. The new tests cover the chat-model admission rule, the loopback speech probe (found by its route, GET only, loopback only), a local stand-in server preferred over Groq (no request reaches the Groq stand-in), a local server that fails (reported, nothing sent to Groq), the hint and word fixes (applied, bounded, sent as the `prompt` field), settings validation and persistence, the history (capped at 20, validated, refused when edited by hand, deleted, no key and no audio in the file), the browser-heard text route, and the access guard on every new route.
- `cargo build --locked --release`: `BUILD-EXIT 0`.
- Browser suites, each `exit 0`: home-guide-navigation, quiz-ui, ui-smoke, source-selection, lifecycle-ui, display-resolution, models-meters, first-run, voice-live (21 checks), voice-relay (19), upgrade-e2e (49), dictation (15). A first run of display-resolution found a real defect (the new sound switch was an 18 px target) and was fixed; an earlier crash message from Node's event loop at the end of that run was the same failure being reported.
- `tests/dictation.mjs` uses Edge's fake microphone and answers the clip upload itself. It checks: a short press or a chord does nothing; hold and release inserts at the cursor without losing text and fires the input event; only a selection is replaced; the tutor message, the notes editor and the page finder; double tap locks and one more tap finishes; Esc cancels (also a locked session); no text box gives Copy and Ask this on Home; markup stays plain text in the panel, the box and the history; the microphone button; sounds off; a changed key honoured after a reload; the Voice room responds to the same key with the keyboard in the main window and inside the room; the three motion levels; no sideways scroll and 44 px targets from 360 to 2560 px in both themes.
- Screenshots of the listening panel and the Dictation settings at 390 and 1440 px, light and dark, were looked at (`scratch/dictation/shots`).
- Windows package rebuilt: `dist/StudyCoach-0.3.0-x86_64-pc-windows-gnu.zip`, SHA-256 `408896207E6E0DF253CCD044D53764F3F08439FADB40F875C5B1B12CF740EE16`; `scripts/test-package.ps1` ended `TESTPACKAGE-EXIT 0`.

What was not verified:

- **No real microphone was used.** Edge's fake device produces a test tone; no speech was spoken or recognised.
- **No real local speech server was run.** The probe and the upload were tested against stand-ins. Speaches and LocalAI were not installed, so the real route answers (405 or 422 to a GET), the model names they list and their Windows support are from their pages and search summaries (see docs/PROVIDERS.md), not from a run.
- **No real key was used.** Groq was never called; the clip upload is answered by the test.
- The browser's own recognition path was only run through the service route with a stand-in; no browser recognition was heard.
- The link in the settings to the PROVIDERS section points at the repository's alpha branch and was not opened.
- Only headless Microsoft Edge on Windows; no screen reader.

## What was not verified

- **Only Groq and NVIDIA were called live, and only once.** The automated tests and the browser suites never call a real provider: every cloud path in them runs against local stand-ins and made-up keys. The one live check is the section above. Google Gemini, OpenRouter, Cloudflare, SambaNova, Cohere and OpenAI were not called, so the shape of their model lists, and Cohere's `command-r-plus` name, are unconfirmed. The provider facts in [PROVIDERS.md](PROVIDERS.md) come from documentation read on 2026-12-01 and were not rechecked today.
- **No real limit was hit.** The takeover on a real refusal (a provider saying a limit or the daily allowance is used up) is still unproven against a live service. It is tested only against stand-ins.
- **The voice room is tested against fakes.** There was no real microphone, no real browser speech recognition and no real Gemini Live service. Only Groq speech to text was tried live, with a test tone sent through the dictation route. The Live model name and the token request match Google's pages, but no live session was opened.
- **`tests/live-ui.mjs` was not run.** It is opt-in and makes one real model request with a chosen key file, which this run must not do.
- **The installer on Linux and macOS** and `scripts/package.sh` were not run. The Windows package was built and tested here, and its installer ran only into an isolated folder with no Start menu shortcut.
- **Other browsers and systems.** Only headless Microsoft Edge on Windows was used. Chrome, Firefox, Safari, Linux and macOS were not.
- **Real devices.** The phone and 5K results are from emulated viewports, not from a phone or a 5K screen.
- **Accessibility beyond the suites.** The suites check contrast, focus rings and touch-target size by script. No screen reader was used.
- **Documentation claims** were checked by reading the code and the research reports, not by a separate automated test. The unit tests cover the Conductor's rules, the meter bases and the guard, which the architecture page describes.
