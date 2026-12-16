"""Target-driven clips for tools/build_player.py: batting stances, the swing,
fidgets, the bat flip and the crouches.

Hand-keyed joint angles made these clips stiff: knees could only be bent by
guessing angles (and the guesses bent them backwards), feet slid or floated
whenever the hips dropped or turned, and the second hand was solved onto the
bat by a grid search per frame. Here a clip is authored the way an animator
blocks a pose instead: where the feet are planted, where the pelvis sits and
how it turns, how the chest coils, where the hands hold the bat and which way
the barrel points, and what the eyes look at. A two-bone IK solve (Blender's
own IK constraint, poles for knees and elbows) turns that into joint angles
every frame, which are then baked as plain FK keys, so the exported clip and
the runtime are unchanged in kind: one named action per clip, rotations on the
same 13 bones (plus the Hips translation the old `dz` channel already used).

Model space (Blender): the player faces -Y (toward the plate for a batter),
+X is his left. A right-handed batter stands with the pitcher at +X and the
catcher at -X; the plate centre is 0.7 m in front of him (y = -0.7), matching
`BATTER_STAND_X` in src/game/present/player/rig.rs. A positive yaw turns the
body toward the pitcher.

Batting references (docs/BASEBALL.md "Batting stance and swing"): a stance
is a relaxed, rhythmic hold, not a statue: weight on the balls of the feet,
knees flexed, hands near the back shoulder with the bat angled back, head
still and turned so both eyes see the pitcher, and some small motion (a hand
pump, a weight rock, a bat waggle) to stay loose. The swing is a chain: the
front foot strides and lands, the hips open first while the hands stay back
(the shoulders lag the hips), the hands drive down and in while the barrel
lags behind them, the bat comes through flat and level at contact in front of
the plate with the head down on the ball, then extends toward the pitcher,
rolls over, and wraps high around the front shoulder as the back foot pivots
on its toe.
"""
import math

import mathutils

FPS = 24
ANKLE_Z = 0.05          # LowerLeg tail at rest
PITCHER = (18.4, -0.7, 1.75)  # look target: the pitcher, down the plate line
GRIP_GAP = 0.085        # bottom (left) hand sits this far down the handle
BAT_LEN = 0.70


# ── Interpolation ────────────────────────────────────────────────────────────

def _lerp(a, b, t):
    if isinstance(a, (tuple, list)):
        return tuple(_lerp(x, y, t) for x, y in zip(a, b))
    return a + (b - a) * t


def _hermite(keys, f, loop):
    """Cubic Hermite (Catmull-Rom tangents) through (frac, value) keys."""
    ts = [k[0] for k in keys]
    vs = [k[1] for k in keys]
    n = len(keys)
    if n == 1:
        return vs[0]
    if f <= ts[0]:
        return vs[0]
    if f >= ts[-1]:
        return vs[-1]
    i = max(j for j in range(n - 1) if ts[j] <= f)
    t0, t1 = ts[i], ts[i + 1]
    u = (f - t0) / (t1 - t0)

    def tangent(j):
        if 0 < j < n - 1:
            pj, nj, dt = vs[j - 1], vs[j + 1], ts[j + 1] - ts[j - 1]
        elif loop and n > 2:
            # closed loop: key 0 == key n-1, wrap around the seam
            pj, nj = vs[-2], vs[1]
            dt = (ts[-1] - ts[-2]) + (ts[1] - ts[0])
        else:
            # open ends ease in/out (zero slope)
            return tuple(0.0 for _ in vs[j]) if isinstance(vs[j], (tuple, list)) else 0.0
        if isinstance(pj, (tuple, list)):
            return tuple((b - a) / dt for a, b in zip(pj, nj))
        return (nj - pj) / dt

    m0, m1 = tangent(i), tangent(i + 1)
    h00 = 2 * u ** 3 - 3 * u ** 2 + 1
    h10 = u ** 3 - 2 * u ** 2 + u
    h01 = -2 * u ** 3 + 3 * u ** 2
    h11 = u ** 3 - u ** 2
    span = t1 - t0
    p0, p1 = vs[i], vs[i + 1]
    if isinstance(p0, (tuple, list)):
        return tuple(h00 * a + h10 * span * ma + h01 * b + h11 * span * mb
                     for a, b, ma, mb in zip(p0, p1, m0, m1))
    return h00 * p0 + h10 * span * m0 + h01 * p1 + h11 * span * m1


