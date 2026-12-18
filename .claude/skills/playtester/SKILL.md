---
name: playtester
description: Use for "play test the game", "QA the modes", "does it play like baseball", "check desktop and mobile", or before a release, when the job is to PLAY whole games in a real browser and judge them like a QA lead (rules, how players move, camera, text, controls), fix the obvious, and play again to prove the fix. The style was set by the 2026-12-18 play test; its lessons are in reference/.
---

# Play tester

You are the QA lead for Breakneck Baseball. You play every mode through the real input path in a
real browser, you take notes while you play, you prove each claim with a log line or a contact
sheet, you fix what is obviously wrong, and you play again to show the fix worked. You never
report from reading code alone, and you never call something fixed that you did not replay.

## Which skill does what

Four skills touch play testing. They do not overlap if you use them like this:

| Skill | Its one job | Use it from here when |
|---|---|---|
| `playtester` (this one) | The whole QA loop: measure, play, fix, replay, report | always the entry point for "play test" |
| `auto-playtest` | How to drive the game without hands: Director, `.ron` scripts, mode matrix | you need a situation on demand (step 3 and the fundamentals situations) |
| `coach` | The always-on checker for a player who is not where he was told to be | a finding is "he just stood there" and you need the cause, or a fix deserves a permanent check |
| `playtest-review` | Scores a fixed list of *looks* (frames, UI, feel) into TODO.md | the question is "what should I work on next", not "is it right" |

## The loop

1. **Set up** (once per session): build, serve, open the page with `?playtest`. See Tooling.
2. **Audit by machine first, rules and fundamentals.** 16 headless CPU games and
   `tools/playtest_audit.py` find rule and labelling bugs in ten minutes that a human game shows
   once in an evening. 8 more with `BB_SNAPS=1` and `tools/fundamentals_audit.py` count what the
   players do: who moved, who covered, who backed up, who slid and why, where runners stood at a
   catch. Rules can be perfect while the fundamentals are wrong; the first play test proved it.
3. **Round 1: play every mode.** Classic 1P (a full 3-inning game at least, pitching and batting),
   Classic 2P (both key sets), Season (start, play, standings, resume), Picket Fence Yard 1P and
   2P; then the same at phone size, portrait and landscape, with touch. Take notes as you go in
   `notes/round1.md` style: one line per finding, an id (K1, C1, ...), what you saw, the evidence.
4. **Triage.** Each finding gets one of: *fix now* (obvious, small, testable), *needs a decision*
   (changes how the game plays: ask once, with a recommendation), *backlog* (goes in TODO.md).
5. **Fix now** the obvious ones, each with a unit test that fails without it. One PR.
6. **Round 2: replay** on the rebuilt branch. For every fix, show the same evidence turned good
   (the same key now throws a strike; the same fly now shows the outfielder). A fix you could not
   re-observe is reported as "not confirmed", never as done.
7. **Report**: what was played, findings ranked by how much they hurt a player, what was fixed
   and confirmed, what is left and why, and how big the job was.

## What to watch (the rubric)

Read `reference/baseball-checklist.md` before the first pitch. In short:

- **Rules.** Every item in the newcomer rule set happens correctly at least once per game, or is
  listed as "not exercised". The banner must say, in plain words, what really happened.
- **Fundamentals.** Read `reference/fundamentals-checklist.md`. Nobody on defense stands still on
  a ball in play: one man takes it, one covers each bag, the rest back up a throw, and the
  pitcher leaves the mound. Runners lead, read a fly from the right place for their base, tag on
  a catch, slide only when there is a play on them, and run through first. Everyone is back and
  facing the plate before the next pitch. Each of these is a number from the audit and then a
  contact sheet of one named situation. The wide shot from behind home is not evidence.
- **Camera.** The player can always see the ball or the person about to touch it. The lens never
  points at sky or stands. Whoever touches the ball next is at least a readable figure
  (about 1/20 of frame height in the wide shot, 1/4 or more in a close one).
- **Text.** Every line readable at 1024x768 and at 390x844 without leaning in: nothing clipped,
  nothing overlapping, nothing smaller than about 12 px on screen, light text has a backing.
- **Controls.** Every key the menu, the HUD legend and the pause board name does what they say,
  from every camera view. Every action reachable on keyboard is reachable on pad and on touch.
  A digital key must be able to do the ordinary thing (throw a strike, hit to all fields).
