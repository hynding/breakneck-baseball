//! Team rosters — named, numbered players with a bench for substitutions.
//!
//! Pure bookkeeping data, like [`crate::game::variant`]: the rules engine
//! still races anonymous kinematics, but every lineup slot is a real player
//! whose name and number the jerseys ([`crate::game::jersey`]) and the duel
//! HUD display. Arcade convention: batting-order slot `i` also plays
//! defensive position `i` (slot 0 pitches, slots 1.. take the field spots in
//! spec order). The pause menu swaps bench players into lineup slots between
//! plays; re-entry is allowed — this is backyard ball, not the rulebook.

use bevy::prelude::{Component, Resource};
use serde::{Deserialize, Serialize};

use crate::game::Team;
use crate::game::appearance::{PlayerAppearance, PlayerDef, RosterDefs};
use crate::game::rules::LINEUP_SIZE;

/// A player's scouting grades on the 20–80 scale, 50 the league average
/// (per docs/BASEBALL.md, "Player ratings"). Authored per player in
/// `data/players.ron`; a grade left out is average, so an old file plays
/// exactly as before. Each grade becomes a multiplier on one league-wide
/// tuning number, 1.0 at 50, so a lineup of 50s is the economy the balance
/// sim tuned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ratings {
    /// Sprint speed: steals, taking the extra base, beating out grounders.
    pub speed: u8,
    /// Bat-to-ball skill: shrinks the swing's timing error before it is
    /// graded, so more swings land in the Solid and Perfect windows.
    pub contact: u8,
    /// Raw power: scales the exit speed of every ball he squares up.
    pub power: u8,
    /// Arm strength: how fast his throws cross the diamond.
    pub arm: u8,
    /// Range: how fast he gets to a ball in the field.
    pub fielding: u8,
}

/// Each grade's step: the fraction of the league tuning value one grade
/// point above or below 50 is worth (per docs/BASEBALL.md, "Player
/// ratings", which gives each one's MLB spread).
const CONTACT_PER_POINT: f32 = 0.005;
const POWER_PER_POINT: f32 = 0.001;
const ARM_PER_POINT: f32 = 0.005;
const RANGE_PER_POINT: f32 = 0.004;

/// `1 + per_point · (grade − 50)`, the grade clamped to the 20–80 scale.
fn grade_factor(grade: u8, per_point: f32) -> f32 {
    1.0 + (grade.clamp(20, 80) as f32 - 50.0) * per_point
}

impl Ratings {
    pub const AVERAGE: Ratings = Ratings {
        speed: 50,
        contact: 50,
        power: 50,
        arm: 50,
        fielding: 50,
    };

    /// The rules-side runner these grades make.
    pub fn runner(self) -> crate::game::rules::Runner {
        crate::game::rules::Runner { speed: self.speed }
    }

    /// The multiplier on a swing's timing error, applied before it is graded
    /// (the same seam as mojo's `timing_scale`): a 70 misses by 10% less
    /// than an average hitter, a 30 by 10% more.
    pub fn contact_timing_scale(self) -> f32 {
        // Inverted: a better hitter's error shrinks.
        2.0 - grade_factor(self.contact, CONTACT_PER_POINT)
    }

    /// The multiplier on a squared-up ball's exit speed: a 70 hits it 2%
    /// harder than average, a 30 2% softer. Carry grows about twice as fast
    /// as exit speed in the game's flight model, so that is ~20 ft on a deep
    /// fly.
    pub fn power_factor(self) -> f32 {
        grade_factor(self.power, POWER_PER_POINT)
    }

    /// The multiplier on his throws' speed: a 70 throws 10% harder than
    /// average, a 30 10% softer.
    pub fn arm_factor(self) -> f32 {
        grade_factor(self.arm, ARM_PER_POINT)
    }

    /// The multiplier on his chase speed in the field: a 70 covers ground
    /// 8% faster than average, a 30 8% slower.
    pub fn range_factor(self) -> f32 {
        grade_factor(self.fielding, RANGE_PER_POINT)
    }
}

impl Default for Ratings {
    fn default() -> Self {
        Ratings::AVERAGE
    }
}

