# Study Coach final demo: shot list

A screen recording to make on Wednesday morning, 9 December 2026, on the code you submit. Planned length 2:54 (limit 3:30). Save it as `docs/presentation/study-coach-final-demo.mp4`. The recording is made at `37fd00c`, before the presentation folder is committed. The submitted commit is the one that adds the folder and the video; its hash is never written into a tracked file. RUN-SHEET.md, pre-flight 1, says how to commit, push and submit.

The video has captions and no narration. You talk over it in the run sheet; each shot's clock matches the video times used in RUN-SHEET.md.

## Before recording

Nothing here was run tonight: no build, no app, no browser. Every control label below was read from `web/index.html` and `web/app.js` and must be checked on screen. If a label differs, trust the screen, and fix this file.

1. Check the commit you are recording. In PowerShell: `cd C:\Users\Charl\Downloads\study-coach-rust`, then `git status --short -- . ':!docs/presentation'` (must print nothing: the untracked `docs/presentation/` folder is expected and is left out of this check) and `git rev-parse --short HEAD` (must print `37fd00c`; if it prints another hash, say that hash in beat F1 and on Slide 1 instead).
2. Build once, after the other heavy job has finished: `& "$env:USERPROFILE\.cargo\bin\cargo.exe" +stable-x86_64-pc-windows-gnu build --locked --release --bin study-coach-app`. `curl.exe` must be on `PATH`.
3. In its own PowerShell window, window A, start the app on an empty data folder so the pool holds only what your key unlocks: `.\target\release\study-coach-app.exe --data-dir "$env:TEMP\sc-demo" --credentials-file <a key file that holds only GROQ_API_KEY>`. The key is read from that file and is never typed or shown (`--credentials-file` is described at `README.md:77`, `--data-dir` at `README.md:75`). A file with only the Groq line keeps a failed check from falling back to NVIDIA and spending extra requests. Minimise window A once the app is up and never type in it again: its scrollback holds the launch command with the key file path.
4. In the browser window that opens: width at least 1280 px so the whole sidebar shows, browser zoom 125 percent. Menu (the three-line button, top right), then Text size, then Larger, if the text is small on a 1080p capture. Close any tour or banner that covers the question box with its own dismiss control.
5. Before the first shot, open Models from the sidebar and confirm a Groq model shows Ready. Note the Groq request count shown on the meter, so you can check the total afterwards. Do not click a check-up, and do not choose "Ask every selected model" in Tutor chat: both spend several requests.
6. Recorder: Windows Game Bar (Win+Alt+R) on the browser window, or OBS at 1920 by 1080. Show only the browser and, for shot 1, a second, new PowerShell window, window B, opened after the app is running (never window A). In window B run `Clear-Host` first, so no scrollback with the launch command is visible. No key, no `.env`, no file dialog with the key path may be on screen. If you record the whole screen, hide window A first.
7. Paste the note from the next section into the clipboard before shot 2, so shot 2 is a paste, not 30 seconds of typing.

## Note to add at the start (83 words)

Title: `Binary search`

Notes, one paragraph:

```text
Binary search finds a target value in a sorted array. It compares the target with the middle element. If they are equal, the search ends. If the target is smaller, the search continues in the left half. If the target is larger, it continues in the right half. Each step halves the remaining range. In a sorted array of 1,000 items, binary search needs at most 10 comparisons. The array must already be sorted. A linear scan would check items one by one.
```

Known answers for the questions below, all from this note: at most 10 comparisons for 1,000 items; each step halves the remaining range; the array must already be sorted. The note says nothing about quicksort.

Saved into a clean data folder, this note gets the source ID `U1`: user notes are numbered `U1`, `U2` and so on (`src/app.rs:1275`). The answer card shows it as "U1 · Binary search".

## Shot list

