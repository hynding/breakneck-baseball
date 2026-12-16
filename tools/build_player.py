"""Builds assets-src/player.blend from scratch: a smooth-shaded skinned
ballplayer in a classic uniform, with every clip in the game's CLIP_TABLE,
rigid-weighted per part (deterministic — no auto-weight solve).

Conventions (mirrors the Rust contract in src/game/model_assets.rs):
  * 1 unit = 1 m, feet at origin, 1.85 m tall, faces -Y in Blender
    (glTF Y-up export turns -Y-forward into the game's +Z-forward).
  * .L at +X / .R at -X (matches the game rig's ArmL at +0.36 X).
  * Clip lengths exactly match AnimClip::duration() at 24 fps.
  * Limb keyframe angles are lifted straight from the old procedural
    limb_pose()/root_drop()/root_pitch() in src/game/animation.rs; Hips
    pitch signs are FLIPPED vs the game (Blender bone-local +rx leans the
    -Y-facing character backward).

Run: blender --background --python tools/build_player.py
"""
import math
import os

import bpy

FPS = 24
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
OUT = os.path.join(ROOT, "assets-src", "player.blend")

# name: (head, tail, parent)
BONES = {
    "Hips":       ((0, 0, 0.90), (0, 0, 1.15), None),
    "Spine":      ((0, 0, 1.15), (0, 0, 1.50), "Hips"),
    "Head":       ((0, 0, 1.50), (0, 0, 1.85), "Spine"),
    "UpperArm.L": ((0.24, 0, 1.45), (0.24, 0, 1.15), "Spine"),
    "LowerArm.L": ((0.24, 0, 1.15), (0.24, 0, 0.88), "UpperArm.L"),
    "UpperArm.R": ((-0.24, 0, 1.45), (-0.24, 0, 1.15), "Spine"),
    "LowerArm.R": ((-0.24, 0, 1.15), (-0.24, 0, 0.88), "UpperArm.R"),
    "UpperLeg.L": ((0.10, 0, 0.90), (0.10, 0, 0.50), "Hips"),
    "LowerLeg.L": ((0.10, 0, 0.50), (0.10, 0, 0.05), "UpperLeg.L"),
    "UpperLeg.R": ((-0.10, 0, 0.90), (-0.10, 0, 0.50), "Hips"),
    "LowerLeg.R": ((-0.10, 0, 0.50), (-0.10, 0, 0.05), "UpperLeg.R"),
    # Knob coincides with the right hand (LowerArm.R's own tail) — a fixed
    # offset here would put the knob that far from the hand in EVERY pose,
    # not just at rest — with the barrel rising back over the right
    # shoulder. BattingStance/BatterSwing raise the whole arm+bat assembly
    # to chest height by rotating the arm chain; see the CLIPS entries below.
    "Bat":        ((-0.24, -0.01, 0.885), (-0.18, 0.24, 1.55), "LowerArm.R"),
}

# Base colours are placeholders — the game re-tints JerseyBody/Cap per team,
# Pants per side (home whites, road greys, umpire charcoal), Trim (socks and
# belt) to the team's cap colour, and Skin per player.
# name: (rgba, roughness)
MATERIALS = {
    "JerseyBody": ((0.80, 0.80, 0.85, 1.0), 0.80),
    "Skin":       ((0.87, 0.67, 0.50, 1.0), 0.62),
    "Cap":        ((0.15, 0.20, 0.50, 1.0), 0.75),
    "Bat":        ((0.72, 0.50, 0.28, 1.0), 0.45),
    "Pants":      ((0.93, 0.92, 0.88, 1.0), 0.85),
    "Trim":       ((0.15, 0.20, 0.50, 1.0), 0.80),
    # Fixed colours (never re-tinted): the fielder's mitt (shown on defense
    # rigs only — see wire_rigs), cleats, hair and the eyes/mouth.
    "Glove":      ((0.42, 0.24, 0.11, 1.0), 0.55),
    "Shoe":       ((0.05, 0.05, 0.06, 1.0), 0.40),
    "Hair":       ((0.09, 0.06, 0.04, 1.0), 0.90),
    "Face":       ((0.05, 0.04, 0.04, 1.0), 0.50),
}

# ── Body geometry ─────────────────────────────────────────────────────────────
# The body is built from three shape kinds, every one rigid-weighted to one
# bone (deterministic, no auto-weight solve). Neighbouring shapes overlap at
# the joints so a bend never opens a gap:
#
#   ("loft", rings, segments, material, bone, frame[, power])
#       A smooth tube through elliptical rings, closed at both ends. Each ring
#       is (t, rx, ry, cx, cy): position t along the loft's own axis, the two
#       half-widths, and an offset of the ring's centre. `frame` places the
#       loft (`power` above 2 squares the rings off, see _superellipse):
#       "z" stands it up the world Z axis with (x, y) = (cx, cy); "fwd" lays
#       it along -Y (shoes and cap brim, toe forward) starting at the given
#       y, with cy as height; "bat" runs it along the Bat bone.
#   ("ellipsoid", centre, radii, material, bone, rot, keep)
#       A UV sphere scaled per axis; `keep(x, y, z)` (optional) trims it to
#       a shell (hair, cap crown).
#   ("box", centre, half-dims, material, bone, rot)
#
# Proportions follow an athletic 1.85 m ballplayer in the classic uniform
# (home whites or road greys, high socks, belt; per docs/BASEBALL.md
# uniform notes): the head is a touch larger than life (about 1/7 of height
# rather than 1/8) so faces still read from the broadcast camera. Bones are
# unchanged from the original blocky rig, so every authored clip and the
# hand-to-bat solves below still hold.
#
# Head-local numbers that gear props depend on (src/game/meta/gear.rs):
# the skull ellipsoid is centred 0.195 above the Head bone (z 1.695) with
# radii (0.098, 0.112, 0.128): face front at y ≈ -0.10, crown top z ≈ 1.82.
HEAD_C = (0.0, 0.005, 1.695)
HEAD_R = (0.098, 0.112, 0.128)


def _limb(x, rings):
    """Rings for a vertical limb at world x (cx is added to x)."""
    return [(t, rx, ry, x + cx, cy) for (t, rx, ry, cx, cy) in rings]