# ── Pose description ─────────────────────────────────────────────────────────
#
# A pose is a dict; any control left out keeps the clip's base pose.
#   hips   (dx, dy, dz, yaw, pitch, roll): pelvis offset from standing (m)
#          and rotation (rad; pitch + leans BACK, yaw + toward the pitcher)
#   spine  (rx, ry, rz): chest relative to pelvis (rx + bends forward)
#   head   (rx, ry, rz): extra FK on the head (added before the look)
#   look   (x, y, z) world point the face turns to; None = no look
#   look_w weight of the look (0..1)
#   foot_l / foot_r  (x, y): planted ankle positions
#   knee_l / knee_r  (x, y, z): pole points the knees aim at
#   hand   (x, y, z): top (right) hand on the handle; None = arms are FK
#   bat    (x, y, z): barrel direction (normalized here)
#   elbow_l / elbow_r (x, y, z): pole points for the elbows
#   two_hands  1.0 = bottom hand on the handle, 0.0 = released (FK)
#   fk     {bone: (rx, ry, rz)}: plain FK for arms/head when not solved

STANCE_BASE = {
    "hips": (0.0, 0.0, -0.08, -0.12, 0.0, 0.0),
    "spine": (0.16, -0.18, 0.0),
    "head": (0.0, 0.0, 0.0),
    "look": PITCHER,
    "look_w": 0.9,
    "foot_l": (0.37, 0.02),
    "foot_r": (-0.37, 0.0),
    "knee_l": (0.42, -0.9, 0.5),
    "knee_r": (-0.33, -0.9, 0.5),
    "hand": (-0.19, -0.25, 1.32),
    "bat": (-0.4, 0.32, 0.86),
    "elbow_l": (0.15, -0.7, 0.75),
    "elbow_r": (-0.6, 0.1, 0.95),
    "two_hands": 1.0,
    "fk": {},
}


def pose(base, **over):
    p = dict(base)
    p.update(over)
    return p


def _add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def _rhythm_loop(base, n, fn):
    """n+1 keys over one loop; fn(phase, pose) -> pose; last == first."""
    keys = []
    for k in range(n + 1):
        frac = k / n
        keys.append((frac, fn(TAU * (k % n) / n, dict(base))))
    return keys


TAU = 2 * math.pi


def _stance_standard():
    # Balanced, square stance (the modern default: feet a bit wider than the
    # shoulders, hands by the back shoulder, bat at ~45 degrees). Rhythm: a
    # slow weight rock onto the back leg with a small hand pump.
    def f(ph, p):
        s, c = math.sin(ph), math.cos(ph)
        p["hips"] = _add(STANCE_BASE["hips"], (-0.018 * s, 0, -0.012 * (1 - c) / 2, -0.03 * s, 0, 0.015 * s))
        p["spine"] = _add(STANCE_BASE["spine"], (0.02 * c, -0.04 * s, 0))
        p["hand"] = _add(STANCE_BASE["hand"], (-0.02 * s, 0.01 * c, 0.03 * c))
        p["bat"] = _add(STANCE_BASE["bat"], (-0.08 * s, 0.05 * c, 0))
        return p
    return _rhythm_loop(STANCE_BASE, 4, f)


OPEN_BASE = pose(
    STANCE_BASE,
    # Open crouch (the Bagwell family): wide, sunk crouch with the front foot
    # pulled back off the plate line
    # (open toward the pitcher), chest bent over the plate, hands lower and
    # the bat laid back flatter toward the catcher.
    hips=(0.02, 0.03, -0.2, 0.05, 0.0, 0.0),
    spine=(0.42, -0.32, 0.0),
    foot_l=(0.42, 0.2),
    foot_r=(-0.45, -0.02),
    knee_l=(0.6, -0.7, 0.45),
    knee_r=(-0.42, -0.9, 0.4),
    hand=(-0.17, -0.3, 1.15),
    bat=(-0.75, 0.3, 0.55),
    elbow_l=(0.2, -0.9, 0.7),
    elbow_r=(-0.75, -0.1, 0.75),
)