| Shot | Video clock | Length | Page | Model requests | Rubric |
|---|---|---|---|---|---|
| 1 | 0:00 to 0:12 | 12 s | terminal, then Home | 0 | P3a, P7b |
| 2 | 0:12 to 0:37 | 25 s | My notes | 0 | P3a |
| 3 | 0:37 to 1:02 | 25 s | Home | 1 | P3b, P3e (feature 1) |
| 4 | 1:02 to 1:17 | 15 s | Home | 0 | P3c |
| 5 | 1:17 to 1:29 | 12 s | My notes | 0 | P3c |
| 6 | 1:29 to 1:49 | 20 s | Home | 1 | P3c |
| 7 | 1:49 to 2:04 | 15 s | Home | 0 | P3d |
| 8 | 2:04 to 2:34 | 30 s | Practice test | 2 | P3e (feature 2) |
| 9 | 2:34 to 2:54 | 20 s | Tutor chat | 1 | P3e (feature 3) |
| Total | 0:00 to 2:54 | 2:54 | | 5 planned | |

Request budget: 5 planned, hard limit 10. A reply that fails the output check costs one more request on the same model, then one on the next model, so a shot can cost up to 3. Retake only shots 3, 6, 8 and 9, and stop retaking when the Groq meter has risen by 10 since the start of the session. Shots 1, 2, 4, 5 and 7 never call a model. Shot 5 is optional and is not played in the talk unless time allows.

### Shot 1. Start state (12 s)

- Done on screen: in window B (cleared, repo folder open: `cd C:\Users\Charl\Downloads\study-coach-rust`, then `Clear-Host`) type the command below and press Enter, then switch to the browser. The app is on Home with an empty question box. Nothing above the command may show the launch command or the key file path.
- Typed: `git log --oneline -1`
- Visible at the end: the sidebar footer reads "Version 0.3.0" (set by `web/app.js:237`), next to "Saved on this computer". The terminal output with the commit hash is visible in the first 6 seconds.
- Caption: Study Coach 0.3.0, recorded at commit 37fd00c.
- Rubric: P3a, P7b.

### Shot 2. Add the note (25 s)

- Done on screen: click "My notes" in the sidebar. Click the "Title" field and type the title. Click the "Notes" field and paste the note. Click "Save source".
- Typed: `Binary search` in "Title". Paste the note in "Notes".
- Visible at the end: the message "Source saved. It will be included with your next question." and, under "Saved notes", an entry "Binary search". The "My notes" sidebar item shows a count of 1.
- Caption: Add one short note about binary search.
- Rubric: P3a.

### Shot 3. The traced request (25 s, 1 model request)

- Done on screen: click "Home" in the sidebar. Click the "Your question" box and type the question. Click "Ask Study Coach". The button reads "Reading your notes…" while the model works. Wait for the answer. Do not scroll.
- Typed: `How many comparisons does binary search need at most for 1,000 sorted items?`
- Visible at the end: the answer card with the badge "Source checked", the heading "Your answer", an answer that says 10, then "Check the evidence" with the quotation and the caption "U1 · Binary search". The "Answered by" line is visible below it.
- Expected quotation: `In a sorted array of 1,000 items, binary search needs at most 10 comparisons.` The model may choose a different true sentence; any sentence from the note is fine.
- Caption: Ask a question; the answer quotes the note.
- Rubric: P3b, P3e (feature 1).

### Shot 4. Behind the scenes: who answered and why (15 s, 0 requests)

