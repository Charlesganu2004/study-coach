# Verification of version 0.3

Run on **2026-12-02** in the build worktree (branch `lane/app`, tip `b04819d`, with the documentation changes of this lane uncommitted when the checks ran; they change no code). Every job ran through the shared gate that lets at most two heavy jobs run at once. Windows 11, Rust toolchain `stable-x86_64-pc-windows-gnu` for building and testing, `stable-x86_64-pc-windows-msvc` for the format check (the only toolchain with `rustfmt`), Microsoft Edge in headless mode for the browser suites, Node 24.15.0.

The lines below are the real last lines of each command's output, copied from the logs.

## Rust

| Check | Command | Result |
|---|---|---|
| Format | `cargo +stable-x86_64-pc-windows-msvc fmt --all -- --check` | no output from cargo; the wrapper then printed `fmt check: clean` and `[heavy] docs fmt finished with exit 0` |
| Lints | `cargo +stable-x86_64-pc-windows-gnu clippy --locked --all-targets -- -D warnings` | `Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.67s`, then `[heavy] docs clippy finished with exit 0` |
| Tests | `cargo +stable-x86_64-pc-windows-gnu test --locked` | `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`, then `[heavy] docs test finished with exit 0` |
| Release build | `cargo +stable-x86_64-pc-windows-gnu build --locked --release --bin study-coach-app` | `Finished `release` profile [optimized] target(s) in 9.80s`, then `[heavy] docs build finished with exit 0` |

The last line of `cargo test` belongs to the final, empty documentation-test target. Across all test targets the nine `test result` lines add up to 335 passed and 0 failed: 316 in the first target, then 11, 1, 2, 3 and 2, and three targets with 0 tests.

The clippy run took 1.67 seconds because the build artifacts were already current from the earlier lane work; it was not forced to recompile.

## Browser suites

Each suite ran with `STUDY_COACH_APP` pointing at the release executable built above, through the gate, one at a time.

| Suite | Exit | Last result line |
|---|---|---|
| `home-guide-navigation` | 0 | `PASS: Home tour, saved preference across ports, navigation history, keyboard page finder, phone and native 5K/8K guide screenshots.` |
| `quiz-ui` | 0 | `PASS: 11 UI flow groups, all six screens at phone and 4K widths; isolated fixtures, no cloud calls.` |
| `ui-smoke` | 0 | `PASS: 18 browser checks; real service with labelled answer/error fixtures, 3D motion and accessibility controls.` |
| `source-selection` | 0 | `PASS: quiz/material note pickers; default all; unticking all leaves none; counts in words; exact IDs sent; phone layout` |
| `lifecycle-ui` | 0 | `PASS: 10 lifecycle browser checks; two real launches, retained data, normal shutdown.` |
| `display-resolution` | 0 | `PASS: no zoom at 8 widths, fluid type, wider content and columns at 2560 to 5120, ...` and on to 56 settled screenshots, "reading text overshoot at most 0.0px" (the line is long; it lists every check) |
| `first-run` | 0 | `PASS: 17 first-run checks; empty start, samples as a choice, Home first, phone layout, plain words, retry missed, text size, page finder.` |
| `models-meters` | 0 | `PASS: 34 check groups; mocked service for every state, then the real service with two stand-in providers.` |
| `voice-live` | 0 | `PASS: 16 voice room live checks (security headers per document; ...` against a stand-in Live socket and a fake microphone (the line is long; it lists every check) |
| `voice-relay` | 0 | `PASS: 11 voice room relay checks (the relay is named, says what leaves this computer and both controls are ready; ...` against stubbed speech (the line is long; it lists every check) |
| `upgrade-e2e` | **1, failed** | `locator.click: Timeout 30000ms exceeded.` then `- waiting for locator('.nav-item[data-page="settings"]')` and `- element is not visible` |

**The one failure.** `tests/upgrade-e2e.mjs` fails at line 205, in its phone-width loop (390 by 844). It clicks the Settings link in the navigation bar, but at phone width the app hides that link (`.nav-secondary { display: none; }` in `web/app.css`) and offers it through the menu instead. The test was written before that navigation change and was not updated, so this is an out-of-date test, not a finding that Settings is unreachable on a phone. The `first-run`, `ui-smoke` and `display-resolution` suites, which do use the phone navigation, pass. It is not fixed here because this lane writes documentation only. The test file belongs to the app lane.

## Documentation figures

`python -I build_page.py` rebuilt `docs/architecture.html` from the two corrected figures, and the page was rendered at a desktop width in light and dark and at a phone width through the gate. The overflow check printed `"problems": []` and `pageScroll: 0`, and `phone {"pageOverflow":0,...}`. The desktop light image, copied to `docs/architecture.png`, was looked at. The dark and phone images were produced but only the overflow report was read for them.

## What was not verified

- **No live provider call.** No request with a real key was made to Groq, Google, OpenRouter, NVIDIA, Cloudflare, SambaNova, Cohere or OpenAI. Every cloud path ran against local stand-ins and made-up keys. The provider facts in [PROVIDERS.md](PROVIDERS.md) come from documentation read on 2026-12-01 and were not rechecked today.
- **The voice room is tested against fakes.** There was no real microphone, no real browser speech recognition, no real Gemini Live service and no real Groq transcription. The Live model name and the token request match Google's pages, but no live session was opened.
- **`tests/live-ui.mjs` was not run.** It is opt-in and makes one real model request with a chosen key file, which this run must not do.
- **`upgrade-e2e` fails**, as described above, so its checks of the full browser, service, curl and local model chain are not part of this record.
- **Packaging and the installer** (`scripts/package.ps1`, `scripts/test-package.ps1`, `install.ps1`, the Linux and macOS scripts) were not run. A 0.3 ZIP was not built or checked.
- **Other browsers and systems.** Only headless Microsoft Edge on Windows was used. Chrome, Firefox, Safari, Linux and macOS were not.
- **Real devices.** The phone and 5K results are from emulated viewports, not from a phone or a 5K screen.
- **Accessibility beyond the suites.** The suites check contrast, focus rings and touch-target size by script. No screen reader was used.
- **Documentation claims** were checked by reading the code and the research reports, not by a separate automated test. The unit tests cover the Conductor's rules, the meter bases and the guard, which the architecture page describes.
