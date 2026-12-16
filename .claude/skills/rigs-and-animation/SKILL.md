---
name: rigs-and-animation
description: Use when touching src/game/present/animation/, src/game/present/player/, src/game/models/player.glb, tools/build_player.py, tools/export_glb.py, or src/game/present/jersey.rs; when asked to "add an animation", change a clip or pose, or when "the model looks wrong". Covers the AnimClip/Playing/MoveIntent API, CLIP_TABLE + model_contract.rs, the Blender build/export pair, and jersey lettering.
---

# Rigs & Animation

The full narrative is in `reference/pipeline.md` — read it before changing the model pipeline
or clip system.

## The one API

All rig motion flows through `src/game/present/animation/`: systems insert a named `Playing`
clip (`AnimClip`) or write a `MoveIntent` — **never rotate rig parts or step transforms
directly**. Clips pose limbs and can:

- sink the rig root via the `root_drop` channel (`RigBaseY` holds each rig's resting height —
  crouches and scoops really lower the body), or
- lean it via `root_pitch` composed over the travel yaw (`Dive` for edge-of-reach catches,
  `Slide` for runners arriving at a bag).

`MoveIntent` is the seam for future player-controlled fielding (CPU choreography writes the same
component a controller would).

## Model pipeline (glTF)

Player rigs default to a skinned glTF model (`src/game/models/player.glb`), embedded via
`embedded_asset!`. Regenerating it is **always this pair, in order**:

```sh
blender --background --python tools/build_player.py                       # rebuild assets-src/player.blend
blender --background assets-src/player.blend --python tools/export_glb.py # export -> src/game/models/player.glb
```

Never hand-export from the Blender GUI — `export_glb.py` pins the settings (Y-up,
NLA-tracks-as-animations, skins) the runtime loader and `tests/e2e/model_contract.rs` depend on.
`tests/e2e/model_contract.rs` pins the `.glb` against `model_assets::CLIP_TABLE` (clip/material/bone
names plus tri/bone/size budgets) so Blender and Rust can only drift in ways CI catches.

`model_assets.rs` and `src/game/models/` stay at `src/game/` top level — `embedded_asset!`
derives paths from the file's own location; moving them breaks the build or silently breaks
model loading. `--features dev` swaps the embedded asset for a file-watched path so the `.glb`
hot-reloads on Blender export without a rebuild.

No `blender` binary (cloud containers can't download it)? The same scripts run on the PyPI
`bpy` module, which is Blender as a Python package (use the version the scripts were last run
with, currently 5.2.4):

```sh
python3 -m venv /tmp/bpyenv && /tmp/bpyenv/bin/pip install bpy==5.2.4
/tmp/bpyenv/bin/python tools/build_player.py
/tmp/bpyenv/bin/python -c "import bpy, runpy; bpy.ops.wm.open_mainfile(filepath='assets-src/player.blend'); runpy.run_path('tools/export_glb.py')"
```

## Adding an animation

1. Author a new Blender action, rebuild + export (pair above). Simple limb swings are FK keys in
   `tools/build_player.py`'s `CLIPS`; anything with planted feet, bent knees, both hands on the
   bat or the head on the pitcher is a target pose in `tools/posed_clips.py` (`POSED`), IK-solved
   and baked to FK at build time. Leg signs: thigh forward is -rx, knee bend is +rx. Arm IK
   uses `ARM_POLE_ANGLE` (+π/2, the legs' negated: the arm bones are rotated 180° about X), so
   an elbow points at its `elbow_l`/`elbow_r` pole. A two-handed pose whose lead arm is
   locked straight means the hands are too far from the lead shoulder: keep the bottom hand
   within ~0.45 m of it. Check bat clipping per frame (a `BVHTree` on the evaluated
   `PlayerBody`, Bat polygons excluded) after changing any bat clip.
2. Add an `AnimClip` variant and a `CLIP_TABLE` row.
3. Let the compiler walk you through the rest — `duration()`/`limb_pose()` are exhaustive
   matches with no wildcard arm (plus `looping()` if the clip loops).
4. Run `cargo test model_contract`.

The glTF backend drives Bevy's `AnimationPlayer`/`AnimationGraph` with 150 ms cross-fades behind
the same `Playing` API; `PlayerModelId::Blocky` keeps the original procedural rig and sampler as
the fallback arm (reachable via `src/game/present/player/`'s mesh match).

## Reactions, the breathing idle, and the mitt

- **Reactions** (`player::behavior::result_reactions`, presentational only): strike three plays
  `CapTip` on the pitcher and `DejectedWalk` on the batter while `runner.rs` walks him off; a
  walk-off plays `HighFive` on each batting-side runner once he stops; a homer with no authored
  celebration chains `FistPump` after the swing.
- **Gaits** (`animation::is_gait`: `RunCycle`, `DejectedWalk`) are the clips `locomote` sheds when
  a mover has no target. A new walk or run clip belongs there.
- **Idle is the breathing layer**: a slow 3 s loop, started at a per-rig phase
  (`driver::idle_phase`). It isn't an additive graph layer, because the exporter samples every
  bone's full TRS. An additive clip would add the rest translations a second time.
- **The mitt** (`GLOVE_MATERIAL`) is skinned into every rig like the bat. `wire_rigs` shows it on
  `RigUnit::Defense` rigs only, so batters, runners and umpires show the bare left hand.

## Recolouring & jerseys

Players are multi-part rigs recoloured to the fielding/batting team on scoreboard changes.
Umpire rigs (`FieldSpec::umpire_positions`, `RigUnit::Umpire`) wear fixed blacks and are
**skipped** by recolouring; the `PlateUmpire` crouches through the duel alongside the catcher.

Jersey lettering is procedural (`src/game/present/jersey.rs`): a built-in 5×7 bitmap font draws
surname + number into in-memory RGBA textures (name/number on back, number on chest and
shoulders) on quads hung off rig roots. `dress_jerseys` re-letters on half-inning flips,
batting-order advances, and substitutions, caching materials per player. **Roster names must be
A–Z only.**

## Verify

`cargo test model_contract` after model/tool changes; `cargo test` (e2e) after clip/choreography
changes; both-target `cargo check` if rendering code changed.
