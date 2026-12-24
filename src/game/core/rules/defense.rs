//! Who does what on defense: each fielder's position read off the park's
//! spots, where he sets up for the situation, and which bag he covers on a
//! ball in play or a throw from the battery. Per docs/BASEBALL.md,
//! "Infield duties". Pure and deterministic, like the rest of `rules`.

use bevy::math::{Vec2, Vec3};

use crate::game::roster::Bats;
use crate::game::variant::FieldSpec;
use crate::game::{ScoreBoard, Team};

use super::Bases;

/// A fielder's position. Parks whose spots don't read as a regular
/// diamond defense (the yard's handful of kids) have none, and their
/// fielders keep the plain nearest-man rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Catcher,
    First,
    Second,
    Short,
    Third,
    Outfield,
    /// Never read off the spots (the pitcher stands on the rubber): only
    /// named as the man who covers first when the first baseman fields.
    Pitcher,
}

/// What the defense sets up for besides the runners: the outs, whether it
/// is late and close — the seventh inning on (of nine) with the game tied or
/// a run apart, when the run on third is the one that matters — and which
/// side the batter hits from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    pub outs: u32,
    pub late_and_close: bool,
    pub bats: Bats,
}

impl Situation {
    /// The situation on `score` in a game of `innings` regulation innings.
    pub fn of(score: &ScoreBoard, innings: u32) -> Self {
        let (fielding, batting) = match score.fielding_team() {
            Team::Home => (score.home_runs, score.away_runs),
            Team::Away => (score.away_runs, score.home_runs),
        };
        Self {
            outs: score.outs,
            late_and_close: score.inning + 2 >= innings.max(1) && fielding.abs_diff(batting) <= 1,
            bats: Bats::Right,
        }
    }

    /// The same situation with `bats` at the plate.
    pub fn facing(self, bats: Bats) -> Self {
        Self { bats, ..self }
    }
}

/// How far beyond the bag at second a fielder still counts as an
/// infielder (the middle infielders play ~6 m behind it).
const INFIELD_REACH_M: f32 = 14.0;
/// Double-play depth: with a force at second, the middle infielders cheat
/// this far toward the bag ("two steps over and two steps in").
const DOUBLE_PLAY_CHEAT_M: f32 = 3.0;
/// Where the first baseman holds a runner: on the bag, a step toward the
/// mound off its home-plate side.
const HOLD_STEP_M: f32 = 0.7;
/// Infield in: the middle infielders come in to this fraction of the bag at
/// second's distance from the plate, in front of the base line.
const INFIELD_IN_DEPTH: f32 = 0.8;
/// Corners in (first and third basemen), toward the plate.
const CORNERS_IN_M: f32 = 4.0;
/// How far every fielder but the catcher shades toward the batter's pull
/// side, as an angle about the plate. The CPU's batted balls average 2.1°
/// to the pull side of straight away (measured over 641 fair balls in the
/// realism sim), so the defense leans by that much: ~1 m for an infielder,
/// ~3 m for an outfielder.
const PULL_SHADE_DEG: f32 = 2.0;

/// `spot` turned about the plate by `deg` toward +X (negative toward −X).
fn turned(spot: Vec3, deg: f32) -> Vec3 {
    let (s, c) = deg.to_radians().sin_cos();
    Vec3::new(spot.x * c + spot.z * s, spot.y, spot.z * c - spot.x * s)
}

/// The world-X sign of the batter's pull side: the third-base side for a
/// right-handed hitter, the first-base side for a lefty.
pub fn pull_side(field: &FieldSpec, bats: Bats) -> f32 {
    field.bag(2).x.signum() * bats.mirror()
}

/// Each fielder's position, by index into `field.fielder_positions`, or
/// `None` when the spots aren't a regular nine-man defense (three bases, a
/// catcher, one man nearest each of first and third, two up the middle).
pub fn positions(field: &FieldSpec) -> Option<Vec<Position>> {
    if field.base_count() != 3 || !field.zones.is_empty() {
        return None;
    }
    let spots = &field.fielder_positions;
    let second_depth = flat(field.bag(1)).length();
    let mut out = vec![Position::Outfield; spots.len()];
    let mut infield = Vec::new();
    for (i, spot) in spots.iter().enumerate() {
        if spot.z < 0.0 {
            out[i] = Position::Catcher;
        } else if flat(*spot).length() < second_depth + INFIELD_REACH_M {
            infield.push(i);
        }
    }
    if infield.len() != 4 || out.iter().filter(|p| **p == Position::Catcher).count() != 1 {
        return None;
    }
    let nearest = |pool: &[usize], to: Vec3| {
        pool.iter()
            .copied()
            .min_by(|&a, &b| {
                flat(spots[a] - to)
                    .length()
                    .total_cmp(&flat(spots[b] - to).length())
            })
            .expect("non-empty pool")
    };
    let first = nearest(&infield, field.bag(0));
    infield.retain(|&i| i != first);
    let third = nearest(&infield, field.bag(2));
    infield.retain(|&i| i != third);
    out[first] = Position::First;
    out[third] = Position::Third;
    // The two left are the middle: the one on first's side is the second
    // baseman.
    let first_side = field.bag(0).x.signum();
    for i in infield {
        out[i] = if spots[i].x.signum() == first_side {
            Position::Second
        } else {
            Position::Short
        };
    }
    let count = |p| out.iter().filter(|q| **q == p).count();
    (count(Position::Second) == 1 && count(Position::Short) == 1).then_some(out)
}

/// The index of the fielder playing `pos`, if any.
pub fn fielder_at(roles: &[Position], pos: Position) -> Option<usize> {
    roles.iter().position(|p| *p == pos)
}