def _arm_parts(s):
    """One arm: s=+1 builds .L (+X), s=-1 builds .R."""
    side = "L" if s > 0 else "R"
    x = s * 0.24
    return [
        # Jersey sleeve: a rounded deltoid cap to just above the biceps.
        ("loft", _limb(x - s * 0.005, [
            (1.515, 0.025, 0.025, 0, 0),
            (1.50, 0.052, 0.054, 0, 0),
            (1.465, 0.070, 0.068, 0, 0),
            (1.40, 0.071, 0.068, 0, 0),
            (1.33, 0.067, 0.064, 0, 0),
            (1.29, 0.068, 0.065, 0, 0),
            (1.285, 0.05, 0.05, 0, 0),
        ]), 12, "JerseyBody", f"UpperArm.{side}", "z"),
        # Bare upper arm: biceps swell, tapering into the elbow.
        ("loft", _limb(x, [
            (1.34, 0.052, 0.052, 0, 0),
            (1.27, 0.056, 0.057, 0, -0.004),
            (1.20, 0.050, 0.050, 0, 0),
            (1.15, 0.043, 0.043, 0, 0.002),
            (1.125, 0.025, 0.025, 0, 0.002),
        ]), 10, "Skin", f"UpperArm.{side}", "z"),
        # Forearm: thick below the elbow, narrow at the wrist.
        ("loft", _limb(x, [
            (1.175, 0.026, 0.026, 0, 0.002),
            (1.15, 0.044, 0.044, 0, 0.002),
            (1.08, 0.050, 0.047, 0, 0),
            (0.99, 0.041, 0.036, 0, 0),
            (0.915, 0.031, 0.026, 0, 0),
            (0.895, 0.022, 0.018, 0, 0),
        ]), 10, "Skin", f"LowerArm.{side}", "z"),
        # Hand: a palm flattened across the body with a thumb in front.
        ("ellipsoid", (x, 0.0, 0.852), (0.027, 0.042, 0.052), "Skin", f"LowerArm.{side}", (0, 0, 0), None),
        ("ellipsoid", (x - s * 0.006, -0.036, 0.872), (0.014, 0.014, 0.026), "Skin", f"LowerArm.{side}", (0.35, 0, 0), None),
    ]


def _leg_parts(s):
    side = "L" if s > 0 else "R"
    x = s * 0.10
    return [
        # Thigh, in the uniform pants.
        ("loft", _limb(x, [
            (0.98, 0.05, 0.05, 0, 0),
            (0.94, 0.092, 0.095, 0, 0.004),
            (0.82, 0.093, 0.095, 0, 0),
            (0.67, 0.078, 0.080, 0, -0.004),
            (0.54, 0.064, 0.066, 0, 0),
            (0.49, 0.045, 0.045, 0, 0),
        ]), 12, "Pants", f"UpperLeg.{side}", "z"),
        # Knee and the gathered pant leg, cut just below the knee so the
        # high socks show (the classic look).
        ("loft", _limb(x, [
            (0.57, 0.045, 0.045, 0, 0),
            (0.53, 0.064, 0.066, 0, 0),
            (0.45, 0.062, 0.065, 0, 0.004),
            (0.395, 0.061, 0.064, 0, 0.004),
            (0.38, 0.050, 0.052, 0, 0.004),
        ]), 12, "Pants", f"LowerLeg.{side}", "z"),
        # Sock: calf swell behind, narrow ankle.
        ("loft", _limb(x, [
            (0.41, 0.050, 0.052, 0, 0.004),
            (0.33, 0.058, 0.063, 0, 0.010),
            (0.22, 0.043, 0.046, 0, 0.004),
            (0.12, 0.034, 0.036, 0, 0),
            (0.075, 0.034, 0.040, 0, 0),
            (0.065, 0.02, 0.02, 0, 0),
        ]), 10, "Trim", f"LowerLeg.{side}", "z"),
        # Cleat, toe forward (-Y): rings run heel to toe, cy is the height of
        # each ring's centre. The flat-bottomed sole sits on the ground.
        ("loft", [
            (0.000, 0.022, 0.022, x, 0.050),
            (0.015, 0.040, 0.045, x, 0.048),
            (0.080, 0.047, 0.046, x, 0.046),
            (0.160, 0.047, 0.034, x, 0.035),
            (0.205, 0.038, 0.026, x, 0.029),
            (0.222, 0.018, 0.014, x, 0.026),
        ], 10, "Shoe", f"LowerLeg.{side}", ("fwd", 0.062)),
        ("box", (x, -0.045, 0.006), (0.046, 0.112, 0.006), "Shoe", f"LowerLeg.{side}", (0, 0, 0)),
    ]


def _hair_keep(x, y, z):
    # Short hair: the back and sides of the skull above the ears; the face
    # and forehead stay clear (the cap covers the crown in most looks).
    return z > 1.655 and (y > -0.045 or z > 1.775)


def _crown_keep(x, y, z):
    return z > 1.725