def _stance_open():
    def f(ph, p):
        s, c = math.sin(ph), math.cos(ph)
        p["hips"] = _add(OPEN_BASE["hips"], (0, 0, -0.02 * (1 - c) / 2, 0.02 * s, 0, 0))
        p["hand"] = _add(OPEN_BASE["hand"], (-0.03 * s, 0.0, 0.025 * s))
        p["bat"] = _add(OPEN_BASE["bat"], (0.0, 0.08 * s, 0.08 * c))
        return p
    return _rhythm_loop(OPEN_BASE, 4, f)


CLOSED_BASE = pose(
    STANCE_BASE,
    # Tall and closed (Ichiro's bat-straight-up look): narrow base with the front foot stepped in toward the
    # plate, hips barely sunk, hands high above the back shoulder and the bat
    # almost straight up, front shoulder tucked in.
    hips=(-0.02, 0.0, -0.04, -0.22, 0.0, 0.0),
    spine=(0.08, -0.2, 0.0),
    foot_l=(0.28, -0.1),
    foot_r=(-0.3, 0.02),
    knee_l=(0.3, -0.9, 0.5),
    knee_r=(-0.3, -0.9, 0.5),
    hand=(-0.21, -0.22, 1.45),
    bat=(-0.1, 0.22, 0.97),
    elbow_l=(0.15, -0.8, 1.15),
    elbow_r=(-0.7, 0.1, 1.2),
)


def _stance_closed():
    def f(ph, p):
        s, c = math.sin(ph), math.cos(ph)
        p["hips"] = _add(CLOSED_BASE["hips"], (-0.008 * s, 0, -0.006 * (1 - c), 0, 0, 0))
        p["hand"] = _add(CLOSED_BASE["hand"], (0.0, 0.0, 0.02 * s))
        p["bat"] = _add(CLOSED_BASE["bat"], (-0.05 * s, 0.03 * c, 0))
        return p
    return _rhythm_loop(CLOSED_BASE, 4, f)


WAGGLE_BASE = pose(
    STANCE_BASE,
    # Hands up high behind the ear, elbow raised, and the barrel waggling in
    # loops toward the pitcher (Sheffield's wiggle, Counsell's high hands), knees
    # bouncing in time.
    hips=(0.0, 0.0, -0.1, -0.1, 0.0, 0.0),
    spine=(0.18, -0.22, 0.0),
    foot_l=(0.4, 0.04),
    foot_r=(-0.38, 0.0),
    hand=(-0.21, -0.2, 1.55),
    bat=(-0.15, -0.3, 0.75),
    elbow_l=(0.2, -0.8, 1.2),
    elbow_r=(-0.7, 0.2, 1.55),
)


def _stance_waggle():
    def f(ph, p):
        s, c = math.sin(2 * ph), math.cos(2 * ph)
        p["hips"] = _add(WAGGLE_BASE["hips"], (0, 0, -0.025 * (1 - c) / 2, 0, 0, 0))
        p["hand"] = _add(WAGGLE_BASE["hand"], (0.02 * c, -0.02 * s, 0.02 * s))
        p["bat"] = _add(WAGGLE_BASE["bat"], (0.45 * c, 0.35 * s, 0.0))
        return p
    return _rhythm_loop(WAGGLE_BASE, 8, f)


# Launch position every swing starts from: the stance hold gathered (hands
# back, weight on the back leg), close to every stance so the 150 ms cross-
# fade from any of them is short.
LAUNCH = pose(
    STANCE_BASE,
    hips=(-0.03, 0.0, -0.1, -0.2, 0.0, 0.02),
    spine=(0.18, -0.2, 0.0),
    hand=(-0.37, -0.06, 1.29),
    bat=(-0.5, 0.35, 0.78),
)