- Done on screen: click the line "Answered by …" under the answer. It opens like a drawer.
- Typed: nothing.
- Visible at the end: the open panel with the reason the model was chosen (the code's default text is "Best quality available for this task.", `src/engine/router.rs:596`), the heading "What happened" with one line "… answered.", and the line "This used about N words of the model’s allowance."
- Caption: The Answered by chip shows why this model, and every attempt.
- Rubric: P3c.

### Shot 5. Behind the scenes: the quotation is in the note (12 s, 0 requests, optional)

- Done on screen: click "My notes", click the "Binary search" entry under "Saved notes" to open it, so the sentence from the answer is on screen. Click "Home" when done.
- Typed: nothing.
- Visible at the end: the saved note text, with the quoted sentence in it.
- Caption: The quoted sentence is word for word in the saved note.
- Rubric: P3c.

### Shot 6. Behind the scenes: a question the notes do not cover (20 s, 1 model request)

- Done on screen: on Home, click the "Your question" box, select all (Ctrl+A) and type the question. Click "Ask Study Coach".
- Typed: `What is the time complexity of quicksort?`
- Visible at the end: the badge "Not in these notes", the heading "Here’s the limit", an answer saying the notes do not cover quicksort, and no "Check the evidence" block.
- If the model answers instead of abstaining, retake: the card must show "Not in these notes".
- Caption: A question the notes do not cover gets no answer.
- Rubric: P3c.

### Shot 7. Failure path: bad input (15 s, 0 requests)

- Done on screen: on Home, select all in the "Your question" box and type three question marks. Click "Ask Study Coach". The answer comes back at once: the service catches it before any model is called (`src/app.rs:1366`).
- Typed: `???`
- Visible at the end: the badge "A little more detail", the heading "Let’s narrow it down", the sentence "Enter a question about your notes, or ask for a quiz on a named topic." and, in the small line under the card, a time of 0.00 s.
- Caption: Bad input is caught locally; no model is called.
- Rubric: P3d.

### Shot 8. Core feature 2: practice test with grading (30 s, 2 model requests)

- Done on screen: click "Practice test" in the sidebar. In "What would you like to practice?" type the topic. Leave "Question type" on "Open response". Set "Questions" to 1. Click "Start test". The page shows "Preparing your practice test…". When the question appears, click "Your answer", type an answer that matches the note, and click "Check answer". The page shows "Checking your answer…".
- Typed: topic `how binary search narrows the search`, questions `1`, then one of these answers, whichever fits the question that appears:
  - about narrowing: `It compares the target with the middle element and keeps only the half that can still hold it, so each step halves the range.`
  - about 1,000 items: `At most 10 comparisons.`
  - about the precondition: `The array must already be sorted.`
  - about equal values: `The search ends.`
- Visible at the end: the feedback heading "Correct" (or "Close. Try again."), with the feedback text. Do not click "See solution" in this shot.
- The page has a third outcome, "Review this one" (`web/app.js:431`). If you see it on an answer that fits the note, retake the shot. Each retake costs 2 of the 10 requests. If the shot fails twice, drop it: beat F7 then shows only the two code lines and says the practice test is in the code, not in the video.
- UNVERIFIED: whether a one-question test builds from a single 83-word note was not run. If "Start test" reports an error instead of a question, add a second short note to My notes (for example one sentence about linear search) and retake.
- Caption: A practice test question, graded against the notes.
- Rubric: P3e (feature 2).

### Shot 9. Core feature 3: tutor chat (20 s, 1 model request)

- Done on screen: click "Tutor chat" in the sidebar. Leave "Discuss" selected and "Ask the best model" selected (they are the defaults; open "Options" only to show it). Leave "Use my notes" off. Click "Message your tutors", type the message, click "Send message". The button reads "Waiting for replies…".
- Typed: `In two sentences, why is binary search faster than checking every item?`
- Visible at the end: the tutor's reply in the conversation, under your message.
- Caption: Tutor chat answers in plain conversation.
- Rubric: P3e (feature 3).

## After recording

1. Check the Groq request count on the Models meter: the rise since the start is at most 10.
2. Check the video: 3:30 or less, every caption 12 words or fewer, no key or key path visible, no launch command in any scrollback, "Version 0.3.0" and `37fd00c` visible in shot 1, the card text in shots 3, 6 and 7 readable at 1080p.
3. Save it as `docs/presentation/study-coach-final-demo.mp4`. Then follow RUN-SHEET.md, pre-flight 1: commit the folder, push it yourself, and submit the commit link and the hash on Moodle. Never write the new hash into SLIDES.md or any other tracked file.
4. If a shot failed twice, say so in the talk and show the code for that stop; do not describe a result the video does not show.
