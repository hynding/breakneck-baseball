//! Procedural rig animation — the single pathway through which rigs move.
//!
//! Systems never rotate rig parts directly; they insert a [`Playing`] clip on
//! a rig root (or the bat pivot) and a backend poses it every frame: glTF
//! rigs (`RigPlayer`-tagged) drive an `AnimationGraph`'s `AnimationPlayer` via
//! `drive_graph_rigs`, while `Blocky` rigs keep the procedural `sample_clips`
//! sampler — the two backends never touch the same entity, so callers only
//! ever see the one [`Playing`] protocol. Likewise all locomotion goes through
//! [`MoveIntent`], so a human controller can later drive a fielder by writing
//! the same component the CPU choreography writes.
//!
//! Split into [`poses`] (pure clip → rotation/offset math) and [`driver`]
//! (the two `Playing` backends, locomotion, and the Swing Meter's stance
//! sink) — this module keeps the clip catalogue, the shared marker/component
//! types every rig carries, and the plugin wiring.

use bevy::prelude::*;

use crate::game::GameState;
use crate::game::appearance::{CelebrationId, FidgetId, StanceId};

mod driver;
mod poses;

pub use poses::bat_idle_rotation;

use driver::{
    drive_graph_rigs, idle_graph_rigs, locomote, meter_stance_sink, ride_the_mound, sample_clips,
    settle_graph_removed, settle_removed,
};

/// Every animation the game can play, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimClip {
    /// Pitcher rocks back, throwing arm winds up, leg kicks.
    WindUp,
    /// Pitcher's arm whips through release.
    ThrowRelease,
    /// Looping run for any moving rig.
    RunCycle,
    /// Crouch-and-scoop for gathering a grounder.
    ScoopBall,
    /// Glove arm goes straight up to receive a ball.
    GloveUp,
    /// Bat pivot sweeps through the zone (poses the entity itself).
    SwingBat,
    /// Bat pivot returns to the shoulder (poses the entity itself).
    RecoverSwing,
    /// Catcher's receiving stance: knees bent, glove presented. Loops
    /// through the whole pitch duel.
    CatcherCrouch,
    /// Umpire: a called/swinging strike — rises a little out of the crouch
    /// and punches the right arm up and out (TODO 104).
    UmpStrike,
    /// Umpire: strike three, or an out at a bag — stands, winds, and rings
    /// him up.
    UmpPunchOut,
    /// Umpire: safe — both arms sweep out to the sides.
    UmpSafe,
    /// Full-extension dive: body pitches forward and drops, arms out.
    Dive,
    /// Off the ground with the glove arm straight up, for a ball over the
    /// fielder's head.
    Leap,
    /// Feet-first slide into a bag: body leans back and drops low.
    Slide,
    /// The full swing from the launch position: stride, hips open first
    /// while the hands stay back, bat flat through the zone at
    /// [`BATTER_SWING_CONTACT_FRACTION`], extension, roll-over and a high
    /// finish with the back foot pivoted (the blocky fallback's bat pivot
    /// plays [`AnimClip::SwingBat`] in parallel).
    BatterSwing,
    /// Held right-handed batting stance, the balanced default: feet a bit
    /// wider than the shoulders, knees flexed, hands by the back shoulder
    /// with the bat at about 45 degrees, eyes on the pitcher, and a slow
    /// weight rock and hand pump so it never reads as frozen. Loops through
    /// the duel until the swing or the ball being put in play releases it.
    BattingStance,
    /// Neutral resting stance the glTF driver settles rigs into. Loops.
    Idle,
    /// Personality batting stance: the open crouch (front foot pulled off the
    /// plate, wide base, sunk hips, bat laid back flat). Loops. Like every
    /// batting clip it is IK-solved in `tools/posed_clips.py`: feet planted,
    /// both hands on the bat, head on the pitcher.
    StanceOpen,
    /// Personality batting stance: tall and closed, narrow base, hands high
    /// and the bat nearly straight up. Loops.
    StanceClosed,
    /// Personality batting stance: hands high behind the ear, the barrel
    /// waggling in loops toward the pitcher, knees bouncing in time. Loops.
    StanceWaggle,
    /// Fidget: dips the bat barrel to the plate and back. Starts and ends on
    /// the `BattingStance` hold so chaining back into a stance is seamless.
    FidgetBatTap,
    /// Fidget: a partial practice unwind and back, arms riding the torso.
    /// Starts and ends on the `BattingStance` hold.
    FidgetHalfSwing,
    /// Celebration: arms sweep up and out, the bat flicks skyward, chest
    /// opens. Chained via `Playing::then` right after `BatterSwing`, so its
    /// frame 0 matches `BatterSwing`'s real end pose.
    CelebrateBatFlip,
    /// Reaction: the glove-side arm pumps twice overhead. The home-run
    /// batter's default celebration when he has no authored one.
    FistPump,
    /// Reaction: right hand to the cap brim and a nod — the pitcher after a
    /// strikeout.
    CapTip,
    /// Reaction: a slumped, head-down walk. Loops while the struck-out
    /// batter walks off (a gait, like `RunCycle` — see [`is_gait`]).
    DejectedWalk,
    /// Reaction: a hop with one hand thrown up — the batting side's runners
    /// after a walk-off.
    HighFive,
}