PARTS = [
    # ── Torso: the jersey, tucked into the pants at the waist. A slight
    # V-taper from chest to waist, chest a touch forward of the spine.
    ("loft", [
        (0.95, 0.10, 0.07, 0, 0.004),
        (0.97, 0.135, 0.095, 0, 0.004),
        (1.07, 0.140, 0.100, 0, 0.004),
        (1.17, 0.150, 0.106, 0, 0.0),
        (1.27, 0.168, 0.115, 0, -0.005),
        (1.35, 0.186, 0.121, 0, -0.005),
        (1.42, 0.198, 0.116, 0, 0.0),
        (1.47, 0.188, 0.102, 0, 0.006),
        (1.50, 0.135, 0.080, 0, 0.006),
        (1.52, 0.065, 0.055, 0, 0.004),
    ], 16, "JerseyBody", "Spine", "z", 2.6),
    # Neck (on the Spine so a nod never opens a gap at the collar).
    ("loft", [
        (1.47, 0.050, 0.050, 0, 0.004),
        (1.54, 0.048, 0.050, 0, 0.004),
        (1.62, 0.046, 0.046, 0, 0.008),
        (1.64, 0.030, 0.030, 0, 0.008),
    ], 10, "Skin", "Spine", "z"),
    # ── Pants: seat and hips, with the belt riding at the waistband.
    ("loft", [
        (0.83, 0.06, 0.05, 0, 0.0),
        (0.87, 0.148, 0.108, 0, 0.004),
        (0.95, 0.165, 0.118, 0, 0.010),
        (1.03, 0.158, 0.112, 0, 0.006),
        (1.10, 0.152, 0.108, 0, 0.004),
        (1.115, 0.11, 0.08, 0, 0.004),
    ], 14, "Pants", "Hips", "z", 2.4),
    ("loft", [
        (1.052, 0.159, 0.114, 0, 0.006),
        (1.055, 0.1625, 0.1175, 0, 0.006),
        (1.093, 0.1575, 0.1135, 0, 0.005),
        (1.096, 0.154, 0.110, 0, 0.005),
    ], 14, "Trim", "Hips", "z", 2.4),
    # ── Head: skull, jaw, ears, face.
    ("ellipsoid", HEAD_C, HEAD_R, "Skin", "Head", (0, 0, 0), None),
    ("ellipsoid", (0.0, -0.022, 1.628), (0.074, 0.074, 0.060), "Skin", "Head", (0, 0, 0), None),
    ("ellipsoid", (0.097, 0.012, 1.688), (0.014, 0.024, 0.033), "Skin", "Head", (0, 0, 0), None),
    ("ellipsoid", (-0.097, 0.012, 1.688), (0.014, 0.024, 0.033), "Skin", "Head", (0, 0, 0), None),
    # Nose bridge and tip.
    ("box", (0.0, -0.106, 1.694), (0.010, 0.012, 0.020), "Skin", "Head", (-0.25, 0, 0)),
    ("ellipsoid", (0.0, -0.118, 1.675), (0.015, 0.013, 0.013), "Skin", "Head", (0, 0, 0), None),
    # Eyes, brows, mouth.
    ("ellipsoid", (0.036, -0.1, 1.707), (0.0135, 0.008, 0.0095), "Face", "Head", (0, 0, 0), None),
    ("ellipsoid", (-0.036, -0.1, 1.707), (0.0135, 0.008, 0.0095), "Face", "Head", (0, 0, 0), None),
    ("box", (0.037, -0.099, 1.728), (0.020, 0.006, 0.0045), "Hair", "Head", (0, 0.12, 0)),
    ("box", (-0.037, -0.099, 1.728), (0.020, 0.006, 0.0045), "Hair", "Head", (0, -0.12, 0)),
    ("box", (0.0, -0.1, 1.642), (0.019, 0.004, 0.0028), "Face", "Head", (0, 0, 0)),
    # Hair: a shell just outside the skull, trimmed to the back and sides.
    ("ellipsoid", HEAD_C, (0.103, 0.117, 0.133), "Hair", "Head", (0, 0, 0), _hair_keep),
    # ── Cap: a six-panel crown (dome over the skull), button and curved
    # brim tipped a little down over the eyes.
    ("ellipsoid", (0.0, 0.008, 1.725), (0.108, 0.122, 0.106), "Cap", "Head", (0, 0, 0), _crown_keep),
    ("ellipsoid", (0.0, 0.008, 1.832), (0.012, 0.012, 0.007), "Cap", "Head", (0, 0, 0), None),
    ("loft", [
        (0.0, 0.085, 0.004, 0, 1.742),
        (0.05, 0.090, 0.005, 0, 1.739),
        (0.085, 0.080, 0.005, 0, 1.733),
        (0.11, 0.050, 0.004, 0, 1.727),
        (0.115, 0.02, 0.003, 0, 1.726),
    ], 10, "Cap", "Head", ("fwd", -0.095)),
    # ── Fielder's mitt on the left hand: a flattened pocket, the thumb
    # lobe in front and a webbed top (hidden on batters, runners, umpires).
    ("ellipsoid", (0.262, -0.008, 0.820), (0.040, 0.078, 0.118), "Glove", "LowerArm.L", (0, 0, 0), None),
    ("ellipsoid", (0.256, -0.078, 0.858), (0.034, 0.030, 0.064), "Glove", "LowerArm.L", (0.3, 0, 0), None),
    ("ellipsoid", (0.258, -0.045, 0.745), (0.030, 0.055, 0.035), "Glove", "LowerArm.L", (0, 0, 0), None),
]
PARTS += _arm_parts(1) + _arm_parts(-1) + _leg_parts(1) + _leg_parts(-1)


def _bat_mesh_part():
    """Bat loft computed straight from the `Bat` bone's own head/tail so a
    rest reposition never needs a hand-recomputed rotation: knob just past
    the hands, a thin handle, then the taper out to the barrel.
    """
    head, tail, _ = BONES["Bat"]
    length = math.dist(head, tail)
    rings = [
        (-0.055, 0.010),
        (-0.045, 0.024),
        (-0.032, 0.024),
        (-0.022, 0.0125),
        (0.22, 0.0145),
        (0.42, 0.026),
        (0.56, 0.0325),
        (length + 0.02, 0.0335),
        (length + 0.035, 0.027),
        (length + 0.04, 0.012),
    ]
    return ("loft", [(t, r, r, 0, 0) for t, r in rings], 8, "Bat", "Bat", "bat")


PARTS.append(_bat_mesh_part())

