//! The thumb buttons: everything a keyboard or pad does with its second and
//! third buttons, on the glass. Which ones are up depends on what the player
//! can do right now — the running game and the manager's calls between
//! pitches, the switch and the dive while a ball is chased, a little diamond
//! of bases once it is in a fielder's hand.
//!
//! [`thumb_buttons`] decides the set and where each one sits; the translator
//! hit-tests that list and the overlay paints the same one
//! ([`ThumbButtons`]), so a button can't be drawn where it isn't live. A
//! finger that lands on one is the button's until it lifts: never the stick,
//! never a second-finger action.

use bevy::ecs::system::SystemParam;

use super::*;
use crate::game::ball::Baseball;
use crate::game::fielding::ActivePlay;
use crate::game::flow::LeadState;
use crate::game::rules::Bases;
use crate::game::settings::{FieldingControl, RunningControl};
use crate::game::variant::{FieldSpec, Ruleset};

/// What a thumb button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbAction {
    /// Offense, between pitches: the steal call.
    Steal,
    /// Offense, between pitches: square to bunt, or pull back.
    Bunt,
    /// Defense, between pitches: throw over to the lead runner's bag.
    Pickoff,
    /// Defense, between pitches: the intentional walk.
    Walk,
    /// Offense, ball in play: send the lead runner, or hold him.
    Send,
    Hold,
    /// Defense, ball in play: hand the ball to the next fielder, or leave
    /// this one's feet for it.
    Switch,
    Dive,
    /// Defense, ball in hand: throw to a base (`base_count()` = home), or
    /// to the cutoff man.
    Throw(usize),
    Cutoff,
}

/// One button on the glass: a circle inscribed in `rect` (window pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbButton {
    pub action: ThumbAction,
    pub rect: Rect,
    pub label: &'static str,
}

impl ThumbButton {
    /// Whether a touch at `pos` is on it (the drawn circle, not its corners).
    pub fn contains(&self, pos: Vec2) -> bool {
        pos.distance(self.rect.center()) <= self.rect.width() * 0.5
    }
}

/// The most buttons up at once (four bases and the cutoff man).
pub const MAX_THUMB_BUTTONS: usize = 6;

/// The buttons that are up this frame; empty when touch isn't playing.
#[derive(Resource, Default, Clone, Debug, PartialEq)]
pub struct ThumbButtons(pub Vec<ThumbButton>);

/// Everything the set of buttons depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbFacts {
    pub batting: bool,
    pub phase: Phase,
    /// The walk-up hold or a pickoff in the air: nothing to call yet.
    pub busy: bool,
    /// A runner can steal, so he can be picked off too.
    pub runner_can_go: bool,
    /// First is open behind a runner: when a walk is worth giving.
    pub walk_worth_it: bool,
    pub anyone_on: bool,
    pub fielding: FieldingControl,
    pub running: RunningControl,
    pub chasing: bool,
    /// A fielder has the ball and the throw is his to make.
    pub holding: bool,
    /// He is out where a cutoff man is some use.
    pub deep: bool,
}

/// Button sizes and places, as fractions of the window's smaller side,
/// measured from the bottom-right corner. MAIN is where the SWING button
/// sits; the other two are left of it, clear of it and of the Zone Pad.
const MAIN: (Vec2, f32) = (Vec2::new(0.14, 0.18), 0.10);
const LEFT: (Vec2, f32) = (Vec2::new(0.36, 0.12), 0.085);
const LEFT_UP: (Vec2, f32) = (Vec2::new(0.36, 0.30), 0.085);
/// The base diamond: its centre, how far out its corners are, their size.
const DIAMOND: Vec2 = Vec2::new(0.255, 0.255);
const DIAMOND_OUT: f32 = 0.16;
const DIAMOND_R: f32 = 0.08;
const DIAMOND_CUT_R: f32 = 0.07;
/// The corner all of it fits in, which the HUD cards keep out of.
const ZONE: f32 = 0.50;

/// A gather further out than this (m) has a cutoff man between it and home.
const DEEP_M: f32 = 50.0;

fn circle(size: Vec2, (from_corner, r): (Vec2, f32)) -> Rect {
    let s = size.min_element();
    Rect::from_center_half_size(size - from_corner * s, Vec2::splat(r * s))
}

/// The screen corner the thumb buttons live in.
pub fn thumb_zone_rect(size: Vec2) -> Rect {
    let s = size.min_element();
    Rect::from_corners(size - Vec2::splat(ZONE * s), size)
}

/// The stick direction that picks `base` for a throw — `rules::aimed_base`
/// read backwards.
pub(super) fn aim_at_base(base: usize, field: &FieldSpec) -> Vec2 {
    field.base_positions.get(base).map_or(Vec2::NEG_Y, |p| {
        // World → aim is its own inverse (the x flip).
        Vec2::new(rules::aim_to_world_x(p.x), p.z).normalize_or_zero()
    })
}