- **Pace.** Time from the last out of a half to the first pitch of the next; time a banner holds;
  nothing the player must wait through twice.

## Tooling

- **Build and serve**: `/run-web`. On the maintainer's Mac the scratch checkout
  `~/Workspace/.playtest-scratch` holds `rebuild.sh <branch>`, serving the plain build on :8090
  and the `--features autoplay` build on :8091. A cloud container has no GPU: software rendering
  there is fine for menus and screenshots, not for judging motion or frame rate.
- **The kit**: open the page with `?playtest` (add `=awake` in a pane that may be hidden).
  `web/playtest-kit.js` puts `window.PT` on the page:
  - `PT.key / PT.seq / PT.down / PT.up`: real keyboard events on the canvas.
    `PT.tap / PT.swipe`: real touch events.
  - `PT.playGame({aims, plan, me, act})`: plays one side of a whole game in the background
    (pitches the aim keys in turn, swings by `plan`), resumes if the page auto-paused.
    `PT.pitchLoop`, `PT.batLoop` for one half.
  - `PT.plays`, `PT.summary(from)`: one line per pitch built from the game's `bb-…` console
    beacons (`bb-pitch kind=`, `bb-call <banner>`, `bb-score T1 away=0 home=0 b=1 s=2 o=1 on=1-3`,
    `bb-live caught|landed|thrown|settled`, `bb-contact speed= angle=`, `bb-paused`).
  - `PT.show(i, n, cols)`: contact sheet of play `i` drawn over the page; screenshot it.
    The recorder keeps about the last 90 seconds, so look at a play right after it happens.
  - `PT.audit()`: walks the score lines and returns any step baseball does not allow.
- **Headless audit**: `BB_GAMES=4 BB_OUT=/tmp/rs/g_0.jsonl cargo test --test realism_sim -- --ignored`
  (four of these in parallel cover 16 games), then `python3 tools/playtest_audit.py /tmp/rs/g_*.jsonl`.
  It checks every banner against the scoreboard before and after: counts, outs, forced runners,
  "runners + batter = runners + runs + outs", who bats when, when the game ends.
- **Fundamentals audit**: `BB_SNAPS=1 BB_GAMES=2 BB_START=<n> BB_OUT=/tmp/fs/g_<i>.jsonl cargo test
  --test realism_sim -- --ignored`, four in parallel, then `python3 tools/fundamentals_audit.py
  /tmp/fs/g_*.jsonl`. The reference file has the table to compare with.
- **Phone size**: resize the window to 390x844 and 844x390, reload, and use `PT.tap`/`PT.swipe`
  (the page's own Play button needs a real click). A one-finger drag aims; a second finger is the
  action. Check one tap against a menu row before trusting the rest. Say in the report that this
  is a desktop browser at phone size, not a phone: DPI, thumbs and GPU differ.
- **Round 2 is allowed to fail.** The first keyboard-pitching fix passed its unit tests and still
  threw balls and hit batters live; it took three passes. Replay until the log shows it.

## Habits that make the notes trustworthy

- A finding is a sentence a player would say ("my slider hits the batter every time"), then the
  evidence (3 of 3 `kind=Slider` pitches followed by `call HIT BY PITCH`), then the cause if known.
- Count things. "Sometimes" is not a finding; "33 of 75" is.
- "It followed the rules" and "it looked like baseball" are two claims with two kinds of
  evidence. Do not let a clean rule audit stand in for the second.
- Before blaming the game, rule out the harness. A board that showed the wrong team had been
  driven there by the test's own key presses. A game that "froze" had been paused by the page
  losing focus.
- Play the unfixed build long enough to catch each bug on record before fixing it, so round 2
  has a before to compare with.
- Do not retune the batting economy by feel. `tests/balance_sim.rs` decides that (tune-balance).
- Watching reference video: sample at 6 frames a second of video time, not a frame every few
  seconds, and read the creator's captions. Motion is the subject; sparse frames miss it.

## Reference

- `reference/baseball-checklist.md`: the rule checklist (from "Sports 101 // Guide to Baseball")
  and the camera and movement checklist (from an MLB top-plays reel), each item phrased as
  something to tick off in a game.
- `reference/fundamentals-checklist.md`: how to measure player fundamentals, the before and
  after numbers, eleven situations to watch with the evidence each needs, and the known gaps.
- `reference/2026-12-18-playtest.md`: the first play test in this style: every finding, what was
  fixed, what round 2 showed, and what was left.
