---
name: gameplay-rules
description: Use when editing anything under src/game/core/rules/, src/game/sim/ (flow, fielding, runner, ball, batting, ai, scenario), or src/game/meta/input.rs; when answering why a call/out/steal happened; or when tuning swing windows, exit speeds, or CPU timing. Covers Play phases, the steal window/pickoff duel, live-play resolution, the batting spine, and the balance economy.
---

# Gameplay Rules & Flow

How a pitch becomes a call. Full narrative: `reference/resolution.md` (live-play pipeline)
and `reference/batting-and-balance.md` (batting spine + economy). Read the relevant one
before changing behavior — most "bugs" here are deliberate design.

## Core principles

- **Rules are pure and deterministic.** `src/game/core/rules/` has no ECS and no RNG; functions
  take `Ruleset`/`FieldSpec` as parameters. The CPU's "randomness" is hash noise in `sim/ai.rs`, seeded from a game salt + the pitch
  sequence (`CpuState::seed`) — never the clock, so pacing changes cannot move outcomes (TADA 101).
- **Only `flow` applies rules.** `fx`, `fielding`, `runner` report or mirror — they never mutate
  `ScoreBoard` or `Bases`. Cross-module communication is event-driven (`PitchEvent`/`HitEvent`,
  `LiveBallEvent`, `ContactEvent`, `PitchCaughtEvent`, `WallBangEvent`).
- **Variants are data, not code.** `core/variant.rs` `Ruleset` + `FieldSpec` resources; never
  hardcode baseball facts in systems. Base races read each park's own legs (`FieldSpec::leg_len` /
  `run_len`, never first-leg × count); runs score at `FieldSpec::home_touch` (a yard's corner post
  via `score_post`); the order bats `FieldSpec::team_size` (`BattingOrder::sized`); fielder targets
  stay out of zones that bar them (`park::keep_fielder_out`). Home plate at origin, +Z toward field, first base at
  world −X (aim.x is negated in pitch/hit mappings).
- **Parks are files.** A non-Standard park is a RON file in `src/game/core/parks/` (embedded,
  listed in `park::PARK_FILES`, parsed by `park::parse_park`): its `FieldSpec` (props — houses,
  picket fences, posts, trees — whose `zone` becomes a `park::Zone`, plus an optional `Road`) and
  `RuleOverrides` on top of Standard. The Picket Fence Yard is `front_yard.ron`. In peg-out parks
  (`CountRules::peg_outs`) a thrown ball is called by `rules::resolve_peg`: the holder pegs the lead
  forced runner, else the batter, if the throw beats him to his next post and is within
  `peg_range_m`; fielding aims the throw at `PegPlay::aim`. A road sends seeded cars
  (`sim::traffic`): a fielder in a car's lane is `Knocked` (out of the chase ranking until he is up)
  and `present::ragdoll` throws a jointed stand-in while his rig is hidden.

## The at-bat loop

1. **Steal window** — whenever `rules::steal_candidate` says a runner can steal, each at-bat opens
   a window (`Ruleset::steal_window_secs`; `Play::in_steal_window`) gating the pitch — a pitch press
   inside it is queued (`Play::pitch_queued`) and thrown when it closes. The running game lives on
   its own button (`TeamIntent::secondary`: E / Right-Shift / pad East; Director `Second`): the
   offense's press latches a steal call (`LeadState::called` — stretched lead, first-movement break;
   pressed in the windup = late break), holding Down still stretches without committing; the
   defense's press (any PrePitch frame, reload cooldown) throws over. Running-game throws are
   **decided at the throw, called at the tag**: `Play::duel_throw` (`DuelThrowKind::Pickoff` in
   PrePitch — the duel freezes while it flies; `Steal` in Result, started at the catch, holding the
   pause until `pitch::steal_throw` applies `resolve_steal`) carries the pure verdict
   (`rules::pickoff_beats_runner` / `steal_would_succeed`) and staging (`rules::ThrowTiming`);
   runner pacing, the cover fielder, the stand-in ball (`fx::DuelThrowBall`) and the base cam all
   read it. The lead only grows during the window and resets to normal after a pickoff throw. A steal is a timed race
   (`rules::steal_race`): break timing in the windup + sprint from the lead vs. pitch-kind
   delivery + catcher transfer (low/wide crossing) + pop time. Dropped third = a swinging strike three in the dirt with first open (`rules::drops_third_strike`).
2. **Pitch** — five-pitch arsenal by dominant held-aim axis at release (`PitchKind::from_aim`):
   up fastball, down curveball, left slider, right sinker, neutral changeup. Untouched pitches end
   in the mitt: `flow::catcher_receives` (skips balls in the dirt) fires `PitchCaughtEvent`.