/// Which side of the plate a hitter bats from. Authored per player in
/// `data/players.ron` (left out = right-handed, so an old file plays as
/// before). A left-handed batter stands in the box on the first-base side,
/// pulls toward the opposite field line from a right-hander, and the defense
/// shades and covers second for him the other way. A switch-hitter bats
/// from the side opposite the pitcher's throwing hand (per docs/BASEBALL.md,
/// "Batting side").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bats {
    #[default]
    Right,
    Left,
    Switch,
}

impl Bats {
    /// The world-X mirror of this side: `1.0` for a right-handed batter
    /// (the side every authored number was tuned for), `-1.0` for a lefty.
    /// Multiply any batter-relative x by it. A switch-hitter has no side
    /// until he faces a pitcher ([`Bats::against`]); unresolved he reads as
    /// right-handed.
    pub fn mirror(self) -> f32 {
        match self {
            Bats::Right | Bats::Switch => 1.0,
            Bats::Left => -1.0,
        }
    }

    pub fn is_left(self) -> bool {
        self == Bats::Left
    }

    /// The side he actually bats from against a pitcher throwing `throws`:
    /// a switch-hitter takes the opposite side, so the breaking ball comes
    /// toward him instead of away.
    pub fn against(self, throws: Throws) -> Bats {
        match (self, throws) {
            (Bats::Switch, Throws::Right) => Bats::Left,
            (Bats::Switch, Throws::Left) => Bats::Right,
            (side, _) => side,
        }
    }

    /// The other side of the plate (a switch-hitter stays a switch-hitter).
    pub fn flipped(self) -> Bats {
        match self {
            Bats::Right => Bats::Left,
            Bats::Left => Bats::Right,
            Bats::Switch => Bats::Switch,
        }
    }

    /// The scorecard letter.
    pub fn letter(self) -> &'static str {
        match self {
            Bats::Right => "R",
            Bats::Left => "L",
            Bats::Switch => "S",
        }
    }
}

/// Which arm a player throws with — for the pitcher, which side of the
/// rubber his pitches come from and which way they break. Authored per
/// player in `data/players.ron` (left out = right-handed). A left-hander
/// is the right-hander's mirror image (per docs/BASEBALL.md, "Pitching
/// hand").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Throws {
    #[default]
    Right,
    Left,
}

impl Throws {
    /// `1.0` right-handed, `-1.0` left: multiply a pitcher-relative x by it.
    pub fn mirror(self) -> f32 {
        match self {
            Throws::Right => 1.0,
            Throws::Left => -1.0,
        }
    }

    /// The scorecard letter.
    pub fn letter(self) -> &'static str {
        match self {
            Throws::Right => "R",
            Throws::Left => "L",
        }
    }
}

/// The arm of the pitcher on the mound, set by flow's `sync_batter` as each
/// plate appearance begins (a reliever only comes in between batters).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnMound(pub Throws);

/// The side the batter at the plate hits from, set by flow's `sync_batter`
/// as each plate appearance begins — the one place every system (the umpire's plunk window,
/// the pull yaw, the CPU pitcher, the defense, the batter's rig) reads it.
/// Right-handed until a roster says otherwise.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtBat(pub Bats);

/// One player: jersey name (A–Z only — the procedural jersey font's
/// alphabet), number, and personal appearance recipe (authored in
/// `data/players.ron`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerCard {
    pub name: String,
    pub number: u32,
    pub appearance: PlayerAppearance,
    pub ratings: Ratings,
    pub bats: Bats,
    pub throws: Throws,
}

/// One team's nine starters plus the bench.
#[derive(Clone, Debug)]
pub struct TeamRoster {
    /// Batting order == defensive assignment (arcade rules; see module doc).
    pub lineup: Vec<PlayerCard>,
    /// Alternates available to substitute in.
    pub bench: Vec<PlayerCard>,
}

impl TeamRoster {
    fn from_defs(defs: &[PlayerDef]) -> Self {
        let mut cards: Vec<PlayerCard> = defs
            .iter()
            .map(|d| PlayerCard {
                name: d.name.clone(),
                number: d.number,
                appearance: d.appearance,
                ratings: d.ratings,
                bats: d.bats,
                throws: d.throws,
            })
            .collect();
        let bench = cards.split_off(LINEUP_SIZE as usize);
        Self {
            lineup: cards,
            bench,
        }
    }