def _swing():
    # 0.42 s; contact at frac 0.35 (BATTER_SWING_CONTACT_FRACTION).
    k = [(0.0, LAUNCH)]
    # Stride lands, hips start to open, hands stay back (separation).
    k.append((0.12, pose(LAUNCH,
                         hips=(0.03, 0.0, -0.12, 0.15, 0.0, 0.03),
                         spine=(0.2, -0.32, 0.05),
                         foot_l=(0.45, 0.0),
                         hand=(-0.22, -0.2, 1.27),
                         bat=(-0.62, 0.45, 0.62))))
    # Hips fire, the hands drop and drive in, the barrel lags behind them.
    k.append((0.24, pose(LAUNCH,
                         hips=(0.07, 0.0, -0.13, 0.55, 0.0, 0.05),
                         spine=(0.24, -0.25, 0.12),
                         foot_l=(0.45, 0.0),
                         knee_r=(-0.1, -0.9, 0.4),
                         hand=(-0.08, -0.3, 1.08),
                         bat=(-0.85, 0.1, 0.25),
                         elbow_r=(-0.45, 0.1, 0.7),
                         elbow_l=(0.4, -0.6, 0.9))))
    # Contact: bat flat through the zone over the plate, arms extending,
    # head down on the ball.
    contact = pose(LAUNCH,
                   hips=(0.09, 0.0, -0.13, 0.95, 0.0, 0.05),
                   spine=(0.26, -0.08, 0.14),
                   head=(0.3, 0.0, 0.0),
                   look=(0.3, -0.75, 0.8),
                   look_w=0.8,
                   foot_l=(0.45, 0.0),
                   knee_r=(0.05, -0.8, 0.4),
                   hand=(0.08, -0.38, 0.98),
                   bat=(-0.12, -1.0, -0.06),
                   elbow_r=(-0.3, -0.2, 0.6),
                   elbow_l=(0.5, -0.3, 0.8))
    k.append((0.35, contact))
    # Extension toward the pitcher.
    k.append((0.47, pose(contact,
                         hips=(0.1, 0.0, -0.12, 1.2, 0.0, 0.03),
                         spine=(0.22, 0.12, 0.08),
                         look=(2.0, -0.9, 0.9),
                         hand=(0.28, -0.42, 1.04),
                         bat=(0.75, -0.65, 0.05),
                         elbow_r=(0.0, -0.4, 0.6),
                         elbow_l=(0.7, 0.0, 0.8))))
    # Roll over, hands rise past the front shoulder.
    k.append((0.62, pose(contact,
                         hips=(0.1, 0.0, -0.1, 1.35, 0.0, 0.0),
                         spine=(0.15, 0.3, 0.0),
                         head=(0.05, 0.0, 0.0),
                         look=PITCHER,
                         look_w=0.6,
                         knee_r=(0.2, -0.7, 0.45),
                         hand=(0.3, -0.25, 1.32),
                         bat=(0.55, 0.6, 0.35),
                         elbow_r=(0.1, -0.6, 1.0),
                         elbow_l=(0.7, 0.2, 1.1))))
    # Finish: bat wrapped around the front shoulder, back foot up on its toe.
    finish = pose(contact,
                  hips=(0.1, 0.0, -0.08, 1.45, 0.0, -0.02),
                  spine=(0.1, 0.38, -0.05),
                  head=(0.0, 0.0, 0.0),
                  look=PITCHER,
                  look_w=0.5,
                  knee_r=(0.3, -0.7, 0.5),
                  hand=(0.05, 0.2, 1.58),
                  bat=(-0.6, 0.6, -0.3),
                  elbow_r=(0.0, -0.6, 1.3),
                  elbow_l=(0.6, 0.3, 1.3))
    k.append((0.8, finish))
    k.append((1.0, finish))
    return k


def _fidget_tap():
    # Reach out and tap the far edge of the plate with the barrel, then back.
    reach = pose(STANCE_BASE,
                 hips=(0.0, 0.0, -0.1, -0.1, 0.0, 0.0),
                 spine=(0.42, -0.1, 0.0),
                 look=(0.0, -0.9, 0.0),
                 look_w=0.6,
                 hand=(-0.05, -0.38, 0.92),
                 bat=(0.05, -0.75, -0.6),
                 elbow_r=(-0.4, -0.2, 0.7),
                 elbow_l=(0.4, -0.5, 0.8))
    return [(0.0, STANCE_BASE), (0.38, reach), (0.48, pose(reach, hand=(-0.05, -0.38, 0.96))),
            (0.58, reach), (1.0, STANCE_BASE)]


def _fidget_half_swing():
    # A slow practice cut: hips half-open, bat brought to the zone, back.
    mid = pose(STANCE_BASE,
               hips=(0.04, 0.0, -0.1, 0.45, 0.0, 0.03),
               spine=(0.22, -0.2, 0.1),
               look=(0.4, -0.8, 0.8),
               look_w=0.7,
               hand=(-0.02, -0.34, 1.05),
               bat=(-0.45, -0.85, 0.15),
               elbow_r=(-0.4, -0.1, 0.65),
               elbow_l=(0.45, -0.5, 0.85))
    return [(0.0, STANCE_BASE), (0.45, mid), (0.55, mid), (1.0, STANCE_BASE)]


