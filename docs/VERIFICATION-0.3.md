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