/// Where in `BatterSwing`'s play-through the bat comes through the zone:
/// the authored clip (tools/build_player.py) whips the arms across between
/// f = 0.3 and 0.4, and the blocky fallback (`poses.rs`) peaks its sweep at
/// 0.5. Flow judges the swing `flow::SWING_CONTACT_SECS` after the press,
/// which is pinned to this fraction of the clip (see `mod.test.rs`) so the
/// ball leaves the bat on the frame the bat visibly gets there.
pub const BATTER_SWING_CONTACT_FRACTION: f32 = 0.35;

impl AnimClip {
    /// Seconds one play-through lasts.
    pub fn duration(self) -> f32 {
        match self {
            AnimClip::WindUp => 0.5,
            AnimClip::ThrowRelease => 0.22,
            AnimClip::RunCycle => 0.45,
            AnimClip::ScoopBall => 0.32,
            AnimClip::GloveUp => 0.28,
            AnimClip::SwingBat => 0.16,
            AnimClip::RecoverSwing => 0.25,
            AnimClip::CatcherCrouch => 1.2,
            AnimClip::UmpStrike => 0.5,
            AnimClip::UmpPunchOut => 0.9,
            AnimClip::UmpSafe => 0.7,
            AnimClip::Dive => 0.5,
            AnimClip::Leap => 0.6,
            AnimClip::Slide => 0.6,
            AnimClip::BatterSwing => 0.42,
            AnimClip::BattingStance => 1.2,
            // A slow breath (the idle "breathing layer"): rigs at rest loop
            // it, each from its own phase (`driver::start_clip`).
            AnimClip::Idle => 3.0,
            AnimClip::StanceOpen => 1.2,
            AnimClip::StanceClosed => 1.2,
            AnimClip::StanceWaggle => 1.2,
            AnimClip::FidgetBatTap => 0.8,
            AnimClip::FidgetHalfSwing => 0.9,
            AnimClip::CelebrateBatFlip => 0.85,
            AnimClip::FistPump => 0.85,
            AnimClip::CapTip => 1.1,
            AnimClip::DejectedWalk => 1.0,
            AnimClip::HighFive => 1.0,
        }
    }

    /// Clips that repeat until the component is removed.
    pub fn looping(self) -> bool {
        matches!(
            self,
            AnimClip::RunCycle
                | AnimClip::CatcherCrouch
                | AnimClip::Idle
                | AnimClip::BattingStance
                | AnimClip::StanceOpen
                | AnimClip::StanceClosed
                | AnimClip::StanceWaggle
                | AnimClip::DejectedWalk
        )
    }
}

/// Clips a moving rig walks or runs on. `locomote` starts `RunCycle` for a
/// mover with nothing playing and sheds any gait once the rig has no target,
/// so a rig never jogs (or trudges) in place.
pub fn is_gait(clip: AnimClip) -> bool {
    matches!(clip, AnimClip::RunCycle | AnimClip::DejectedWalk)
}

/// StyleSet → clip resolution. Lives here (not appearance.rs) so the schema
/// module stays serde-pure with no animation dependency.
pub fn stance_clip(id: StanceId) -> AnimClip {
    match id {
        StanceId::Standard => AnimClip::BattingStance,
        StanceId::OpenCrouch => AnimClip::StanceOpen,
        StanceId::UprightClosed => AnimClip::StanceClosed,
        StanceId::BatWaggle => AnimClip::StanceWaggle,
    }
}

pub fn fidget_clip(id: FidgetId) -> AnimClip {
    match id {
        FidgetId::BatTap => AnimClip::FidgetBatTap,
        FidgetId::HalfSwing => AnimClip::FidgetHalfSwing,
    }
}

pub fn celebration_clip(id: CelebrationId) -> Option<AnimClip> {
    match id {
        CelebrationId::Standard => None,
        CelebrationId::BatFlip => Some(AnimClip::CelebrateBatFlip),
    }
}

/// Any of the four held batting stances (shared or personal).
pub fn is_stance(clip: AnimClip) -> bool {
    matches!(
        clip,
        AnimClip::BattingStance
            | AnimClip::StanceOpen
            | AnimClip::StanceClosed
            | AnimClip::StanceWaggle
    )
}

