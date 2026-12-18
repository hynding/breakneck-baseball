# Fundamentals checklist for the play tester

Rules say what the umpire calls. Fundamentals are what the eighteen players do while he is
deciding: who moves, where to, and how they arrive. The 2026-12-18 play test ticked "movement
looks fine" from a camera behind home plate and was wrong: every runner slid into every base,
outfielders stood still on 60% of balls in play, nobody backed up a throw, and the runner on
third wandered halfway home on fly balls. None of it broke a rule, so the rule audit was clean.

So fundamentals are measured, then watched. Never tick an item from the wide shot alone.

## How to measure (ten minutes, no browser)

```sh
mkdir -p /tmp/fs
for i in 0 1 2 3; do
  BB_SNAPS=1 BB_GAMES=2 BB_START=$((i*2)) BB_OUT=/tmp/fs/g_$i.jsonl \
    cargo test --test realism_sim -- --ignored &
done; wait
python3 tools/fundamentals_audit.py /tmp/fs/g_*.jsonl
```

`BB_SNAPS` adds ten records a second while the ball is live: every fielder's spot and clip, every
runner's base, spot and clip, and the ball. `tools/fundamentals_audit.py` turns eight games
(about 480 balls in play) into the numbers below. Keep the output next to the report: the next
play test compares against it.

## The numbers, and what they were

| What | Before (15d21b3) | After the first fundamentals pass | A real team |
|---|---|---|---|
| Outfielders who move on a ball in play | 36 to 44% | 95% | all of them, every time |
| Fielders standing still per play | 3.2 | 1.2 | 0 (the catcher with a runner on third is the exception) |
| First base covered | 95% | 95% | always |
| Third covered when a runner can go there | 89% | 86% | always |
| Throws to first with a backup in place or coming | 0% | 28% | most |
| Throws of 45 m or more with a cutoff man lined up | 17% | 32% | always |
| Slides with no throw to that bag | 88 | 0 | 0 |
| Slides into first by the batter | 79 | 0 | 0 (rare dive to avoid a tag) |
| Runner on third on the bag when a fly is caught, under two outs | 3 of 8 | 7 of 9 | always |
| Fielders not back at their spot when the next pitch is thrown | 197 of 1,847 pitches | 8 of 1,989 | 0 |
| Lead off first at release | 2.0 m | 3.1 m (second pass, Steve said yes) | 3.2 to 3.5 m |
| Lead off second / third at release | 2.0 m / 0.1 m | 4.7 m / 2.3 m | longer at second, short at third |
| Extra lead taken with the pitch | 0.3 m | 1.8 m | a couple of shuffles |

## Situations to watch, one at a time

Set each one up with the Director or a `.ron` script (auto-playtest skill), or wait for it in a
CPU game and pull the contact sheet with `PT.show` right after. For each, the tick needs the
evidence named, not an impression.

1. **Grounder to short, nobody on.** 1B is on the bag before the throw. The catcher runs down
   the first-base line. RF comes in toward the line behind first. The pitcher takes a few steps
   toward the ball. The batter runs through first and does not slide. *Evidence:* a contact sheet
   with all of C, 1B, RF and P in different places from the frame at contact.
2. **Grounder to the right side.** The pitcher breaks toward first. 2B or 1B takes the ball and
   the other one has the bag.
3. **Grounder, man on first.** SS or 2B is on second before the throw, the runner slides into
   second, the batter does not slide into first. *Evidence:* `Slide` clip on the runner, and the
   audit's "play on him" count.
4. **Single to the outfield, man on second.** The runner rounds third; the throw comes home; an
   infielder is between the outfielder and the plate; the catcher is on the plate; the runner
   slides at the plate if the throw beat or nearly beat him; the batter takes first standing.
5. **Fly to the outfield, man on third, under two outs.** The runner goes back to the bag and is
   on it at the catch, then breaks. The catcher stays home. *Evidence:* the audit's tag table.
6. **Fly to the outfield, man on first.** He goes about halfway, comes back on the catch, goes on
   if it drops.
7. **Two outs, anything hit.** Every runner is running at contact.
8. **Steal of second.** A lead before the pitch, a break on first movement, a middle infielder on
   the bag, a slide, the other middle infielder behind the bag.
9. **Ball in the gap.** Two outfielders converge, one takes it and the other gets behind him. A
   middle infielder goes out toward the ball as the relay man.
10. **Between pitches.** Every fielder is back at his spot and facing the plate before the
    windup. The pitcher is on the rubber. Runners are on or just off their bags.
11. **After the third out.** Nobody keeps running a play that is over.

## Known gaps (2026-12-18), so nobody re-finds them as news

- No relay: an outfielder throws 90 m to a bag on his own. A cutoff man is in line only when
  the cover assignment happens to put one there.
- Backups are positioning only. A throwing error sails past the bag, but nobody is scripted to
  run it down from the backup spot.
- Leads were fixed in a second pass (3.3 m normal, pickoff line 4.7 m, full stretch 5.6 m, every
  runner leads, 2 m secondary lead). The whole scale moved out together and
  `RUNNER_OVERHEAD_SECS` took up the difference, so the steal race did not change; the N=100
  balance sim passed untouched. Move them again only the same way.
- A runner forced at second is called out about 3 m short and peels off without sliding.
- The Coach has no check for any of these. A new Coach check is the right home for one that
  should never regress (coach skill, "Adding a check").
