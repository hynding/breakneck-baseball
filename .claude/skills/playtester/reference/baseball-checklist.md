# Baseball checklist for the play tester

Two reference videos were studied frame by frame (6 frames a second of video time, creator
captions, no audio) on 2026-12-18. What follows is what they teach, phrased as things to tick
off while playing. Real-world numbers belong in `docs/BASEBALL.md`; this file is about what a
player should *see*.

## Part 1. The rules a newcomer is taught ("SPORTS 101 // Guide to Baseball", youtube CRoIlstuE2g, watched in full, 13:24)

Field
- 4 bases, 90 ft apart, run counterclockwise 1st, 2nd, 3rd, home.
- Foul lines at 45 degrees from home; the 90 degree wedge is fair. A ball on the line is fair.
- Infield / outfield split at the grass line; warning track before the wall.
- Mound in the middle, rubber 60 ft 6 in from the plate.

Game shape
- 9 a side; visitors bat the top half, home the bottom half; 9 innings; most runs wins.
- 3 outs flips the half inning; runners left on base are wiped (LOB), next half starts empty.
- Batting order is fixed before the game and cycles.

Plate appearance
- Strike = swing and miss, or taken pitch through the zone (knees to mid torso, over the plate). 3 strikes = out.
- Ball = taken pitch outside the zone. 4 balls = walk to first.
- Hit by pitch = first base.
- Foul with fewer than 2 strikes adds a strike (the pitch-type section shows a foul example).
- Count language: 0-2 favours the pitcher (expect a chase pitch off the plate); 2-0 and 3-1 favour
  the batter (expect a strike); 3-0 batters usually take; 3-2 is a full count and the next pitch is
  the payoff pitch; with 2 outs and a full count forced runners go on the pitch.

Outs in the field
- Ground out: infielder fields, throws to the first baseman who has a foot on the bag before the runner.
- Fly out: caught before it touches the ground.
- Force out: runner compelled to advance, defence touches the base first, no tag needed.
- Tag out: runner off the base touched with the ball (steals, non-forced runners).
- Double play and (rare) triple play come from chained force outs.

Hits
- Batter drops the bat and sprints to first at contact. Safe at first = single; second = double; third = triple.
- Reaching on a fielder's mistake is an error, not a hit.
- Home run: fair ball over the fence in the air; play is dead, batter and all runners score. Bases loaded = grand slam, 4 runs.
- Bunt: bat held out to deaden the ball; used by fast batters or to move runners.

Base running
- One runner per base. A runner behind forces the runner ahead (force play).
- Lead off: a few steps off the base as the pitcher delivers.
- Steal: go for the next base during the delivery; catcher throws, fielder must tag. Video shows SS covering second, slide, "TAGGED OUT" and a "SAFE" variant.
- Foul ball: runners (including one who stole on the pitch) go back.
- Caught fly: runners must tag up (touch the starting base after the catch) before advancing; video shows a runner on third scoring after the catch (sac fly) and a runner doubled off.

Pitch types (speed / movement the game should respect)
- Fastball: straight, hardest, 90 to 100 mph.
- Changeup: same look, 8 to 15 mph slower, some movement.
- Curveball: dives down and to the side; second most common pitch.
- Slider: harder than a curve, sharper late break.
- Sinker (two-seam): drops, produces ground balls.
- Knuckleball: no spin, floats unpredictably. (Not in the game; fine.)

## Presentation ideas worth borrowing (from how the video teaches)
- Every event has a big plain-word label on screen at the moment it happens (SAFE, OUT, FORCE PLAY,
  LEADING OFF, STEAL, TAGGED OUT, TAG UP, LEFT ON BASE, FULL COUNT, PAYOFF PITCH, BASES ARE LOADED, GRAND SLAM).
- Base-running path is drawn as a dashed line on the ground during a steal.
- Hits are shown from a high three-quarter view behind home so all four bases and every runner stay in frame.
- The count is always shown as balls-strikes with outs as lit dots, large and high contrast.