/// Either idle fidget (helmet tap, practice half-swing) — the clips
/// `player::batter_stance`'s continuation-cut arm replaces the instant the
/// duel leaves `Phase::PrePitch`, so a fidget never survives into the
/// windup or blocks a swing press (`player::trigger_swing`'s stance-only
/// gate).
pub fn is_fidget(clip: AnimClip) -> bool {
    matches!(clip, AnimClip::FidgetBatTap | AnimClip::FidgetHalfSwing)
}

/// Insert to suppress idle fidgets outright — the scripted e2e harness
/// does (a fidget replaces the batter's Playing state mid-script, which
/// perturbs timing-sensitive drivers even though swings can interrupt it).
/// The `JuiceDisabled` pattern.
#[derive(Resource)]
pub struct FidgetsDisabled;

/// What a rig is currently playing. Insert to start, remove to stop; the
/// sampler chains to `next` when a one-shot clip finishes.
#[derive(Component)]
pub struct Playing {
    pub clip: AnimClip,
    pub timer: Timer,
    pub next: Option<AnimClip>,
}

impl Playing {
    pub fn new(clip: AnimClip) -> Self {
        let mode = if clip.looping() {
            TimerMode::Repeating
        } else {
            TimerMode::Once
        };
        Self {
            clip,
            timer: Timer::from_seconds(clip.duration(), mode),
            next: None,
        }
    }

    pub fn then(clip: AnimClip, next: AnimClip) -> Self {
        Self {
            next: Some(next),
            ..Self::new(clip)
        }
    }
}

/// Which limb a joint entity poses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimbKind {
    ArmL,
    ArmR,
    LegL,
    LegR,
}

/// Marks a poseable joint (direct child of a rig root). The joint sits at the
/// shoulder/hip and the limb mesh hangs below it, so rotating the joint
/// swings the limb.
#[derive(Component)]
pub struct RigLimb {
    pub kind: LimbKind,
}

/// Movement order for a rig: written by choreography (or, later, a human
/// controller), consumed by [`locomote`](driver::locomote). Cleared on
/// arrival.
#[derive(Component, Default)]
pub struct MoveIntent {
    pub target: Option<Vec3>,
    /// Metres per second.
    pub speed: f32,
}

/// A rig root's resting height, captured at spawn — the reference the
/// sampler's root-drop channel offsets from (crouches and scoops actually
/// lower the body) and `settle_removed` restores.
#[derive(Component)]
pub struct RigBaseY(pub f32);

/// The way a rig faces when it has nowhere to go: `locomote` turns it back
/// to this on arrival. Fielders and the pitcher carry it (they face the
/// plate); runners keep the heading they arrived on.
#[derive(Component)]
pub struct RestFacing(pub Quat);

/// A rig that stands on the pitcher's mound and may run off it: its resting
/// height follows the slope (`driver::ride_the_mound`).
#[derive(Component)]
pub struct MoundFooting {
    /// The top of the mound (the rig's spot on the rubber).
    pub centre: Vec3,
    /// Where the slope meets the infield, metres from `centre`.
    pub radius: f32,
    /// How far the top stands above the infield.
    pub rise: f32,
}

impl MoundFooting {
    /// The resting height of a rig standing at `at`.
    pub fn height_at(&self, at: Vec3) -> f32 {
        let d = Vec2::new(at.x - self.centre.x, at.z - self.centre.z).length();
        let t = (d / self.radius).min(1.0);
        self.centre.y - self.rise * t * t
    }
}

// ── Plugin ────────────────────────────────────────────────────────────────────

pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // `locomote` only ever drives real gameplay movers (fielders,
                // runners) and `meter_stance_sink` only the Swing Meter's
                // batting-adapter feedback — both stay `Playing`-only. The
                // five clip-driver systems between them widen to
                // `dressing_active` so the Creator's preview rig (`--features
                // debug`) is posed by the exact same drivers gameplay uses;
                // `.chain()` still orders every system here regardless of
                // which run condition gates it.
                locomote.run_if(in_state(GameState::Playing)),
                ride_the_mound.run_if(in_state(GameState::Playing)),
                drive_graph_rigs.run_if(crate::game::dressing_active),
                settle_graph_removed.run_if(crate::game::dressing_active),
                idle_graph_rigs.run_if(crate::game::dressing_active),
                sample_clips.run_if(crate::game::dressing_active),
                settle_removed.run_if(crate::game::dressing_active),
                // Composes the meter's stance-sink over `RigBaseY` last, so it
                // wins the batter root's y after `settle_removed`/`sample_clips`
                // have restored it.
                meter_stance_sink.run_if(in_state(GameState::Playing)),
            )
                .chain()
                // Locomotion applies the `MoveIntent`s fielding/runner wrote
                // this frame — pinned last in the gameplay pipeline (see
                // `GameplayOrder`).
                .in_set(crate::game::GameplayOrder::Rigs),
        );
    }
}

#[cfg(test)]
#[path = "mod.test.rs"]
mod tests;