/// The buttons up for `facts` on a window of `size`.
pub fn thumb_buttons(size: Vec2, facts: &ThumbFacts, field: &FieldSpec) -> Vec<ThumbButton> {
    use ThumbAction::*;
    let mut up = Vec::new();
    let mut add = |action, place, label| {
        up.push(ThumbButton {
            action,
            rect: circle(size, place),
            label,
        });
    };
    let f = facts;
    match f.phase {
        Phase::PrePitch | Phase::WindUp if f.busy => {}
        Phase::PrePitch | Phase::WindUp if f.batting => {
            if f.runner_can_go {
                add(Steal, LEFT_UP, "STEAL");
            }
            if f.phase == Phase::PrePitch {
                add(Bunt, LEFT, "BUNT");
            }
        }
        Phase::PrePitch => {
            if f.runner_can_go {
                add(Pickoff, LEFT, "PICK\nOFF");
            }
            if f.walk_worth_it {
                add(Walk, LEFT_UP, "WALK");
            }
        }
        Phase::InPlay if f.batting => {
            // (By hand, the batter is a runner like any other.)
            if f.running == RunningControl::Manual
                || (f.running == RunningControl::Assisted && f.anyone_on)
            {
                add(Send, MAIN, "SEND");
                add(Hold, LEFT, "HOLD");
            }
        }
        Phase::InPlay if f.fielding == FieldingControl::Auto => {}
        Phase::InPlay if f.chasing => {
            add(Dive, MAIN, "DIVE");
            add(Switch, LEFT, "SWITCH");
        }
        Phase::InPlay if f.holding => {
            // The diamond as the camera sees it, wherever this park's bases are.
            let mut corners: Vec<Vec2> = field
                .base_positions
                .iter()
                .map(|p| Vec2::new(rules::aim_to_world_x(p.x), p.z))
                .collect();
            corners.push(Vec2::ZERO);
            let middle = corners.iter().sum::<Vec2>() / corners.len() as f32;
            const NAMES: [&str; 4] = ["1B", "2B", "3B", "4B"];
            for (b, corner) in corners.iter().enumerate() {
                // Every base the same way out: a lopsided yard's
                // still has to be hit by a thumb.
                let out = (*corner - middle).normalize_or(Vec2::NEG_Y) * DIAMOND_OUT;
                // `circle` measures from the bottom-right corner, so both
                // axes run the other way.
                let home = b == field.base_count();
                let label = if home {
                    "HOME"
                } else {
                    NAMES.get(b).copied().unwrap_or("")
                };
                add(
                    Throw(b),
                    (DIAMOND + Vec2::new(-out.x, out.y), DIAMOND_R),
                    label,
                );
            }
            if f.deep {
                add(Cutoff, (DIAMOND, DIAMOND_CUT_R), "CUT");
            }
        }
        _ => {}
    }
    up
}

/// The game state behind [`ThumbFacts`]. All optional: the translator also
/// runs in test apps (and for a frame at game start) without a park.
#[derive(SystemParam)]
pub struct ThumbState<'w, 's> {
    bases: Option<Res<'w, Bases>>,
    field: Option<Res<'w, FieldSpec>>,
    ruleset: Option<Res<'w, Ruleset>>,
    active: Option<Res<'w, ActivePlay>>,
    lead: Option<Res<'w, LeadState>>,
    ball: Query<'w, 's, &'static Transform, With<Baseball>>,
}

impl ThumbState<'_, '_> {
    /// The buttons up for `team`'s player this frame.
    pub(super) fn buttons(
        &self,
        size: Vec2,
        play: &Play,
        batting: bool,
        settings: &Settings,
    ) -> Vec<ThumbButton> {
        let (Some(bases), Some(field), Some(ruleset)) = (&self.bases, &self.field, &self.ruleset)
        else {
            return Vec::new();
        };
        let anyone_on = (0..bases.count()).any(|b| bases.is_occupied(b));
        let called = self.lead.as_ref().is_some_and(|l| l.called);
        let live = play.phase == Phase::InPlay && !play.is_resolved();
        let active = self.active.as_ref().filter(|_| live);
        let facts = ThumbFacts {
            batting,
            // A decided play has nothing left to press.
            phase: if play.phase == Phase::InPlay && !live {
                Phase::Result
            } else {
                play.phase
            },
            busy: play.walkup_active() || play.duel_throw().is_some(),
            runner_can_go: rules::steal_candidate(bases).is_some() && !(batting && called),
            walk_worth_it: anyone_on && !bases.is_occupied(0),
            anyone_on,
            fielding: settings.fielding,
            running: settings.running,
            chasing: active.is_some_and(|a| a.chaser().is_some()),
            // Yard rules throw at the runner on their own.
            holding: !ruleset.counts.peg_outs && active.is_some_and(|a| a.throw_is_open()),
            deep: self.ball.iter().any(|tf| {
                Vec2::new(tf.translation.x, tf.translation.z).length() > DEEP_M * field.hit_scale
            }),
        };
        thumb_buttons(size, &facts, field)
    }

    /// The stick direction for a throw to `base`.
    pub(super) fn aim_at(&self, base: usize) -> Vec2 {
        self.field
            .as_ref()
            .map_or(Vec2::ZERO, |f| aim_at_base(base, f))
    }
}

#[cfg(test)]
#[path = "buttons.test.rs"]
mod tests;
