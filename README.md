# Breakneck Baseball

A fast, arcade-flavored 3-D baseball game built in Rust with **Bevy** (ECS + wgpu
rendering) and **Rapier** (physics). Runs natively on desktop and in the browser
via WebAssembly.

**▶ Play it now:** <https://hynding.github.io/breakneck-baseball/>

## Features

- Full nine-inning (or 1/3/5-inning) games: 1P vs CPU, or 2P on one keyboard / two gamepads
- A five-pitch arsenal with Magnus-effect ball flight, selected by aim at release
- The steal duel: a runner-vs-catcher race — stretch a lead for a better jump, at pickoff risk
- Advanced rules: tag-ups, double plays, dropped third strike, HBP, caught pops
- Four duel-view camera framings plus a broadcast chase camera
- Procedurally synthesized audio (no sound assets), themable teams and fields
- Substitution board, persistent settings, pause — all working in the browser build

## Controls

### Main menu

| Action | Keyboard | Gamepad |
|---|---|---|
| Move the cursor | Arrow keys | D-pad / left stick |
| Choose the focused line | `Enter` | South button (A / ✕) |
| Change the focused option | Left / Right | D-pad / stick Left / Right |
| Start one-player / two-player | `1` / `2` | Start (plays the focused mode; One Player from an option line) |
| Cycle field / innings / theme / touch swing | `F` / `I` / `T` / `G` | via the cursor |
| Settings (batting styles, volume, ...) | `S` (`Esc` closes) | Select (East / B closes) |

On a touchscreen, tap any line. The on-screen hints show only the controls for
the device you last used.

### In game

| Input | P1 keyboard | P2 keyboard | Gamepad |
|---|---|---|---|
| Aim | `WASD` | Arrow keys | Left stick / D-pad |
| Action (pitch / swing) | `Space` | `Right Ctrl` or `Right Option/Alt` | South button (A / ✕) |
| Running game (pickoff / steal) | `E` | `Right Shift` | East button (B / ○) |
| Camera framing | `V` (cycles four duel views) | — | — |
| Pause / substitution board | `Esc` | `Esc` | Start |

**Pitching** — hold an aim direction and press action to release. The dominant
aim axis picks the pitch: up = fastball, down = curveball, left = slider,
right = sinker, neutral = changeup. Aim keeps steering location too, so
aiming high *means* throwing the heater upstairs. A key or a touch drag calls the pitch and throws it to
the edge of the zone; a stick at full tilt throws it off the plate (the waste
pitch, and inside, the hit batter). From the behind-the-pitcher view left and
right trade pitches, because aim stays screen-relative; the on-screen legend
always shows what each side throws.

**Batting** — time the swing with action; aim pulls the ball (pull / center /
opposite field).

**The running game** — whenever a runner can steal, the pitcher holds the ball
for a short window before the wind-up. A pitch press during it isn't lost: the
pitch goes the moment the window closes.

- *Offense:* press the running-game button to **call a steal** — the runner
  stretches his lead and goes on the pitcher's first movement. Press it during
  the wind-up instead and he goes late, with a worse jump. Holding aim toward
  the next base still stretches the lead without committing (a bluff).
- *Defense:* press the running-game button to **throw over**. The pitcher spins
  and throws, the nearest fielder takes it at the bag, and the runner dives
  back; the call ("SAFE AT 1ST" / "PICKED OFF AT 1ST!") lands with the ball.
  A runner on a normal lead always gets back; one who has hung out on a long
  lead (a called steal, a stretch) is out.

Every steal is a race — the runner's jump and sprint against the pitcher's
delivery and the catcher's pop time — so a send on first movement beats an
off-speed pitch, a fastball cuts down a runner from a normal lead, and a pitch
in the dirt gives him the base. The catcher's throw is played out after the
catch: the runner slides, the ball arrives, and only then is the call made.
A prompt at the top of the screen names each human side's button while the
running game is on.

## Building

Requires Rust (edition 2024, `rust-version` in `Cargo.toml`).

### Desktop (native)

```sh
cargo run                            # standard build
cargo run --features dev             # faster iteration (dylib + asset hot-reload)
cargo run --features "dev debug"     # + F1 in-game debug panel
cargo test                           # unit tests + headless e2e
cargo test --test e2e matrix::       # one e2e suite (all live in the tests/e2e/ binary)
```

> **Linux prerequisite:** `libasound2-dev`, `libudev-dev`, and `libwayland-dev` for Bevy's
> audio/input/display backends (Bevy 0.17 enables Wayland by default).

### Web (WASM)

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli        # must match the wasm-bindgen version in Cargo.lock

cargo build --profile wasm-release --target wasm32-unknown-unknown
wasm-bindgen --out-dir web/out --target web \
  target/wasm32-unknown-unknown/wasm-release/breakneck-baseball.wasm

python3 -m http.server --directory web 8080
# open http://localhost:8080
```

Every push to `main` deploys the web build to GitHub Pages via
`.github/workflows/pages.yml` (tests gate the deploy; the wasm is `wasm-opt`
size-optimized in CI).

## Architecture

`src/game/` is split into four layers, registered by `GamePlugin`:

```
src/game/
├── core/       — pure rules & data, no Bevy systems (rules/, variant, roster, theme)
├── sim/        — gameplay decisions (flow/, fielding, runner, ball, batting, ai)
├── present/    — everything seen/heard (field/, camera/, player/, animation/, ui/, fx/, audio)
└── meta/       — shell: menus, input, settings, substitutions, debug tooling
```

The full architecture narrative lives in `docs/agent/ARCHITECTURE-FULL.md`;
real-world baseball reference data (with sources) in `docs/BASEBALL.md`.

## Dependencies

| Crate | Role |
|---|---|
| `bevy` 0.18 | Game engine (ECS, windowing, wgpu rendering, audio, input) |
| `bevy_rapier3d` 0.33 | 3-D rigid-body physics (pitches, hits, caroms) |

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
