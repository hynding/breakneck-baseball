---
name: auto-playtest
description: Use for "playtest", "run a game automatically", "verify 2 player", "test PCI/Meter/Classic", attract mode, or when adding an input device or batting adapter. Covers the Director (scripted/CPU control of every player slot), the mode matrix, .ron scripts, and headless vs native vs wasm self-driving runs with the Coach watching.
---

# Automated playtesting

> This skill is the *how to drive the game without hands*. The QA loop that decides what to
> drive and what counts as a finding is the `playtester` skill.

The **Director** (`src/game/sim/director.rs`, facade `game::director`) is the
one synthetic-input seam. It writes `Intents` in the `DriveGame` schedule —
after the input plugin's `PreUpdate` clear, before `Update` — identically
headless, native windowed, and wasm. Absent the `Director` resource it is
completely inert.

**The covering rule**: any new control mechanism (input device, batting
adapter, control scheme) must route through `Intents` → the batting
adapters' `SwingCommands`. Do that and the Director — and every script and
matrix cell — covers it automatically. A mechanism that bypasses `Intents`
is untestable here and violates the seam; don't build one.

## Policies

`Director { home, away }`, one `Policy` per slot:

- `Human` — real input passes through (default).
- `Cpu` — the slot's `InputSource` is routed to the existing AI (attract
  mode). CPU slots always bat Classic — `batting::style_for` — regardless
  of settings; `tests/e2e/matrix.rs::cpu_vs_cpu_ignores_style` pins this.
- `Scripted(script)` — a data script drives the slot. Scripted slots stay
  keyboard-sourced (pseudo-human), so the configured batting style applies.

## Scripts

Data, not closures: `.ron` files in `tests/scripts/`, embedded into the
binary (works on wasm) and loaded by name with `director::script("name")`.
Built-ins: `balanced` (pitch + dead-red swing), `take-all` (strikeout
mill), `steal-artist` (lead-stretch + send + swing).

Vocabulary (see `director.rs` for the full enums):

- **Conditions**: `Phase(...)`, `OnOffense`/`OnDefense`, `InStealWindow`,
  `PlateEta(early_ms)` (the live pitch's signed timing error has reached
  `-early_ms` — fires the first frame it holds), `BallGathered`,
  `PhaseElapsed(at_least)`, and `All`/`Any`/`Not`.
- **Actions**: `Aim(x, y)`, `Press` (raw edge), `HoldPress` (raw level),
  `ThrowTo(First|Second|Third|Home)` (once per play, while gathered), and
  `Swing` — the style-aware commit: the director synthesizes a press
  (Classic/PCI) or a load-and-release (Swing Meter); `adapt_swings` still
  grades it. Write `Swing`, never a style-specific pattern, and one script
  covers all three styles.

Reactive rules are what play baseball; `steps` (timed intents) exist only
for boot choreography. To add a script: write the `.ron`, register it in
`BUILTIN_SCRIPTS`, and the `every_builtin_script_parses` unit test covers
parsing.

## The mode matrix

`tests/e2e/matrix.rs`: {1P vs CPU, 2P} × {Classic, Meter, PCI} + one
CPU-vs-CPU cell, each a short `balanced`-scripted game asserting progress,
a judged swing, and **zero Coach violations**. ~37 s wall for all seven
cells — runs on every `cargo test`, not `#[ignore]`d. The harness seam is
`common::start_matrix_game(app, mode, style, script)`.

Headless conventions still apply (`tests/common/mod.rs`): inject from
`DriveGame` only (the schedule now lives in the game and the harness
re-exports it), `JuiceDisabled` stays inserted, 240 Hz virtual time.

**Determinism**: the CPU's "randomness" is hash noise keyed on a per-game
salt (the virtual clock at game start) plus the pitch sequence
(`CpuState::seed` in `sim/ai.rs`), so pacing changes don't reshuffle
outcomes. The harness steps time manually, which fixes the salt — runs are
reproducible without a seed as long as the schedule order is fixed. `deterministic_headless_app()` pins single-threaded
execution for frame-for-frame reproducibility (the balance sim uses it);
the default multi-threaded harness is reproducible in outcome but may
jitter on ambiguous system orderings.