TAU = 2 * math.pi
# clip: (seconds, loop, {bone: {channel: [(fraction, value), ...]}})
# channels: rx/ry/rz = pose-bone rotation_euler (radians, XYZ mode);
#           dz = Hips drop in metres (bone-local Y == world Z for Hips).
# Values mirror the old limb_pose()/root_drop()/root_pitch() tables.
CLIPS = {
    # The breathing layer: a slow 3 s breath every resting rig loops through
    # (the driver starts each rig at its own phase so a team never breathes
    # in step). Chest lifts (Spine -rx leans back a touch), the arms float a
    # little off the body (-rz on .L / +rz on .R swings the hand outward at
    # rest, probed), the head counters so the eyes stay level.
    "Idle": (3.0, True, {
        "Spine": {"rx": [(0, 0), (0.45, -0.035), (1, 0)]},
        "Head": {"rx": [(0, 0), (0.45, 0.03), (1, 0)]},
        "UpperArm.L": {"rz": [(0, -0.05), (0.45, -0.09), (1, -0.05)]},
        "UpperArm.R": {"rz": [(0, 0.05), (0.45, 0.09), (1, 0.05)]},
        # The Bat bone's rest pose is solved for the raised-arm stances; with
        # idle arms it reads as a bat parked vertically behind the back
        # (playtest 2026-08-20, TODO 5). Swing the barrel down-forward so the
        # batter carries it loose at his side between pitches.
        "Bat": {"rx": [(0, -2.6), (1, -2.6)]},
    }),
    "WindUp": (0.5, False, {
        "UpperArm.R": {"rx": [(0, 0), (1, -2.6)]},
        "UpperArm.L": {"rx": [(0, 0), (1, -1.2)]},
        "UpperLeg.L": {"rx": [(0, 0), (1, 1.0)]},
    }),
    "ThrowRelease": (0.22, False, {
        "UpperArm.R": {"rx": [(0, -2.6), (1, 0.8)]},
        "UpperArm.L": {"rx": [(0, -1.2), (1, 0.0)]},
        "UpperLeg.L": {"rx": [(0, 1.0), (1, 0.0)]},
    }),
    "RunCycle": (0.45, True, {
        "UpperArm.L": {"rx": [(0, 0), (0.25, 0.9), (0.5, 0), (0.75, -0.9), (1, 0)]},
        "UpperLeg.R": {"rx": [(0, 0), (0.25, 0.9), (0.5, 0), (0.75, -0.9), (1, 0)]},
        "UpperArm.R": {"rx": [(0, 0), (0.25, -0.9), (0.5, 0), (0.75, 0.9), (1, 0)]},
        "UpperLeg.L": {"rx": [(0, 0), (0.25, -0.9), (0.5, 0), (0.75, 0.9), (1, 0)]},
        "LowerLeg.L": {"rx": [(0, 0.4), (1, 0.4)]},
        "LowerLeg.R": {"rx": [(0, 0.4), (1, 0.4)]},
    }),
    "ScoopBall": (0.32, False, {
        "UpperArm.L": {"rx": [(0, 0), (0.5, 1.6), (1, 0)]},
        "UpperArm.R": {"rx": [(0, 0), (0.5, 1.6), (1, 0)]},
        "UpperLeg.L": {"rx": [(0, 0), (0.5, 0.4), (1, 0)]},
        "UpperLeg.R": {"rx": [(0, 0), (0.5, 0.4), (1, 0)]},
        "Hips": {"dz": [(0, 0), (0.5, -0.26), (1, 0)]},
    }),
    "GloveUp": (0.28, False, {
        "UpperArm.L": {"rx": [(0, 0), (1, -2.9)]},
    }),
    "CatcherCrouch": (1.2, True, {
        "UpperLeg.L": {"rx": [(0, 1.35), (1, 1.35)]},
        "UpperLeg.R": {"rx": [(0, 1.35), (1, 1.35)]},
        "LowerLeg.L": {"rx": [(0, -1.9), (1, -1.9)]},
        "LowerLeg.R": {"rx": [(0, -1.9), (1, -1.9)]},
        "UpperArm.L": {"rx": [(0, -1.15), (0.25, -1.11), (0.5, -1.15), (0.75, -1.19), (1, -1.15)]},
        "UpperArm.R": {"rx": [(0, -0.55), (0.25, -0.59), (0.5, -0.55), (0.75, -0.51), (1, -0.55)]},
        "Hips": {"dz": [(0, -0.22), (1, -0.22)]},
    }),
    # Umpire mechanics (TODO 104 / Plan E). UmpStrike starts from the
    # CatcherCrouch values (the plate umpire is crouched when the call
    # lands): he rises a little and punches the right arm up and out.
    "UmpStrike": (0.5, False, {
        "UpperLeg.L": {"rx": [(0, 1.35), (0.5, 0.6), (1, 0.6)]},
        "UpperLeg.R": {"rx": [(0, 1.35), (0.5, 0.6), (1, 0.6)]},
        "LowerLeg.L": {"rx": [(0, -1.9), (0.5, -0.8), (1, -0.8)]},
        "LowerLeg.R": {"rx": [(0, -1.9), (0.5, -0.8), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -1.15), (0.5, -0.3), (1, -0.3)]},
        "UpperArm.R": {"rx": [(0, -0.55), (0.5, -2.2), (1, -2.2)], "rz": [(0, 0), (0.5, -0.9), (1, -0.9)]},
        "Hips": {"dz": [(0, -0.22), (0.5, -0.08), (1, -0.08)]},
    }),
    # Strike three: stand up, wind the right arm back, then the big punch
    # forward and up. Starts from standing so a field umpire can use it for
    # an out at the bag too (the plate umpire cross-fades up out of his crouch).
    "UmpPunchOut": (0.9, False, {
        "UpperArm.R": {"rx": [(0, 0), (0.3, 0.6), (0.6, -2.6), (1, -2.6)], "rz": [(0, 0), (0.6, -0.5), (1, -0.5)]},
        "UpperArm.L": {"rx": [(0, 0), (0.6, -0.6), (1, -0.6)]},
        "Spine": {"ry": [(0, 0), (0.3, 0.25), (0.6, -0.35), (1, -0.35)]},
    }),
    # Safe: both arms sweep straight out to the sides and hold.
    "UmpSafe": (0.7, False, {
        "UpperArm.L": {"rx": [(0, 0), (0.35, -0.2), (1, -0.2)], "rz": [(0, 0), (0.35, 1.5), (0.6, 1.3), (1, 1.5)]},
        "UpperArm.R": {"rx": [(0, 0), (0.35, -0.2), (1, -0.2)], "rz": [(0, 0), (0.35, -1.5), (0.6, -1.3), (1, -1.5)]},
    }),
    "Dive": (0.5, False, {
        "UpperArm.L": {"rx": [(0, 0), (1, -2.6)]},
        "UpperArm.R": {"rx": [(0, 0), (1, -2.6)]},
        "UpperLeg.L": {"rx": [(0, 0), (1, 0.5)]},
        "UpperLeg.R": {"rx": [(0, 0), (1, 0.5)]},
        # game root_pitch +1.25 face-first => Blender Hips rx NEGATIVE
        "Hips": {"dz": [(0, 0), (1, -0.38)], "rx": [(0, 0), (1, -1.25)]},
    }),
    "Slide": (0.6, False, {
        "UpperLeg.L": {"rx": [(0, 0), (1, -1.2)]},
        "UpperLeg.R": {"rx": [(0, 0), (1, -1.2)]},
        "UpperArm.L": {"rx": [(0, 0), (1, -0.7)]},
        "UpperArm.R": {"rx": [(0, 0), (1, -0.7)]},
        # game root_pitch -0.85 lean-back => Blender Hips rx POSITIVE
        "Hips": {"dz": [(0, 0), (1, -0.30)], "rx": [(0, 0), (1, 0.85)]},
    }),
    # Held right-handed stance: both arms raised, bat up off the right
    # shoulder, knees softened, torso coiled toward the catcher — a subtle
    # breathing sway (same pattern as CatcherCrouch) so the hold doesn't read
    # as frozen. BatterSwing below starts from this same arm/leg posture.
    # Both UpperArm channels below (rx forward-up pitch AND rz sideways
    # swing — see the probe notes in this file's header) were grid-searched
    # (a throwaway probe script, not committed) against LowerArm.L's tail vs
    # Bat's head world position: this combo lands the hands within ~1 cm of
    # the knob, well inside the brief's ~10 cm arcade-fidelity bar.
    "BattingStance": (1.2, True, {
        "UpperArm.R": {
            "rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
            "rz": [(0, -0.8), (1, -0.8)],
        },
        "UpperArm.L": {
            "rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
            "rz": [(0, 0.85), (1, 0.85)],
        },
        # The bat's own local rx tilts the barrel back up off the parent
        # forearm's raised angle (without it the whole assembly reads flat
        # and horizontal, not "up over the shoulder").
        "Bat": {"rx": [(0, 0.6), (1, 0.6)]},
        "UpperLeg.L": {"rx": [(0, 0.3), (1, 0.3)]},
        "UpperLeg.R": {"rx": [(0, 0.3), (1, 0.3)]},
        "LowerLeg.L": {"rx": [(0, -0.3), (1, -0.3)]},
        "LowerLeg.R": {"rx": [(0, -0.3), (1, -0.3)]},
        "Spine": {"ry": [(0, 0.25), (0.25, 0.29), (0.5, 0.25), (0.75, 0.21), (1, 0.25)]},
    }),
    # From the BattingStance hold (frac-0 keys match its constant values so
    # the driver's cross-fade has nothing to fight): hips/torso lead the
    # turn while the arms re-author a COMPACT arc (re-keyed for the reach
    # fix below — see "swing-arc re-author").
    #
    # Both UpperArm.R and UpperArm.L are now densely keyed (every one of the
    # clip's 11 frames) instead of 3 keys, and the values are NOT hand-tuned:
    # they come from an offline Blender/Python FK solve driving this exact
    # rig (grid search + coordinate-descent refine, same methodology as the
    # "both hands ride the bat" fix below), not committed. R's own arc was
    # re-authored first (previously a level rx=-0.95 with rz sweeping the
    # full -0.8..+0.8 range, which put the grip 70-88 cm from the LEFT
    # shoulder around rz≈0 — beyond the left arm's own 57 cm rigid reach, so
    # no L pose could close the gap). The fix: hold rx level (elbows in,
    # bat-close-to-torso) while rz sweeps from -0.8 to only -0.30 through
    # the load/approach (f 0.0-0.3 — this is the "level sweep through the
    # hitting zone toward the pitcher" the brief asks for), then — since a
    # Blender scan of the whole (rx, rz) grid found the grip-to-left-shoulder
    # distance has a hard local MAXIMUM of ~74 cm right at rz≈0 for EVERY rx
    # (a fixed consequence of the 48 cm shoulder-to-shoulder gap vs the 57 cm
    # rigid arm, not a search failure — confirmed by scanning rx across
    # [-3.14, 1.0] at rz=0) — the arc jumps straight over that unreachable
    # rz≈0 notch between f=0.3 and f=0.4 (never sampled at a keyframe, only
    # crossed mid-interpolation, invisible at 24 fps) into a second, raised
    # (rx≈-2.2) branch that stays close to the left shoulder for the
    # positive-rz follow-through, matching the high finish the old curve's
    # tail end already used. UpperArm.L was then re-solved per frame against
    # this new R curve exactly as before (windowed coordinate-descent
    # anchored to the previous L curve to avoid an alien same-distance
    # branch).
    #
    # Honest residual (hand-to-grip, i.e. LowerArm.L tail to Bat head,
    # measured on the committed rig): 0.36 / 3.29 / 6.85 / 10.73 / 10.31 /
    # 6.84 / 4.55 / 2.32 / 0.80 / 0.86 / 0.86 cm at f = 0.0 .. 1.0 — every
    # sampled fraction is now comfortably under the ≤15 cm target (worst
    # case 10.73 cm at f=0.3, the frame right before the arc jumps branches),
    # a large improvement on the prior fix round's 13-31 cm gap through
    # f=0.3-0.8.
    "BatterSwing": (0.42, False, {
        "Hips": {"ry": [(0, 0), (0.7, 0.55), (1, 0.8)]},
        "Spine": {"ry": [(0, 0.25), (0.7, 0.7), (1, 0.95)]},
        "UpperArm.R": {
            "rx": [
                (0.0, -0.95), (0.1, -0.95), (0.2, -0.95), (0.3, -0.95),
                (0.4, -2.20), (0.5, -2.20), (0.6, -2.20), (0.7, -2.20),
                (0.8, -2.20), (0.9, -2.20), (1.0, -2.20),
            ],
            "rz": [
                (0.0, -0.80), (0.1, -0.65), (0.2, -0.48), (0.3, -0.30),
                (0.4, +0.30), (0.5, +0.45), (0.6, +0.55), (0.7, +0.65),
                (0.8, +0.72), (0.9, +0.80), (1.0, +0.80),
            ],
        },
        "UpperArm.L": {
            "rx": [
                (0.0, -0.9465), (0.1, -0.8819), (0.2, -0.8168), (0.3, -0.7575),
                (0.4, -0.7341), (0.5, -0.7844), (0.6, -0.8221), (0.7, -0.8636),
                (0.8, -0.8948), (0.9, -0.9327), (1.0, -0.9326),
            ],
            "rz": [
                (0.0, 0.8419), (0.1, 0.8423), (0.2, 0.8626), (0.3, 0.8993),
                (0.4, 2.2798), (0.5, 2.3167), (0.6, 2.3365), (0.7, 2.3512),
                (0.8, 2.3575), (0.9, 2.3596), (1.0, 2.3596),
            ],
        },
        "Bat": {"rx": [(0, 0.6), (1, 0.4)]},
    }),
    # Open crouch: wide base, sunk hips, same solved arm/bat hold as
    # BattingStance so the swing crossfade never pops.
    "StanceOpen": (1.2, True, {
        "UpperArm.R": {"rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
                        "rz": [(0, -0.8), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
                        "rz": [(0, 0.85), (1, 0.85)]},
        "Bat": {"rx": [(0, 0.6), (1, 0.6)]},
        "UpperLeg.L": {"rx": [(0, 0.5), (1, 0.5)], "rz": [(0, 0.22), (1, 0.22)]},
        "UpperLeg.R": {"rx": [(0, 0.5), (1, 0.5)], "rz": [(0, -0.22), (1, -0.22)]},
        "LowerLeg.L": {"rx": [(0, -0.5), (1, -0.5)]},
        "LowerLeg.R": {"rx": [(0, -0.5), (1, -0.5)]},
        "Hips": {"dz": [(0, -0.10), (1, -0.10)]},
        "Spine": {"ry": [(0, 0.25), (0.25, 0.29), (0.5, 0.25), (0.75, 0.21), (1, 0.25)]},
    }),
    # Upright closed: tall, quiet legs, bat cocked more vertical, deeper coil.
    "StanceClosed": (1.2, True, {
        "UpperArm.R": {"rx": [(0, -0.95), (0.25, -0.93), (0.5, -0.95), (0.75, -0.97), (1, -0.95)],
                        "rz": [(0, -0.8), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -0.95), (0.25, -0.93), (0.5, -0.95), (0.75, -0.97), (1, -0.95)],
                        "rz": [(0, 0.85), (1, 0.85)]},
        "Bat": {"rx": [(0, 0.95), (1, 0.95)]},
        "UpperLeg.L": {"rx": [(0, 0.1), (1, 0.1)]},
        "UpperLeg.R": {"rx": [(0, 0.1), (1, 0.1)]},
        "LowerLeg.L": {"rx": [(0, -0.1), (1, -0.1)]},
        "LowerLeg.R": {"rx": [(0, -0.1), (1, -0.1)]},
        "Spine": {"ry": [(0, 0.38), (0.25, 0.41), (0.5, 0.38), (0.75, 0.35), (1, 0.38)]},
    }),
    # Waggle: BattingStance legs, restless barrel + bigger torso sway.
    "StanceWaggle": (1.2, True, {
        "UpperArm.R": {"rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
                        "rz": [(0, -0.8), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -0.95), (0.25, -0.92), (0.5, -0.95), (0.75, -0.98), (1, -0.95)],
                        "rz": [(0, 0.85), (1, 0.85)]},
        "Bat": {"rx": [(0, 0.6), (0.25, 0.95), (0.5, 0.6), (0.75, 0.95), (1, 0.6)]},
        "UpperLeg.L": {"rx": [(0, 0.3), (1, 0.3)]},
        "UpperLeg.R": {"rx": [(0, 0.3), (1, 0.3)]},
        "LowerLeg.L": {"rx": [(0, -0.3), (1, -0.3)]},
        "LowerLeg.R": {"rx": [(0, -0.3), (1, -0.3)]},
        "Spine": {"ry": [(0, 0.25), (0.25, 0.32), (0.5, 0.25), (0.75, 0.18), (1, 0.25)]},
    }),
    # Bat tap: dip the barrel to the plate and back; starts and ENDS on the
    # BattingStance hold so Playing::then(fidget, stance) re-enters clean.
    "FidgetBatTap": (0.8, False, {
        "UpperArm.R": {"rx": [(0, -0.95), (0.4, -0.55), (0.6, -0.55), (1, -0.95)],
                        "rz": [(0, -0.8), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -0.95), (0.4, -0.55), (0.6, -0.55), (1, -0.95)],
                        "rz": [(0, 0.85), (1, 0.85)]},
        "Bat": {"rx": [(0, 0.6), (0.4, -0.35), (0.6, -0.35), (1, 0.6)]},
        "Spine": {"rx": [(0, 0), (0.4, 0.18), (0.6, 0.18), (1, 0)],
                   "ry": [(0, 0.25), (1, 0.25)]},
        "UpperLeg.L": {"rx": [(0, 0.3), (1, 0.3)]},
        "UpperLeg.R": {"rx": [(0, 0.3), (1, 0.3)]},
        "LowerLeg.L": {"rx": [(0, -0.3), (1, -0.3)]},
        "LowerLeg.R": {"rx": [(0, -0.3), (1, -0.3)]},
    }),
    # Practice half swing: partial unwind and back, arms riding the torso.
    "FidgetHalfSwing": (0.9, False, {
        "UpperArm.R": {"rx": [(0, -0.95), (0.45, -0.95), (1, -0.95)],
                        "rz": [(0, -0.8), (0.45, -0.35), (1, -0.8)]},
        "UpperArm.L": {"rx": [(0, -0.95), (0.45, -0.95), (1, -0.95)],
                        "rz": [(0, 0.85), (0.45, 0.45), (1, 0.85)]},
        "Bat": {"rx": [(0, 0.6), (0.45, 0.3), (1, 0.6)]},
        "Spine": {"ry": [(0, 0.25), (0.45, -0.15), (1, 0.25)]},
        "UpperLeg.L": {"rx": [(0, 0.3), (1, 0.3)]},
        "UpperLeg.R": {"rx": [(0, 0.3), (1, 0.3)]},
        "LowerLeg.L": {"rx": [(0, -0.3), (1, -0.3)]},
        "LowerLeg.R": {"rx": [(0, -0.3), (1, -0.3)]},
    }),
    # Bat flip: arms sweep up and out, barrel flicks skyward, chest opens.
    # Plays via Playing.next after BatterSwing, so frame 0 matches the
    # swing's END pose region (arms driven through — approximate with the
    # follow-through-side arm values; tune against the pose sheet).
    "CelebrateBatFlip": (0.85, False, {
        # Frame-0 arm values are BatterSwing's REAL end pose (read from its
        # f=1.0 keys), so the next-chain never teleports the arms.
        "UpperArm.R": {"rx": [(0, -2.20), (0.35, -2.5), (1, -1.6)],
                        "rz": [(0, 0.80), (0.35, 0.4), (1, 0.5)]},
        "UpperArm.L": {"rx": [(0, -0.9326), (0.35, -1.8), (1, -1.3)],
                        "rz": [(0, 2.3596), (0.35, 1.6), (1, 1.8)]},
        # Frame-0 Bat.rx matches BatterSwing's own real end value (0.4, not
        # the brief's provisional 0.6) so the bat's local barrel angle never
        # pops either, on top of the arm channels already matching exactly.
        "Bat": {"rx": [(0, 0.4), (0.3, 2.2), (1, 1.4)]},
        "Spine": {"rx": [(0, 0), (0.4, -0.22), (1, -0.1)],
                   "ry": [(0, -0.25), (1, 0.0)]},
        "Head": {"rx": [(0, 0), (0.4, -0.3), (1, -0.15)]},
    }),
    # ── Reactions (graphics plan task 11). Poses were probed against this
    # rig in bpy: Head/Spine +rx tips forward, LowerArm -rx flexes the elbow.
    # Fist pump with the LEFT (glove) arm, so a batter's bat stays in his
    # right hand: the arm drives up twice, then drops back toward Idle.
    "FistPump": (0.85, False, {
        "UpperArm.L": {"rx": [(0, 0), (0.2, -2.6), (0.35, -1.9), (0.5, -2.6), (0.65, -1.9), (0.85, -1.6), (1, -0.4)],
                        "rz": [(0, 0), (0.2, 0.25), (0.85, 0.25), (1, -0.05)]},
        "LowerArm.L": {"rx": [(0, 0), (0.2, -1.1), (0.85, -1.1), (1, -0.2)]},
        "Spine": {"rx": [(0, 0), (0.2, -0.12), (0.85, -0.08), (1, 0)]},
        "Head": {"rx": [(0, 0), (0.2, -0.2), (0.85, -0.1), (1, 0)]},
        "Bat": {"rx": [(0, -2.6), (1, -2.6)]},
    }),
    # Tip of the cap: right hand to the brim (solved: hand within 2 cm of the
    # brim's front edge), a small nod, and back down.
    "CapTip": (1.1, False, {
        "UpperArm.R": {"rx": [(0, 0), (0.3, -2.0), (0.65, -2.0), (1, 0)],
                        "rz": [(0, 0), (0.3, 0.6), (0.65, 0.6), (1, 0)]},
        "LowerArm.R": {"rx": [(0, 0), (0.3, -1.3), (0.65, -1.3), (1, 0)]},
        "Head": {"rx": [(0, 0), (0.3, 0.08), (0.48, 0.22), (0.65, 0.08), (1, 0)]},
        "Bat": {"rx": [(0, -2.6), (1, -2.6)]},
    }),
    # Struck out: a slow, slumped walk to the dugout, head down, the bat
    # hanging from the right hand. Loops while the batter walks off; the
    # stride (~1.5 m per cycle) roughly matches runner.rs WALK_OFF_SPEED.
    "DejectedWalk": (1.0, True, {
        "UpperLeg.L": {"rx": [(0, 0), (0.25, -0.45), (0.5, 0), (0.75, 0.45), (1, 0)]},
        "UpperLeg.R": {"rx": [(0, 0), (0.25, 0.45), (0.5, 0), (0.75, -0.45), (1, 0)]},
        "LowerLeg.L": {"rx": [(0, -0.15), (1, -0.15)]},
        "LowerLeg.R": {"rx": [(0, -0.15), (1, -0.15)]},
        "UpperArm.L": {"rx": [(0, 0), (0.25, 0.2), (0.5, 0), (0.75, -0.2), (1, 0)]},
        "UpperArm.R": {"rx": [(0, 0), (0.25, -0.1), (0.5, 0), (0.75, 0.1), (1, 0)]},
        "Spine": {"rx": [(0, 0.2), (0.5, 0.24), (1, 0.2)]},
        "Head": {"rx": [(0, 0.35), (1, 0.35)]},
        "Bat": {"rx": [(0, -2.8), (1, -2.8)]},
    }),
    # Team celebration: a little hop with the right hand thrown up for a
    # high five and the left arm up beside it.
    "HighFive": (1.0, False, {
        "UpperArm.R": {"rx": [(0, 0), (0.3, -2.9), (0.7, -2.9), (1, -0.3)],
                        "rz": [(0, 0), (0.3, 0.15), (0.7, 0.15), (1, 0)]},
        "LowerArm.R": {"rx": [(0, 0), (0.3, -0.2), (0.7, -0.2), (1, 0)]},
        "UpperArm.L": {"rx": [(0, 0), (0.3, -1.5), (0.7, -1.5), (1, 0)],
                        "rz": [(0, 0), (0.3, -0.5), (0.7, -0.5), (1, 0)]},
        "UpperLeg.L": {"rx": [(0, 0), (0.15, 0.35), (0.35, 0), (1, 0)]},
        "UpperLeg.R": {"rx": [(0, 0), (0.15, 0.35), (0.35, 0), (1, 0)]},
        "LowerLeg.L": {"rx": [(0, 0), (0.15, -0.6), (0.35, 0), (1, 0)]},
        "LowerLeg.R": {"rx": [(0, 0), (0.15, -0.6), (0.35, 0), (1, 0)]},
        "Hips": {"dz": [(0, 0), (0.15, -0.08), (0.35, 0.12), (0.55, 0), (1, 0)]},
        "Bat": {"rx": [(0, -2.6), (1, -2.6)]},
    }),
}

