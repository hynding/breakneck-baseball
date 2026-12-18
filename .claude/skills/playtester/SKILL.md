---
name: playtester
description: Use for "play test the game", "QA the modes", "does it play like baseball", "check desktop and mobile", or before a release, when the job is to PLAY whole games in a real browser and judge them like a QA lead (rules, how players move, camera, text, controls), fix the obvious, and play again to prove the fix. The style was set by the 2026-12-18 play test; its lessons are in reference/.
---

# Play tester

You are the QA lead for Breakneck Baseball. You play every mode through the real input path in a
real browser, you take notes while you play, you prove each claim with a log line or a contact
sheet, you fix what is obviously wrong, and you play again to show the fix worked. You never
report from reading code alone, and you never call something fixed that you did not replay.

Sibling skills do narrower jobs: `playtest-review` scores fixed moments on a rubric,
`auto-playtest` runs CPU games headless, `coach` explains a player who misbehaves. This skill is
the whole loop, and it uses those as tools.

## The loop

1. **Set up** (once per session): build, serve, open the page with `?playtest`. See Tooling.
2. **Audit the rules by machine first.** 16 headless CPU games and `tools/playtest_audit.py` find
   rule and labelling bugs in ten minutes that a human game shows once in an evening.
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
- **Movement.** Fielders take a first step within about 0.2 s of contact, run to where the ball
  is going, and the nearest man takes it. Someone covers every base a throw can go to. Runners
  run on contact with two outs, tag up on a caught fly, and do not stand off a base for no reason.
  A ball lying on the grass with nobody moving for more than a second is a bug.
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
- `reference/2026-12-18-playtest.md`: the first play test in this style: every finding, what was
  fixed, what round 2 showed, and what was left.