## Visual runs (`--features autoplay`)

A separate additive feature (not folded into `dev`, whose dylib linking it
doesn't want). The game drives itself: menus scripted (1 to start, Enter
past game-over — an endless attract loop), slots handed to the Director
(default CPU vs CPU), Coach on. Findings stream as `COACH_FINDING {json}`
lines; the report persists every ~10 s and finally at game end.

Native watched run:

```sh
cargo run --features autoplay                      # attract mode, watch it play
BREAKNECK_AUTOPLAY_SCRIPT=balanced \               # script Home vs the CPU
BREAKNECK_AUTOPLAY_INNINGS=1 \                     # short game
BREAKNECK_AUTOPLAY_ONCE=1 \                        # exit after the report
BREAKNECK_COACH_REPORT=coach-report.json \
  cargo run --features autoplay
```

Findings → stderr; `coach-report.json` → cwd (or the env path).

Browser run (extends the `run-web` flow):

```sh
cargo build --target wasm32-unknown-unknown --features autoplay
wasm-bindgen --out-dir web/out --target web target/wasm32-unknown-unknown/debug/breakneck-baseball.wasm
python3 -m http.server --directory web 8080
```

Load it with the Chrome DevTools tooling, **click the canvas first** (audio
needs a user gesture), and watch the console: `bb-state menu/playing`,
`bb-first-pitch`, `bb-contact speed=… angle=…` (one per batted ball, to time
screenshots of a fly), `COACH_FINDING …`. The native env switches ride the URL
on wasm — `?innings=1&script=balanced` plays a one-inning game with Home
scripted (omit both for the 9-inning CPU-vs-CPU attract loop). Pull the
report any time from `localStorage.getItem('bb-coach-report')` (flushed
every ~10 s; the `COACH_REPORT` console line lands at game end);
screenshot at findings and at the `playtest-review` skill's moment list.
Screenshots/reports go under `playtest-artifacts/` (gitignored).

## Comparing runs (the report as data)

Beside the Coach `counts`/`recent`, every autoplay report carries:

- `game` — `runs` {home, away}, `inning`, `top_of_inning`, `contact` (swing grades by
  `ContactQuality`), `home_runs_hit`, `fair_live`, `foul_live`;
- `frames` — `count`, `p50_ms`/`p95_ms`/`p99_ms` (whole-ms buckets, saturating at 100),
  `over_100ms`, `max_ms`: real frame times while `Playing`.

Both reset at every game start, so an attract loop reports per game. Keep a report from
`main` as the baseline and diff the summaries instead of eyeballing two runs:

```sh
jq -S '{game, frames, counts}' baseline.json > /tmp/a.json
jq -S '{game, frames, counts}' coach-report.json > /tmp/b.json
diff /tmp/a.json /tmp/b.json
```

Native and wasm runs step on the real clock, so `game` differs run to run. Read it as a
sanity check (contact mix shifted? runs collapsed to 0–0?), not an exact match;
`balance_sim` stays the economy arbiter. A `frames.p95_ms` jump on the same machine and
build profile is a real performance regression; hand it to the `bevy-perf` skill. In a cloud
container there is no display for a native window, so run the wasm build in the
pre-installed headless Chromium (Playwright, `--enable-unsafe-swiftshader`) and read
`localStorage['bb-coach-report']`. Software WebGL2 there is very slow. Measured 2026-10-09
on the 4-core container: ~1 frame per 0.1–1.8 s, every frame in `over_100ms`. That is enough
to prove boot → first pitch → graded contact and a populated report in ~4 minutes, but not
to finish a game or say anything about frame pacing. Use the headless e2e suites and
`balance_sim` for outcomes, and a real GPU (maintainer's Mac) for `frames`.

## The real-input smoke test

Everything above goes through the Director seam by design; one thin check
keeps the *actual* input plugin honest:

```sh
node tools/web_input_check.mjs http://localhost:8080/
```

Builds **without** autoplay only (the autoplay menu driver would defeat
it): synthetic browser keyboard events drive menu → first pitch, watched
via the always-on wasm beacon breadcrumbs (`game::autoplay::WebBeaconPlugin`).