CHANNEL = {"rx": ("rotation_euler", 0), "ry": ("rotation_euler", 1),
           "rz": ("rotation_euler", 2), "dz": ("location", 1)}  # dz: bone-local Y


def clean_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.context.scene.render.fps = FPS


def make_materials():
    mats = {}
    for name, (rgba, roughness) in MATERIALS.items():
        m = bpy.data.materials.new(name)
        m.use_nodes = True
        bsdf = m.node_tree.nodes["Principled BSDF"]
        bsdf.inputs["Base Color"].default_value = rgba
        bsdf.inputs["Roughness"].default_value = roughness
        mats[name] = m
    return mats


def make_armature():
    arm = bpy.data.armatures.new("PlayerArmature")
    obj = bpy.data.objects.new("PlayerRig", arm)
    bpy.context.collection.objects.link(obj)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.mode_set(mode="EDIT")
    ebs = {}
    for name, (head, tail, parent) in BONES.items():
        eb = arm.edit_bones.new(name)
        eb.head, eb.tail = head, tail
        if parent:
            eb.parent = ebs[parent]
        ebs[name] = eb
    bpy.ops.object.mode_set(mode="OBJECT")
    return obj


def _loft_mapper(frame):
    """Maps (t, lx, ly) in a loft's own frame to a world point."""
    import mathutils

    if frame == "z":
        return lambda t, lx, ly: (lx, ly, t)
    if frame == "bat":
        head, tail, _ = BONES["Bat"]
        head = mathutils.Vector(head)
        axis = (mathutils.Vector(tail) - head).normalized()
        u = axis.cross(mathutils.Vector((0, 0, 1))).normalized()
        v = u.cross(axis).normalized()
        return lambda t, lx, ly: tuple(head + axis * t + u * lx + v * ly)
    kind, y0 = frame
    assert kind == "fwd"
    return lambda t, lx, ly: (lx, y0 - t, ly)