    /// The lineup index of the card batting in 1-based order `slot`. The
    /// lineup is stored in defensive order (the pitcher first, then the
    /// fielder spots), so batting straight down it had the pitcher leading
    /// off. Without a DH the pitcher bats ninth: slot 1 is lineup index 1,
    /// and the order wraps round to the pitcher last.
    pub fn batting_index(&self, slot: u32) -> usize {
        let len = self.lineup.len();
        let slot = (slot as usize).clamp(1, len);
        slot % len
    }

    /// The card batting in 1-based lineup `slot` (the value
    /// [`crate::game::rules::BattingOrder::current`] reports).
    pub fn batting(&self, slot: u32) -> &PlayerCard {
        &self.lineup[self.batting_index(slot)]
    }

    /// The card at defensive position: the pitcher is lineup slot 0 and
    /// fielder spot `i` is lineup slot `i + 1` (wrapping for small parks).
    pub fn fielding(&self, spot: Option<usize>) -> &PlayerCard {
        match spot {
            None => &self.lineup[0],
            Some(i) => &self.lineup[(i + 1) % self.lineup.len()],
        }
    }

    /// Direct lineup access by 0-based index, clamped like [`Self::batting`]
    /// — the lookup [`crate::game::roster`] identity consumers use.
    pub fn card(&self, index: usize) -> &PlayerCard {
        &self.lineup[index.min(self.lineup.len() - 1)]
    }

    /// Swaps bench player `bench_index` into lineup `slot` (0-indexed); the
    /// replaced starter takes the bench seat.
    pub fn substitute(&mut self, slot: usize, bench_index: usize) {
        if slot < self.lineup.len() && bench_index < self.bench.len() {
            std::mem::swap(&mut self.lineup[slot], &mut self.bench[bench_index]);
        }
    }
}

/// Both teams' rosters, reset to the default squads when a game starts.
#[derive(Resource, Clone, Debug)]
pub struct Rosters {
    pub home: TeamRoster,
    pub away: TeamRoster,
}

impl Rosters {
    pub fn team(&self, team: Team) -> &TeamRoster {
        match team {
            Team::Home => &self.home,
            Team::Away => &self.away,
        }
    }

    pub fn team_mut(&mut self, team: Team) -> &mut TeamRoster {
        match team {
            Team::Home => &mut self.home,
            Team::Away => &mut self.away,
        }
    }
}

impl Rosters {
    pub fn from_defs(defs: &RosterDefs) -> Self {
        Self {
            home: TeamRoster::from_defs(&defs.0.home),
            away: TeamRoster::from_defs(&defs.0.away),
        }
    }
}

impl Default for Rosters {
    fn default() -> Self {
        Self::from_defs(&RosterDefs::default())
    }
}

/// Which roster seat a rig is playing *right now* — team-relative, so the
/// same physical rig means a different player after a half-inning flip.
/// Static per rig; [`PlayerIdentity`] is the derived, refreshed answer.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RosterRole {
    Pitcher,
    Fielder(usize),
    Batter,
}

/// Who a rig currently is: the key every appearance system looks up cards
/// with. Kept fresh by `player::sync_identities`; runner rigs get theirs
/// stamped once at spawn (a runner never changes person mid-play).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerIdentity {
    pub team: Team,
    pub index: usize,
}

impl RosterRole {
    pub fn identity(
        &self,
        score: &crate::game::ScoreBoard,
        order: &crate::game::rules::BattingOrder,
        rosters: &Rosters,
    ) -> PlayerIdentity {
        match self {
            RosterRole::Pitcher => PlayerIdentity {
                team: score.fielding_team(),
                index: 0,
            },
            RosterRole::Fielder(i) => {
                let team = score.fielding_team();
                PlayerIdentity {
                    team,
                    index: (i + 1) % rosters.team(team).lineup.len(),
                }
            }
            RosterRole::Batter => {
                let team = score.batting_team();
                PlayerIdentity {
                    team,
                    index: rosters.team(team).batting_index(order.current(team)),
                }
            }
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "roster.test.rs"]
mod tests;