## How this feeds the play test
- Tick each rule above at least once per Classic game from the beacon log (`PT.audit()`), and flag any
  the game never produced (e.g. no tag-up, no error, no bunt) as "not exercised", not as a pass.
- A banner must name what happened in the video's plain words; check banner text against this list.

## Part 2. How real play looks and moves ("MLB | Top Plays Compilation 2025", youtube bzI9PM1fA34, 0:00 to 10:00)

2:20-2:31 play at first held tight (1B, runner, umpire in frame). Next pitch: high-home wide holds ~2 s, then outfield wide (fielders small, ~1.5 s) -> "FLIGHT CAM" replay: 1B stretch tight; infielder (#8) tracked tight 1/2 frame height, throw on the run off one foot.
2:31-2:46 fly to RF corner: 1 frame of CF pitch cam, cut to high wide following ball ~2 s, then push-in on outfielder running at wall (fielder 1/5 frame) -> catch near foul wall; cut ball-track; 2nd angle from behind, fielder against the wall, hold 3 s.
2:46-2:58 slow roller 1B line: high-home 2 s still, pan+zoom to first; tight shot bag w/ runner, pitcher/1B, umpire; hold 2 s after call; replay low angle of diving stop, then ball-follow close-up; player reaction close-up 2 s.
3:00-3:19 CF pitch cam 3 s (pitcher set, windup). Cut to high 3B-side wide; play at third: slide+tag; tight hold ~4 s; catcher reaction shot 2 s; replay 2 other angles 3 s each (side, overhead-ish), umpire in every one.
3:20-3:34 CF cam, grounder: high-home 2 s then whip to first, 1B full stretch; crowd reaction 2.5 s; replay: infielder full-extension dive, throws from knees, ball tracked to 1B.
3:35-3:49 fly ball foul side: wide outfield (ball visible vs scoreboard) continuous zoom-in pan with fielder 3.5 s -> sliding catch at wall; hold on fielder getting up 4 s; slow-mo side profile running catch, fielder fills 1/2 frame.
3:50-4:06 deep fly: wide tracking ~2 s, cut to tighter on wall, outfielder leaps at wall (HR rob); hold on fielder 3 s; pitcher reaction 2 s; 2 replays low angle at wall.
4:06-4:20 CF cam; chopper down 3B line: high-1B-side wide 2 s; tight at first w/ umpire, hold 2 s; then follow runner jogging back; replay ground-level from behind 1B.
Pattern: live = max 2-3 shots (pitch cam, wide, tight on decisive spot). Tight shot always includes ball receiver + runner + umpire. Hold 2-4 s on result before cutting. Replays only after.
4:20-4:36 umpire signal gets its own 2 s shot. Grounder: wide 2 s -> tight at third (head-first slide, tag, umpire). Hold while players get up. Replays: infielder full dive, pops to knees, throw; tag at bag low angle.
4:36-4:55 deep fly: wide 2 s -> tight at the wall, catch on the track; pitcher hands-on-head reaction 2 s; replay wide then close-up on outfielder looking up tracking the ball (eyes on ball whole time).
4:55-5:10 sinking liner: wide infield->outfield 2 s, push in on OF sprinting in/over, full-extension diving catch, slides on belly; 3 replays (tight, tracking, ground-level).
5:10-5:24 comebacker to pitcher: stays on CF cam (no cut!) since play is at the mound; pitcher walks off; replay side-on: glove stab, casual toss.
5:25-5:43 grounder to 3B side: high-home 2 s; cut tight to third baseman throwing; cut to first (out); fielder close-up; replay tracking fielder running full speed across, throw on the run; runner view.
5:43-5:58 grounder 1B side: high-home, pan to first, pitcher covering; 1B smiling reaction; replay from dugout level; dive tag.
6:00-6:16 bunt/roller 3B line: high-home slow zoom, 3B charges barehand, throw on run, falls; tight replay; ground-level runner beating/losing at first with umpire.
Movement cues: fielders never stand still after contact; every one moves (cover base, back up). Fielder decelerates after throw (follow-through steps). Runners run THROUGH first base. Outfielder tracks ball with head up. Catch -> 2-3 jog steps, not a freeze.
6:16-6:30 grounder: high-1B-side wide 2 s, push in to first (runner + 1B + ump); two face reaction shots 1 s each; replay: SS backhand in the hole, plants, long throw (tight, then framed head-to-knee); wide of runner jogging back with score bug.
6:30-6:48 line drive caught by infielder -> double play at 2nd: CF cam variant (lower, off-centre), cut wide infield, 2B/SS converge at bag, runner doubled off; fielder back shot; replay from high-home showing whole infield (all 4 infielders + runner + ump visible).
6:48-7:02 grounder in shadows: wide 2 s, tight on 3B/home line slide; tight follow of fielder jogging off; replay: ball tracked on dirt, foot on bag close-up.
7:02-7:18 grounder to 2B side: high-home 2 s, push to first, 1B/pitcher cover, runner out by a step; replay from behind plate (ump view), then tight infielder dive to glove side, gets to knees.
7:18-7:37 high-home 3 s wide (grounder up middle), fielder ranging; tight first; replay: sliding stop on outfield grass, spin throw; mound-level view of ball passing pitcher; first base stretch.
7:37-7:54 shallow fly: wide 3 s from high home (3 fielders converging, tiny), cut tighter after catch w/ teammate arms up; fielder face shot looking up 3 s (tracking); replay full-extension dive, two fielders nearly collide, one hurdles.
7:55-8:11 routine-looking grounder to SS, tight medium on fielder; face; replay: backhand on outfield grass edge, jump throw.
8:11-8:20 CF cam 3 s; grounder 3B: wide 0.5 s then tight follow on 3B, knee-down backhand, throws from knee; back shot of fielder.
Camera takeaways for the game: (1) at contact wide shot is held about 2 s only, then the camera tightens on whoever will touch the ball next; (2) target is always framed with destination context (wall, bag, umpire); (3) subject height in the tight shot = 1/4 to 1/2 frame; in the wide shot players are small but whole infield is in frame so runners are readable; (4) camera never looks at empty sky/stands.
8:20-8:35 deep fly to RF wall: CF cam, cut to very wide follow 2.5 s (ball vs crowd), tight on outfielder at wall, leaps/crashes into the padding, holds ball up; replay low side-on slow-mo of running leap.
8:35-8:49 grounder: high-home 0.5 s, push to 3B line/first; tight on infielder throwing across the body; face shot.
8:49-9:03 high-home wide ~2 s; DP: tight on 2B pivot (fielder, sliding runner, ump), then whip to first; replay from 1B dugout side showing the whole relay with all 3 fielders in frame.
9:03-9:23 behind-plate high wide (rare); bunt?/play at first from behind 1B; replay ground-level: runner's foot vs 1B's foot at bag; then diving swipe tag at first, ump signal right there; another low replay.
9:23-9:39 foul pop near stands: wide of stands follows ball 5 s (long!), fielder reaches over rail; 2 back shots + face.
9:39-9:58 liner to OF: wide 1 s, tight on OF diving, rolls; walks back; replay: OF ready stance (knees bent, pre-pitch hop), blurred ball track, dive, roll over shoulder.
DONE to 10:00.
Movement checklist from the video (for judging the game): pre-pitch ready hop/crouch by fielders; first step within ~0.2 s of contact; outfielders run with head turned to ball; dive -> slide/roll -> get up (2-3 s recovery); infielders set feet or throw on run with follow-through steps; first baseman stretches toward throw with foot on bag; pitcher covers first on balls to the right side; middle infielders cover second; runner runs through first, slides at 2B/3B/home; umpire positioned at the bag making a visible signal; players react after the play (arms up, glove tap, jog off).