def _bat_flip():
    start = _swing()[-1][1]
    # Admire it: let go with the bottom hand, drop the hands, then flick the
    # bat up and away with the top hand, chest out.
    drop = pose(start,
                two_hands=0.0,
                hips=(0.08, 0.0, -0.05, 1.3, 0.0, 0.0),
                spine=(0.0, 0.3, 0.0),
                look=(10.0, -4.0, 9.0),
                look_w=0.6,
                hand=(0.15, -0.35, 1.0),
                bat=(0.3, -0.2, 0.95),
                elbow_r=(-0.2, -0.6, 0.6),
                fk={"UpperArm.L": (-0.3, 0.0, 0.5), "LowerArm.L": (-0.3, 0.0, 0.0)})
    flick = pose(drop,
                 hips=(0.06, 0.0, -0.02, 1.25, -0.05, 0.0),
                 spine=(-0.15, 0.3, 0.0),
                 head=(-0.25, 0.0, 0.0),
                 hand=(0.2, -0.45, 1.55),
                 bat=(0.6, 0.3, 0.75),
                 elbow_r=(0.1, -0.9, 1.2),
                 fk={"UpperArm.L": (-0.6, 0.0, 1.0), "LowerArm.L": (-0.4, 0.0, 0.0)})
    # Bring the barrel back up over the front shoulder before the hands come
    # down in front: straight from the wrap to the drop would pass the bat
    # through the chest.
    unwrap = pose(start,
                  two_hands=0.0,
                  hand=(0.22, -0.18, 1.55),
                  bat=(0.0, 0.3, 1.0),
                  fk={"UpperArm.L": (-0.3, 0.0, 0.5), "LowerArm.L": (-0.3, 0.0, 0.0)})
    return [(0.0, start), (0.18, pose(start, two_hands=0.0)), (0.29, unwrap), (0.4, drop),
            (0.65, flick), (1.0, flick)]


# ── Crouches: feet planted, arms keep their FK keys ─────────────────────────

def _crouch_base(drop, lean, back):
    return {
        "hips": (0.0, back, -drop, 0.0, 0.0, 0.0),
        "spine": (lean, 0.0, 0.0),
        "head": (-lean * 0.8, 0.0, 0.0),
        "look": None,
        "look_w": 0.0,
        "foot_l": (0.27, 0.0),
        "foot_r": (-0.27, 0.0),
        "knee_l": (0.5, -0.9, 0.5),
        "knee_r": (-0.5, -0.9, 0.5),
        "hand": None,
        "two_hands": 0.0,
        "fk": {},
    }


def _catcher():
    base = _crouch_base(0.42, 0.3, 0.06)

    def f(ph, p):
        s = math.sin(ph)
        p["hips"] = _add(base["hips"], (0.0, 0.0, 0.01 * s, 0, 0, 0))
        p["fk"] = {"UpperArm.L": (-1.15 + 0.04 * s, 0.0, 0.0), "UpperArm.R": (-0.55 - 0.04 * s, 0.0, 0.0),
                   "LowerArm.L": (-0.5, 0.0, 0.0)}
        return p
    return _rhythm_loop(base, 4, f)


def _ump_strike():
    crouch = _catcher()[0][1]
    up = pose(_crouch_base(0.14, 0.12, 0.02),
              fk={"UpperArm.L": (-0.3, 0.0, 0.0), "UpperArm.R": (-2.2, 0.0, -0.9),
                  "LowerArm.R": (-0.9, 0.0, 0.0)})
    return [(0.0, crouch), (0.5, up), (1.0, up)]


def _scoop():
    stand = _crouch_base(0.0, 0.0, 0.0)
    stand["foot_l"], stand["foot_r"] = (0.2, -0.05), (-0.2, 0.05)
    low = pose(stand, hips=(0.0, 0.08, -0.3, 0.0, 0.0, 0.0), spine=(0.75, 0.0, 0.0),
               head=(-0.5, 0.0, 0.0),
               fk={"UpperArm.L": (-0.55, 0.0, 0.25), "UpperArm.R": (-0.55, 0.0, -0.25),
                   "LowerArm.L": (-0.2, 0.0, 0.0), "LowerArm.R": (-0.2, 0.0, 0.0)})
    return [(0.0, stand), (0.5, low), (1.0, stand)]