def _superellipse(a, power):
    """Unit superellipse point at angle a: power 2 is an ellipse, higher
    powers square it off (a torso's broad, flat back and chest)."""
    c, s = math.cos(a), math.sin(a)
    e = 2.0 / power
    return math.copysign(abs(c) ** e, c), math.copysign(abs(s) ** e, s)


def _loft_mesh(rings, segments, frame, power=2.0):
    """Closed smooth tube through elliptical rings; returns (verts, faces)."""
    to_world = _loft_mapper(frame)
    verts, faces = [], []
    for (t, rx, ry, cx, cy) in rings:
        for k in range(segments):
            ux, uy = _superellipse(TAU * k / segments, power)
            verts.append(to_world(t, cx + rx * ux, cy + ry * uy))
    n = len(rings)
    for r in range(n - 1):
        for k in range(segments):
            a, b = r * segments + k, r * segments + (k + 1) % segments
            faces.append((a, b, b + segments, a + segments))
    for ring, (t, _, _, cx, cy) in ((0, rings[0]), (n - 1, rings[-1])):
        centre = len(verts)
        verts.append(to_world(t, cx, cy))
        for k in range(segments):
            faces.append((centre, ring * segments + k, ring * segments + (k + 1) % segments))
    return verts, faces


def _object_from(verts, faces, smooth):
    import bmesh

    me = bpy.data.meshes.new("part")
    me.from_pydata(verts, [], faces)
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me)
    bm.free()
    me.polygons.foreach_set("use_smooth", [smooth] * len(me.polygons))
    ob = bpy.data.objects.new("part", me)
    bpy.context.collection.objects.link(ob)
    return ob