/// Where fielder `index` sets up before the pitch, for the runners on and
/// the situation. Everyone but the catcher shades a touch toward the
/// batter's pull side ([`PULL_SHADE_DEG`]); then:
///
/// - the first baseman holds a runner on first when second is open;
/// - late and close with a runner on third and fewer than two out, the
///   infield plays in to cut the run off at the plate;
/// - late and close with nobody out, a runner on first or second and third
///   open, the corners come in for the bunt;
/// - otherwise, with a force at second and fewer than two out, the middle
///   infielders play at double-play depth.
///
/// Everyone else, and every park without positions, stands at his spot.
pub fn set_spot(field: &FieldSpec, index: usize, bases: &Bases, sit: Situation) -> Vec3 {
    let spot = field
        .fielder_positions
        .get(index)
        .copied()
        .unwrap_or(Vec3::ZERO);
    let Some(roles) = positions(field) else {
        return spot;
    };
    let spot = match roles.get(index) {
        Some(Position::Catcher) | None => spot,
        Some(_) => turned(spot, PULL_SHADE_DEG * pull_side(field, sit.bats)),
    };
    let on = |b: usize| bases.is_occupied(b);
    let infield_in = sit.late_and_close && on(2) && sit.outs < 2;
    let bunt = sit.late_and_close && sit.outs == 0 && (on(0) || on(1)) && !on(2);
    let corners_in = infield_in || bunt;
    let toward_plate = |by: f32| spot - flat(spot).normalize_or_zero() * by;
    match roles.get(index) {
        Some(Position::First) if on(0) && !on(1) => {
            let bag = field.bag(0);
            let mound = Vec3::new(0.0, 0.0, field.pitch_distance);
            bag + flat(mound - bag).normalize_or_zero() * HOLD_STEP_M
        }
        Some(Position::First | Position::Third) if corners_in => toward_plate(CORNERS_IN_M),
        Some(Position::Second | Position::Short) if infield_in => {
            let depth = flat(field.bag(1)).length() * INFIELD_IN_DEPTH;
            flat(spot).normalize_or_zero() * depth
        }
        Some(Position::Second | Position::Short) if on(0) && sit.outs < 2 => {
            let to_bag = flat(field.bag(1) - spot);
            spot + to_bag.normalize_or_zero() * DOUBLE_PLAY_CHEAT_M.min(to_bag.length())
        }
        _ => spot,
    }
}

/// Every fielder's [`set_spot`], in index order.
pub fn set_spots(field: &FieldSpec, bases: &Bases, sit: Situation) -> Vec<Vec3> {
    (0..field.fielder_positions.len())
        .map(|i| set_spot(field, i, bases, sit))
        .collect()
}

/// Who covers `base` (0 first, 1 second, 2 third, 3 home) on a ball in play
/// toward `ball` (where it lands or is cut off), when `busy` is the
/// position playing it: the first baseman has first, the third baseman
/// third, the catcher home. Second goes to the middle infielder away from
/// the ball (the second baseman on a ball to the left side, the shortstop
/// on one to the right), since the other one fields it or goes out as the
/// cutoff man. When the man whose bag it is plays the ball, the pitcher
/// takes first and the shortstop third. `None` leaves the bag to the
/// nearest free man.
pub fn cover_for(
    field: &FieldSpec,
    base: usize,
    ball: Vec3,
    busy: Option<Position>,
) -> Option<Position> {
    let left_side = ball.x * field.bag(2).x > 0.0;
    let duty = match base {
        0 => Position::First,
        1 if left_side => Position::Second,
        1 => Position::Short,
        2 => Position::Third,
        3 => Position::Catcher,
        _ => return None,
    };
    if Some(duty) != busy {
        return Some(duty);
    }
    match duty {
        Position::First => Some(Position::Pitcher),
        Position::Third => Some(Position::Short),
        Position::Second => Some(Position::Short),
        Position::Short => Some(Position::Second),
        _ => None,
    }
}

/// The middle infielder who goes out as the cutoff man on a ball to the
/// outfield: the shortstop on the left side and up the middle, the second
/// baseman on the right side.
pub fn cutoff_for(field: &FieldSpec, ball: Vec3) -> Position {
    if ball.x * field.bag(0).x > 0.0 {
        Position::Second
    } else {
        Position::Short
    }
}

/// Where the cutoff man lines up for a ball out at `ball`: on the line from
/// it back to the bag at second, far enough out to shorten the
/// outfielder's throw but never past the ball.
pub fn cutoff_spot(field: &FieldSpec, ball: Vec3) -> Vec3 {
    let bag = field.bag(1);
    let out = flat(ball - bag);
    bag + out.normalize_or_zero() * (out.length() * 0.5).min(CUTOFF_OUT_M)
}

/// How far out past second the cutoff man goes, at most.
const CUTOFF_OUT_M: f32 = 25.0;

/// Who takes a throw from the battery to `base`: the first baseman on a
/// pickoff at first, the shortstop on a pickoff at second, the third
/// baseman at third. On a steal of second the middle infielder away from
/// the batter's pull side covers, so the one in the hitter's path holds his
/// ground: the second baseman against a right-handed batter, the shortstop
/// against a lefty (per docs/BASEBALL.md, "Batting side").
pub fn duel_cover(base: usize, steal: bool, bats: Bats) -> Option<Position> {
    match base {
        0 => Some(Position::First),
        1 if steal && bats.is_left() => Some(Position::Short),
        1 if steal => Some(Position::Second),
        1 => Some(Position::Short),
        2 => Some(Position::Third),
        _ => None,
    }
}

fn flat(v: Vec3) -> Vec3 {
    let f = Vec2::new(v.x, v.z);
    Vec3::new(f.x, 0.0, f.y)
}

#[cfg(test)]
#[path = "defense.test.rs"]
mod tests;