POSED = {
    # name: (seconds, loop, keys)
    "BattingStance": (1.2, True, _stance_standard()),
    "StanceOpen": (1.2, True, _stance_open()),
    "StanceClosed": (1.2, True, _stance_closed()),
    "StanceWaggle": (1.2, True, _stance_waggle()),
    "BatterSwing": (0.42, False, _swing()),
    "FidgetBatTap": (0.8, False, _fidget_tap()),
    "FidgetHalfSwing": (0.9, False, _fidget_half_swing()),
    "CelebrateBatFlip": (0.85, False, _bat_flip()),
    "CatcherCrouch": (1.2, True, _catcher()),
    "UmpStrike": (0.5, False, _ump_strike()),
    "ScoopBall": (0.32, False, _scoop()),
}


# ── Solver ───────────────────────────────────────────────────────────────────

# The arm bones are exported rotated 180 degrees about X (their local +Y runs
# down the arm and +Z points back), so their IK pole angle is the legs'
# negated. With the legs' -pi/2 every elbow bent AWAY from its pole: lead
# elbows flared up level with the shoulder and back elbows folded up over it.
ARM_POLE_ANGLE = math.pi / 2

CONTROL_NAMES = ["CtlFoot.L", "CtlFoot.R", "CtlKnee.L", "CtlKnee.R", "CtlHand.R",
                 "CtlHand.L", "CtlBatTip", "CtlElbow.L", "CtlElbow.R", "CtlLook"]


def setup_controls(bpy, rig):
    """Empties + IK/track constraints on the rig. Removed by teardown()."""
    ctl = {}
    for name in CONTROL_NAMES:
        ob = bpy.data.objects.new(name, None)
        bpy.context.collection.objects.link(ob)
        ctl[name] = ob
    pbs = rig.pose.bones

    def ik(bone, target, pole, pole_angle=-math.pi / 2):
        c = pbs[bone].constraints.new("IK")
        c.target = ctl[target]
        c.pole_target = ctl[pole]
        c.pole_angle = pole_angle
        c.chain_count = 2
        return c

    cons = {
        "leg_l": ik("LowerLeg.L", "CtlFoot.L", "CtlKnee.L"),
        "leg_r": ik("LowerLeg.R", "CtlFoot.R", "CtlKnee.R"),
        "arm_r": ik("LowerArm.R", "CtlHand.R", "CtlElbow.R", ARM_POLE_ANGLE),
        "arm_l": ik("LowerArm.L", "CtlHand.L", "CtlElbow.L", ARM_POLE_ANGLE),
    }
    bat = pbs["Bat"].constraints.new("DAMPED_TRACK")
    bat.target = ctl["CtlBatTip"]
    bat.track_axis = "TRACK_Y"
    cons["bat"] = bat
    # Locked track: the head only turns about its own up axis (no roll), and
    # the pose's `head` rx tips it down onto the ball.
    look = pbs["Head"].constraints.new("LOCKED_TRACK")
    look.target = ctl["CtlLook"]
    look.track_axis = "TRACK_Z"
    look.lock_axis = "LOCK_Y"
    cons["look"] = look
    return ctl, cons


def teardown(bpy, rig, ctl):
    for pb in rig.pose.bones:
        for c in list(pb.constraints):
            pb.constraints.remove(c)
    for ob in ctl.values():
        bpy.data.objects.remove(ob, do_unlink=True)


def _norm(v):
    v = mathutils.Vector(v)
    return v.normalized() if v.length > 1e-9 else mathutils.Vector((0, 0, 1))