def _ellipsoid(centre, radii, rot, keep):
    import bmesh

    big = max(radii)
    seg, rings = ((14, 9) if big >= 0.09 else (10, 6) if big >= 0.05
                  else (8, 5) if big >= 0.02 else (6, 4))
    bpy.ops.mesh.primitive_uv_sphere_add(location=centre, radius=1.0,
                                         segments=seg, ring_count=rings)
    ob = bpy.context.object
    ob.scale = radii
    ob.rotation_euler = rot
    bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
    if keep is not None:
        bm = bmesh.new()
        bm.from_mesh(ob.data)
        mw = ob.matrix_world
        gone = [v for v in bm.verts if not keep(*(mw @ v.co))]
        bmesh.ops.delete(bm, geom=gone, context="VERTS")
        bm.to_mesh(ob.data)
        bm.free()
    ob.data.polygons.foreach_set("use_smooth", [True] * len(ob.data.polygons))
    return ob


def make_body(mats):
    parts = []
    for part in PARTS:
        kind, mat, bone = part[0], part[3], part[4]
        if kind == "loft":
            _, rings, segments, _, _, frame, *power = part
            ob = _object_from(*_loft_mesh(rings, segments, frame, *power), smooth=True)
        elif kind == "ellipsoid":
            _, centre, radii, _, _, rot, keep = part
            ob = _ellipsoid(centre, radii, rot, keep)
        else:
            _, centre, half, _, _, rot = part
            bpy.ops.mesh.primitive_cube_add(location=centre)
            ob = bpy.context.object
            ob.scale = half
            ob.rotation_euler = rot
            bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
        ob.data.materials.append(mats[mat])
        vg = ob.vertex_groups.new(name=bone)
        vg.add(range(len(ob.data.vertices)), 1.0, "REPLACE")  # rigid weight
        parts.append(ob)
    bpy.ops.object.select_all(action="DESELECT")
    for ob in parts:
        ob.select_set(True)
    bpy.context.view_layer.objects.active = parts[0]
    bpy.ops.object.join()
    body = bpy.context.object
    body.name = "PlayerBody"
    tris = sum(len(p.vertices) - 2 for p in body.data.polygons)
    print(f"PlayerBody: {len(body.data.vertices)} verts, {tris} triangles")
    return body