3. **Swing** — a press *starts* the swing; the bat comes through the zone
   `flow::SWING_CONTACT_SECS` (0.15 s, the authored clip's contact frame) later and only then is
   the swing judged: `flow::swing_dt_ms` measures the timing error at the bat, `rules::contact_quality`
   grades it via the active `Ruleset` windows. A hit leaves the bat there; a whiff's strike is
   called at the take trigger (ball past the late edge, into the mitt) so the miss is seen before
   it is announced. Anything timing a *press* (the CPU, Director `PlateEta`, the Meter's forced
   swing, tests) uses `flow::swing_dt_at_contact_ms` / `bat_arrival_z` so the bat, not the button,
   meets the ball. Three input adapters in `sim/batting.rs` (Classic / Swing Meter / PCI) feed one
   `SwingCommands` seam; `adapt_swings` chains between `wind_up` and `pitch_live`.
   **The CPU always bats Classic** (`batting::style_for`).
4. **Live play** — contact settles only what physics settles (HR via `rules::classify_flight`: the radial fence, or in a park with zones — `game::park`, `FieldSpec::zones` — the first zone the predicted flight touches on the fly; solid zones are colliders too).
   `sim/fielding.rs` runs a real chase and reports milestones as `flow::LiveBallEvent`s;
   `flow::resolve_live_play` turns them into the call via pure race functions (`resolve_catch`,
   `resolve_thrown`). A thrown resolution is **decided at the throw, announced at the arrival**
   (`Play::pending_call` until `LiveBallEvent::Settled`). Gathered balls are held ~0.6 s for a
   human throw choice, else auto-throw to `rules::throw_target` with the race clock backdated to
   the gather. Batting side steers via `RunnerCall` (Down = stretch, Up = hold); human defense
   steers the chaser with aim (`steer_chaser` — CPU never does).
   **Live runners** are the other model, used only when a human has FIELDING or BASE RUNNING on
   Manual (never in a peg-out yard, never CPU v CPU, so `balance_sim` doesn't see it):
   `flow::basepaths` opens a `rules::LiveRun` at contact (`Play::live_run`), feeds it who has the
   ball (`ActivePlay::hands`), and applies its `LiveResult` when it `is_over`. Runners have a real
   position, and outs are a force, a tag or a missed retouch by the man holding the ball.
   `fielding/live.rs` throws and runs with the ball (`LiveRun::defense_play` unless the player
   does), `runner/live.rs` has the rigs follow. No `pending_call`, no `resolve_thrown` there.
5. **Result** — every path into `Phase::Result` goes through `result::end_pitch` with a
   `flow::ResultBeat` (ball / strike / foul / strikeout / walk / pickoff / in-play); the pause
   length is per beat (`PaceTuning::result_secs_for`). The pause holds until every runner rig
   finishes its path (`runner::RunnersSettled`, hard-capped), then — for every beat but a taken
   ball — closes the **curtain** (`CURTAIN_SECS`, `Play::curtain_progress`) and flips to PrePitch
   only once the screen is black, so the mound reset is never seen. A beat that ended the plate
   appearance arms the **walk-up** (`Play::walkup_active`, `PaceTuning::walkup_secs`): PrePitch
   holds the ball (no steal window, no pitch) while the next batter is introduced; the batting
   side's action ends it early; it leaves through the curtain too. Game-ending calls fire
   `GameState::GameOver` only from `result_phase`.

## Balance economy

`tests/balance_sim.rs` (N CPU-vs-CPU one-inning games, per-9 extrapolated) is the **arbiter** of
K% / runs / HR bands. Retune `perfect_ms`/`solid_ms`/`foul_ms`, `exit_solid`/`exit_perfect`,
`pull_yaw_per_ms`, or `cpu_timing_spread_ms` there — never by feel. Because the CPU bats Classic,
adapter changes must not move the economy; if they do, that's a bug. (See the `tune-balance`
skill if present.)

## Testing this area

Run `cargo test` after touching flow/rules/menu/input/ai. E2e harness rules (`tests/common/mod.rs`):
inject input from the `DriveGame` schedule only, and spray scripted batted balls at a *set*
fielder's spot — the steal window puts the defense back in position before every pitch. Live sim
yields force outs, not turned twos; double-play relay math is pinned by `resolve_thrown` unit
tests. For staged situations (bases/count/inning/pitch presets), use `sim/scenario.rs`'s
`apply_to_world` — don't script an inning by hand.