def _apply(rig, ctl, cons, p):
    pbs = rig.pose.bones
    for pb in pbs:
        pb.rotation_euler = (0, 0, 0)
        pb.location = (0, 0, 0)
    dx, dy, dz, yaw, pitch, roll = p["hips"]
    # Hips bone-local: loc (x, z, -y) in model space; rot (pitch, yaw, roll).
    pbs["Hips"].location = (dx, dz, -dy)
    pbs["Hips"].rotation_euler = (pitch, yaw, roll)
    pbs["Spine"].rotation_euler = p["spine"]
    pbs["Head"].rotation_euler = p["head"]
    # Seed a bend: Blender's IK cannot pick a bend direction for a chain
    # that starts dead straight (the rest pose), so knees and elbows start
    # slightly flexed and the solver (aimed by the poles) takes it from there.
    for side in ("L", "R"):
        pbs[f"LowerLeg.{side}"].rotation_euler = (0.3, 0.0, 0.0)
        pbs[f"LowerArm.{side}"].rotation_euler = (-0.3, 0.0, 0.0)
    for bone, rot in p["fk"].items():
        pbs[bone].rotation_euler = rot
    for side in ("L", "R"):
        fx, fy = p[f"foot_{side.lower()}"]
        ctl[f"CtlFoot.{side}"].location = (fx, fy, ANKLE_Z)
        ctl[f"CtlKnee.{side}"].location = p[f"knee_{side.lower()}"]
    look = p["look"]
    cons["look"].influence = p["look_w"] if look is not None else 0.0
    ctl["CtlLook"].location = look if look is not None else (0, -20, 1.6)
    hand = p["hand"]
    if hand is None:
        for key in ("arm_r", "arm_l", "bat"):
            cons[key].influence = 0.0
        return
    d = _norm(p["bat"])
    h = mathutils.Vector(hand)
    ctl["CtlHand.R"].location = h
    ctl["CtlBatTip"].location = h + d * BAT_LEN
    ctl["CtlHand.L"].location = h - d * GRIP_GAP
    ctl["CtlElbow.R"].location = p["elbow_r"]
    ctl["CtlElbow.L"].location = p["elbow_l"]
    cons["arm_r"].influence = 1.0
    cons["bat"].influence = 1.0
    cons["arm_l"].influence = p["two_hands"]


def _sample(keys, frac, loop):
    """Blend the pose dicts at `frac` channel by channel."""
    out = {}
    first = keys[0][1]
    for name, value in first.items():
        if name == "fk":
            bones = set()
            for _, k in keys:
                bones |= set(k["fk"])
            out["fk"] = {b: _hermite([(t, k["fk"].get(b, (0.0, 0.0, 0.0))) for t, k in keys], frac, loop)
                         for b in bones}
        elif name in ("look", "hand"):
            # Discrete on/off channels: hold the nearest earlier key's mode.
            mode = [(t, k[name]) for t, k in keys]
            prev = [v for t, v in mode if t <= frac + 1e-9]
            cur = prev[-1] if prev else mode[0][1]
            if cur is None:
                out[name] = None
            else:
                out[name] = _hermite([(t, v if v is not None else cur) for t, v in mode], frac, loop)
        elif name == "bat":
            out[name] = tuple(_norm(_hermite([(t, tuple(_norm(k[name]))) for t, k in keys], frac, loop)))
        else:
            out[name] = _hermite([(t, k[name]) for t, k in keys], frac, loop)
    return out


BONE_ORDER = ["Hips", "Spine", "Head", "UpperArm.L", "LowerArm.L", "UpperArm.R", "LowerArm.R",
              "UpperLeg.L", "LowerLeg.L", "UpperLeg.R", "LowerLeg.R", "Bat"]


def solve_clip(bpy, rig, ctl, cons, seconds, loop, keys):
    """Per-frame solve; returns {frame: {bone: (loc, euler)}} visual pose."""
    last = 1 + round(seconds * FPS)
    frames = {}
    prev = {}
    for frame in range(1, last + 1):
        frac = (frame - 1) / (last - 1)
        _apply(rig, ctl, cons, _sample(keys, frac, loop))
        bpy.context.view_layer.update()
        # Constraint results live on the evaluated copy, not the original.
        ev = rig.evaluated_get(bpy.context.evaluated_depsgraph_get())
        out = {}
        for name in BONE_ORDER:
            pb = ev.pose.bones[name]
            local = ev.convert_space(pose_bone=pb, matrix=pb.matrix, from_space="POSE", to_space="LOCAL")
            loc, rot, _ = local.decompose()
            eul = rot.to_euler("XYZ", prev[name]) if name in prev else rot.to_euler("XYZ")
            prev[name] = eul
            out[name] = (tuple(loc), tuple(eul))
        frames[frame] = out
    return frames