def skin(body, rig):
    body.parent = rig
    mod = body.modifiers.new("Armature", "ARMATURE")
    mod.object = rig


def bake_clips(rig):
    rig.animation_data_create()
    for pb in rig.pose.bones:
        pb.rotation_mode = "XYZ"
    for name, (seconds, loop, channels) in CLIPS.items():
        action = bpy.data.actions.new(name)
        rig.animation_data.action = action
        for pb in rig.pose.bones:  # reset pose between actions
            pb.rotation_euler = (0, 0, 0)
            pb.location = (0, 0, 0)
        last = 1 + round(seconds * FPS)
        for bone, chans in channels.items():
            pb = rig.pose.bones[bone]
            for chan, keys in chans.items():
                attr, idx = CHANNEL[chan]
                for frac, value in keys:
                    getattr(pb, attr)[idx] = value
                    pb.keyframe_insert(attr, index=idx, frame=1 + round(frac * (last - 1)))
        action.use_fake_user = True
        track = rig.animation_data.nla_tracks.new()
        track.name = name
        track.strips.new(name, start=1, action=action)
    rig.animation_data.action = None


def main():
    clean_scene()
    mats = make_materials()
    rig = make_armature()
    body = make_body(mats)
    skin(body, rig)
    bake_clips(rig)
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    bpy.ops.wm.save_as_mainfile(filepath=OUT)
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
