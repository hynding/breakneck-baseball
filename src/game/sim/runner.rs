//! Base-runner rigs — pure visualization of the `Bases` truth in `game::rules`.
//! Runners never decide anything; they mirror occupancy after each play.

use bevy::prelude::*;

use crate::game::animation::{AnimClip, MoveIntent, Playing};
use crate::game::flow::{
    BallInPlayEvent, DuelThrowKind, DuelThrowView, LeadState, LiveBallEvent, Phase, Play,
    ResultBeat,
};
use crate::game::player::{BATTER_STAND_X, Batter, RigModel, RigUnit, TeamPalette, spawn_rig};
use crate::game::rules::{self, Bases, ContactKind, RunnerBreak};
use crate::game::variant::{FieldSpec, Ruleset};
use crate::game::{GameState, ScoreBoard};

mod live;

use live::LiveRig;

/// Rig-root height above the base pad.
const RIG_Y: f32 = 0.6;
/// Where a new runner starts (the batter's box).
const PLATE_START: Vec3 = Vec3::new(0.7, RIG_Y, 0.0);
/// Shuffle speed for taking / retreating from a lead — the same pace the
/// rules grow it at, so the rig stands where the steal race says he is
/// (`LeadState::lead_m`).
const LEAD_SPEED: f32 = rules::LEAD_SHUFFLE_SPEED;
/// Distance from the bag at which an arriving runner drops into the slide.
const SLIDE_RANGE: f32 = 2.2;

/// Whether every runner rig has finished its base path — the flow's gate for
/// the next at-bat (the play isn't over while the trot is still running).
#[derive(Resource)]
pub struct RunnersSettled(pub bool);

impl Default for RunnersSettled {
    fn default() -> Self {
        RunnersSettled(true)
    }
}

/// A rig standing on (or running to) 0-indexed base `base`. Public so headless
/// tests can read rig positions against the bags; the field itself is private.
#[derive(Component)]
pub struct Runner {
    pub base: usize,
}

/// Waypoints the rig visits in order (fed one at a time into `MoveIntent`).
/// Removed when the rig reaches the last one, so a rig carrying one is
/// still running; the broadcast camera reads it ([`BasePath::destination`])
/// to find the runner racing a throw.
#[derive(Component)]
pub(crate) struct BasePath {
    waypoints: Vec<Vec3>,
    next: usize,
}

impl BasePath {
    /// Where this run ends: the bag it is bound for (home for a runner
    /// scoring), read-only for presentation.
    pub(crate) fn destination(&self) -> Option<Vec3> {
        self.waypoints.last().copied()
    }
}

/// Despawn the rig when its path is exhausted (scored / cleared / ghost run).
#[derive(Component)]
struct DespawnAtPathEnd;

/// A rig whose path ran out to [`DespawnAtPathEnd`]: gone from the play and
/// hidden, but not despawned until the play is over (see [`clear_departed`]),
/// because the instant replay ([`crate::game::replay`]) of the play he scored
/// on still has to draw him.
#[derive(Component)]
pub(crate) struct Departed;

/// A freshly spawned run-out rig waiting (hidden) at the plate while the
/// real batter finishes the swing follow-through — or admires the home run.
/// When the delay expires the batter rig hides and this one takes over, so
/// the swing is actually seen instead of the batter vanishing at contact.
#[derive(Component)]
struct RunDelay(Timer);

/// Seconds the batter holds the box after fair contact before the run-out rig
/// breaks for first. Matches the camera's post-contact plate hold
/// (`camera::BALL_FOLLOW_DELAY`, 0.25 s): the swap to the run-out rig lands
/// on the cut away from the plate, so it is never seen (TODO 102). Purely
/// visual: it does not feed the race math (the umpire charges its own
/// reaction delay).
const RUN_OUT_DELAY: f32 = 0.25;
/// A home run earns a longer look before the trot starts.
const TROT_DELAY: f32 = 0.9;

/// The batter running out a live ball whose call hasn't come yet. If the
/// resolution puts the batter on base, [`sync_runners`] adopts this rig's
/// position so the runner doesn't teleport back to the plate. Public so
/// `tests/e2e/batter_runs.rs` can assert the run-on-contact convention
/// (docs/BASEBALL.md "The batter always runs on contact") directly.
#[derive(Component)]
pub struct BatterGhost;

/// How a runner aboard is currently breaking off contact, before the umpire's
/// call arrives (see [`rules::runner_break`]). A runner *without* this
/// component is holding his bag (a tag-up, or nobody in a position to run) —
/// [`take_leadoffs`] parks him there. The runner's `base` is left untouched
/// while breaking, so resolution ([`run_out_pending_call`] / [`sync_runners`])
/// re-paths from his true origin bag.
/// How far toward the next bag a [`Breaking::Halfway`] runner reads the ball
/// from, as a fraction of the leg ([`rules::read_depth`]).
#[derive(Component, Clone, Copy)]
struct ReadDepth(f32);

#[derive(Component, Clone, Copy, PartialEq)]
enum Breaking {
    /// Running for the next bag on contact.
    GoNow,
    /// Halfway off, reading the fly.
    Halfway,
    /// Read a catch — retreating to the origin bag.
    Retreat,
}

/// Per-rig multiplier on `pace.runner_speed` for [`advance_paths`]. Post-call
/// repositioning (walk/hit advances issued by [`sync_runners`]) and the HR
/// trot are pure choreography — no race reads these rigs — so they may move
/// faster than the live run-out without touching any outcome (TODO 90/94).
#[derive(Component)]
struct PathSpeed(f32);

/// The player's own sprint speed, a multiple of `pace.runner_speed` — his
/// [`rules::Runner::speed_factor`], stamped when the rig takes the basepath
/// so it runs the race the rules timed. Missing reads as average (1.0).
#[derive(Component, Clone, Copy)]
struct Legs(f32);

fn legs(l: Option<&Legs>) -> f32 {
    l.map_or(1.0, |l| l.0)
}

/// Dead-ball advances (walks, post-call shuffles) hustle rather than jog.
const DEAD_BALL_ADVANCE_SPEED: f32 = 1.5;
/// The home-run trot: brisk enough that the lap ends near the result pause
/// instead of 7 s after it (TODO 90 — was ~14.6 s of gated dead air).
const TROT_SPEED: f32 = 1.8;

fn base_pos(field: &FieldSpec, base: usize) -> Vec3 {
    field.base_positions[base] + Vec3::Y * RIG_Y
}

/// Where a run scores, at rig height: home plate, or the park's scoring
/// post ([`FieldSpec::home_touch`]).
fn home_pos(field: &FieldSpec) -> Vec3 {
    field.home_touch() + Vec3::Y * RIG_Y
}

/// Waypoints for advancing from `from` (None = home plate) to `to` inclusive.
fn path_between(field: &FieldSpec, from: Option<usize>, to: usize) -> Vec<Vec3> {
    let start = from.map_or(0, |f| f + 1);
    (start..=to).map(|b| base_pos(field, b)).collect()
}

/// Waypoints from base `from` around the remaining bases and home.
fn path_home(field: &FieldSpec, from: usize) -> Vec<Vec3> {
    let mut waypoints: Vec<Vec3> = ((from + 1)..field.base_count())
        .map(|b| base_pos(field, b))
        .collect();
    waypoints.push(home_pos(field));
    waypoints
}

/// Feeds the next waypoint whenever the rig has arrived at the previous one.
/// Rigs still serving their [`RunDelay`] hold at the plate.
#[allow(clippy::type_complexity)]
fn advance_paths(
    ruleset: Res<Ruleset>,
    mut movers: Query<
        (
            Entity,
            &mut BasePath,
            &mut MoveIntent,
            Option<&DespawnAtPathEnd>,
            Option<&PathSpeed>,
            Option<&Legs>,
        ),
        Without<RunDelay>,
    >,
    mut commands: Commands,
) {
    for (entity, mut path, mut intent, despawn, speed, l) in &mut movers {
        if intent.target.is_some() {
            continue;
        }
        if path.next < path.waypoints.len() {
            intent.target = Some(path.waypoints[path.next]);
            intent.speed = ruleset.pace.runner_speed * speed.map_or(1.0, |s| s.0) * legs(l);
            path.next += 1;
        } else if despawn.is_some() {
            // Off the field, but kept (hidden) until the next pitch: the
            // instant replay of this play still has to draw him.
            commands
                .entity(entity)
                .remove::<(BasePath, DespawnAtPathEnd)>()
                .insert((Departed, Visibility::Hidden));
        } else {
            // Path exhausted and arrived: the rig has settled on its base.
            commands.entity(entity).remove::<BasePath>();
        }
    }
}

/// Despawns the [`Departed`] rigs once the play is over: outside a live
/// ball and its result pause, where no replay can still want them.
fn clear_departed(
    play: Res<Play>,
    departed: Query<Entity, With<Departed>>,
    mut commands: Commands,
) {
    if matches!(play.phase, Phase::InPlay | Phase::Result) {
        return;
    }
    for entity in &departed {
        commands.entity(entity).despawn();
    }
}

/// Mirrors whether any rig still has a live base path into
/// [`RunnersSettled`], the flow's end-of-play gate.
fn track_settled(paths: Query<(), With<BasePath>>, mut settled: ResMut<RunnersSettled>) {
    let now_settled = paths.is_empty();
    if settled.0 != now_settled {
        settled.0 = now_settled;
    }
}

/// Leadoffs: during the pre-pitch duel and the delivery, the lead eligible
/// runner shuffles off the bag — a normal lead, stretched while the offense
/// holds Down or has called a steal ([`LeadState`]), and a full sprint for
/// the next bag once the steal is on and the pitch is in the air. Everyone
/// else stays planted, and rigs already running a base path are left alone.
///
/// A running-game throw takes the thrown-at runner over: on a pickoff he
/// dives back for his bag, on the catcher's throw he races for the next
/// one — each paced to reach the bag just ahead of the ball when the race
/// (already decided by `flow`) says safe, and just behind it when out, so
/// the call that lands with the ball is the one the screen showed.
#[allow(clippy::type_complexity)]
fn take_leadoffs(
    play: Res<Play>,
    lead: Res<LeadState>,
    bases: Res<Bases>,
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    mut runners: Query<
        (
            Entity,
            &Runner,
            &Transform,
            &mut MoveIntent,
            Option<&Playing>,
            Option<&Legs>,
        ),
        (Without<BasePath>, Without<Breaking>, Without<LiveRig>),
    >,
    mut commands: Commands,
) {
    let dueling = play.phase.pre_contact();
    let candidate = rules::steal_candidate(&bases);
    let throw = play.duel_throw();
    for (entity, runner, tf, mut intent, playing, l) in &mut runners {
        let bag = base_pos(&field, runner.base);
        if let Some(throw) = throw.filter(|t| t.runner == runner.base) {
            if throw.landed {
                // The call is in: a safe pickoff stands on his bag until
                // the duel resumes; everything else is `sync_runners`'.
                if throw.kind == DuelThrowKind::Steal || !throw.safe {
                    continue;
                }
            } else {
                let goal = base_pos(&field, throw.target);
                race_the_throw(
                    entity,
                    tf,
                    &mut intent,
                    playing,
                    goal,
                    &throw,
                    &mut commands,
                );
                continue;
            }
        }
        let target = if dueling {
            let is_candidate = Some(runner.base) == candidate;
            let next = next_bag_pos(&field, runner.base);
            let dir = (next - bag).normalize_or_zero();
            if is_candidate && play.phase == Phase::Pitch && play.runners_going() {
                // He's off with the pitch — the catcher's throw (above)
                // or the call on a ball in play repaths him from here.
                intent.target = Some(next);
                intent.speed = ruleset.pace.runner_speed * legs(l);
                continue;
            }
            // Everybody leads, not only the man who might steal; and
            // everybody takes his secondary lead with the pitch. Leads are
            // regulation metres: a short yard leg never gives up more than
            // a quarter of itself.
            let shown = rules::shown_lead_m(
                field.base_count().saturating_sub(runner.base),
                runner.base == 0,
                is_candidate,
                lead.lead_m,
                play.phase == Phase::Pitch,
            );
            bag + dir * shown.min(bag.distance(next) * 0.25)
        } else {
            bag
        };
        if (tf.translation - target).length() > 0.25 {
            intent.target = Some(target);
            intent.speed = LEAD_SPEED;
        }
    }
}

/// How far ahead of the ball (safe) or behind it (out) the runner reaches
/// the bag on a running-game throw — a visible margin, not a photo finish.
const THROW_RACE_MARGIN_SECS: f32 = 0.12;
/// The thrown-at runner never moves slower than a jog nor faster than a
/// flat-out sprint, whatever the race asks of him.
const THROW_RACE_SPEED: std::ops::RangeInclusive<f32> = 2.0..=11.0;
/// From this far out the runner leaves his feet: a dive back on a pickoff,
/// a slide into the bag on a steal.
const THROW_RACE_DIVE_RANGE: f32 = 1.8;

/// Paces one runner against a running-game throw toward `goal` and drops
/// him into the dive (pickoff) or slide (steal) for the last stretch.
fn race_the_throw(
    entity: Entity,
    tf: &Transform,
    intent: &mut MoveIntent,
    playing: Option<&Playing>,
    goal: Vec3,
    throw: &DuelThrowView,
    commands: &mut Commands,
) {
    let mut to = goal - tf.translation;
    to.y = 0.0;
    let dist = to.length();
    let arrive_in = if throw.safe {
        throw.remaining_secs() - THROW_RACE_MARGIN_SECS
    } else {
        throw.remaining_secs() + THROW_RACE_MARGIN_SECS
    };
    let speed =
        (dist / arrive_in.max(0.05)).clamp(*THROW_RACE_SPEED.start(), *THROW_RACE_SPEED.end());
    intent.target = Some(goal);
    intent.speed = speed;
    let clip = match throw.kind {
        DuelThrowKind::Pickoff => AnimClip::Dive,
        DuelThrowKind::Steal => AnimClip::Slide,
    };
    let already = playing.is_some_and(|p| p.clip == clip);
    if dist < THROW_RACE_DIVE_RANGE && !already {
        commands.entity(entity).insert(Playing::new(clip));
    }
}

/// Where a runner retired on the bases walks off: a few metres off his bag,
/// away from the middle of the diamond, before he leaves the field.
fn walk_off_spot(field: &FieldSpec, bag: Vec3) -> Vec3 {
    let mid = Vec3::new(
        0.0,
        bag.y,
        field.base_positions.iter().map(|b| b.z).sum::<f32>()
            / field.base_positions.len().max(1) as f32,
    );
    let out = Vec3::new(bag.x - mid.x, 0.0, bag.z - mid.z).normalize_or(Vec3::NEG_X);
    bag + out * RETIRED_WALK_M
}

/// How far the retired runner walks off before leaving.
const RETIRED_WALK_M: f32 = 5.0;
/// His walk, as a fraction of `pace.runner_speed`.
const RETIRED_WALK_SPEED: f32 = 0.35;

/// The bags a throw has gone to on this ball in play: where there is a play
/// on a runner, which is the only place he slides.
#[derive(Resource, Default)]
struct PlaysAt(Vec<usize>);

fn note_plays_at(
    play: Res<Play>,
    mut events: MessageReader<LiveBallEvent>,
    mut plays: ResMut<PlaysAt>,
) {
    if !matches!(play.phase, Phase::InPlay | Phase::Result) {
        if !plays.0.is_empty() {
            plays.0.clear();
        }
        events.clear();
        return;
    }
    for event in events.read() {
        if let LiveBallEvent::Thrown { base, .. } = *event
            && !plays.0.contains(&base)
        {
            plays.0.push(base);
        }
    }
}

/// Does a runner arriving at `bag` slide? Only where the defense is making
/// a play on him: a throw has gone to that bag. A runner who gets there
/// with no throw comes in standing, and a batter running out a ball to
/// first runs through the bag instead of sliding into it (per
/// docs/BASEBALL.md, "Sliding"; the 2026-12-18 fundamentals audit counted
/// 79 slides into first on base hits and none at the plate).
fn slides_into(
    bag: usize,
    play_at: &[usize],
    stops_here: bool,
    running_out_to_first: bool,
) -> bool {
    play_at.contains(&bag) && stops_here && !running_out_to_first
}

/// Drops an arriving runner into the slide for the last couple of metres
/// when there is a play on him at that bag ([`slides_into`]): pure
/// presentation on top of the same [`MoveIntent`] locomotion.
#[allow(clippy::type_complexity)]
fn slide_into_base(
    field: Res<FieldSpec>,
    plays: Res<PlaysAt>,
    movers: Query<(Entity, &BasePath, &MoveIntent, &Transform, Option<&Playing>), With<Runner>>,
    mut commands: Commands,
) {
    if plays.0.is_empty() {
        return;
    }
    let flat = |v: Vec3| Vec2::new(v.x, v.z);
    for (entity, path, intent, tf, playing) in &movers {
        let Some(target) = intent.target else {
            continue;
        };
        let home = field.base_count();
        let Some(bag) = (0..=home).find(|&b| flat(field.bag(b)).distance(flat(target)) < 0.6)
        else {
            continue;
        };
        // The plate is a stop even for a runner whose path carries on to
        // the dugout after he scores.
        let stops_here = path.next >= path.waypoints.len() || bag == home;
        // Coming up the line from home, not diving back from second.
        let running_out = bag == 0
            && flat(tf.translation).distance(flat(field.home_touch()))
                < flat(target).distance(flat(field.home_touch()));
        let close = flat(tf.translation).distance(flat(target)) < SLIDE_RANGE;
        let sliding = playing.is_some_and(|p| p.clip == AnimClip::Slide);
        if close && !sliding && slides_into(bag, &plays.0, stops_here, running_out) {
            commands
                .entity(entity)
                .insert(Playing::new(AnimClip::Slide));
        }
    }
}

/// Mirrors `Bases` after every change: existing runners advance (greedy,
/// most-advanced first), the batter's run-out ghost (or a new rig) takes the
/// batter's base, and leftovers run home and leave (scored) or leave at once
/// (stranded by a half-inning flip).
///
/// On a walk/HBP/dropped-third strike, flow mutates `Bases` *and* advances
/// `BattingOrder` in the same frame, and there is no ghost rig to inherit
/// from — this system's fallback reads the live batter rig's
/// `PlayerIdentity` directly. `player::sync_identities` re-stamps that same
/// rig to the *next* hitter in that same frame, so without an ordering
/// constraint which value this system observes is scheduler-dependent. Kept
/// `pub(crate)` so `JerseyPlugin` can order its identity-restamp chain
/// `.after(sync_runners)` (see `jersey.rs`), pinning this system strictly
/// before that re-stamp within the frame.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_runners(
    bases: Res<Bases>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    score: Res<ScoreBoard>,
    rig_model: Option<Res<RigModel>>,
    palette: Option<Res<TeamPalette>>,
    assets: Option<Res<crate::game::jersey::JerseyAssets>>,
    batter_identity: Query<&crate::game::roster::PlayerIdentity, With<Batter>>,
    mut runners: Query<(Entity, &mut Runner)>,
    ghosts: Query<(Entity, Has<Departed>), With<BatterGhost>>,
    mut commands: Commands,
    mut last_half: Local<Option<bool>>,
) {
    if !bases.is_changed() {
        return;
    }
    let (Some(rig_model), Some(palette)) = (rig_model, palette) else {
        return;
    };

    // Existing runners, most advanced first.
    let mut pool: Vec<(Entity, usize)> = runners.iter().map(|(e, r)| (e, r.base)).collect();
    pool.sort_by_key(|&(_, base)| std::cmp::Reverse(base));

    let occupied: Vec<usize> = (0..bases.count())
        .filter(|&b| bases.is_occupied(b))
        .collect();
    let mut unmatched: Vec<usize> = Vec::new();

    for &target in occupied.iter().rev() {
        if let Some(i) = pool.iter().position(|&(_, from)| from <= target) {
            let (entity, from) = pool.remove(i);
            if from != target {
                commands.entity(entity).insert((
                    BasePath {
                        waypoints: path_between(&field, Some(from), target),
                        next: 0,
                    },
                    // Post-call repositioning — hustle (TODO 94).
                    PathSpeed(DEAD_BALL_ADVANCE_SPEED),
                ));
                if let Ok((_, mut runner)) = runners.get_mut(entity) {
                    runner.base = target;
                }
            }
        } else {
            unmatched.push(target);
        }
    }

    // The batter reaching base: the run-out ghost, if there is one, becomes
    // the runner (kept, not re-spawned, so the replay of this play still
    // has him); otherwise a fresh runner leaves the plate.
    let mut ghost = ghosts.iter().next();
    for target in unmatched {
        if let Some((entity, departed)) = ghost.take() {
            commands
                .entity(entity)
                .remove::<(BatterGhost, DespawnAtPathEnd)>()
                .insert((
                    Runner { base: target },
                    Legs(bases.speed_factor(target)),
                    BasePath {
                        waypoints: path_between(&field, None, target),
                        next: 0,
                    },
                    PathSpeed(DEAD_BALL_ADVANCE_SPEED),
                ));
            if departed {
                commands
                    .entity(entity)
                    .remove::<Departed>()
                    .insert(Visibility::Inherited);
            }
            continue;
        }
        let inherited = batter_identity.single().ok().copied();
        let mats = palette.for_team(score.batting_team());
        let entity = spawn_rig(
            &mut commands,
            &rig_model,
            RigUnit::Batter,
            mats,
            PLATE_START,
            1.0,
        );
        commands.entity(entity).insert((
            Runner { base: target },
            Legs(bases.speed_factor(target)),
            BasePath {
                waypoints: path_between(&field, None, target),
                next: 0,
            },
            // The call is in (walk, hit already resolved) — hustle to the
            // bag rather than gating the next pitch on a jog (TODO 94).
            PathSpeed(DEAD_BALL_ADVANCE_SPEED),
        ));
        if let Some(id) = inherited {
            commands.entity(entity).insert(id);
        }
        if let Some(assets) = &assets {
            crate::game::jersey::attach_jerseys(&mut commands, entity, assets);
        }
    }

    // Leftovers scored or were cleared. A mid-play clear (a runner scoring)
    // jogs home and leaves; a half-inning flip strands them — despawn
    // immediately instead of gating the changeover on a multi-base victory
    // lap nobody earned (a man on first used to block the next half ~11 s —
    // TODO 89).
    let half_flipped = last_half.is_some_and(|h| h != score.top_of_inning);
    *last_half = Some(score.top_of_inning);
    // The runner a pickoff or the catcher's throw just retired walks off his
    // bag instead of jogging home like a run that scored.
    let retired = play
        .duel_throw()
        .filter(|t| t.landed && !t.safe)
        .map(|t| t.runner);
    for (entity, from) in pool {
        if half_flipped {
            // (A play that ends the half gets no replay, so there is
            // nothing to keep him for.)
            commands.entity(entity).despawn();
            continue;
        }
        if retired == Some(from) {
            let bag = base_pos(&field, from);
            commands.entity(entity).insert((
                BasePath {
                    waypoints: vec![walk_off_spot(&field, bag)],
                    next: 0,
                },
                DespawnAtPathEnd,
                PathSpeed(RETIRED_WALK_SPEED),
            ));
            commands.entity(entity).remove::<Runner>();
            continue;
        }
        commands.entity(entity).insert((
            BasePath {
                waypoints: path_home(&field, from),
                next: 0,
            },
            DespawnAtPathEnd,
            PathSpeed(DEAD_BALL_ADVANCE_SPEED),
        ));
        commands.entity(entity).remove::<Runner>();
    }
}

/// On fair contact the batter always runs — like real baseball, even on outs.
/// Hits and walks get their runner from [`sync_runners`]; outs get a ghost
/// run to first and home runs a full trot, both despawning at path end. The
/// run-out rig waits hidden through a short [`RunDelay`] so the real batter
/// is seen finishing the swing before the swap; fouls leave him in the box.
#[allow(clippy::too_many_arguments)]
fn batter_runs(
    mut events: MessageReader<BallInPlayEvent>,
    field: Res<FieldSpec>,
    score: Res<ScoreBoard>,
    bases: Res<Bases>,
    rig_model: Option<Res<RigModel>>,
    palette: Option<Res<TeamPalette>>,
    assets: Option<Res<crate::game::jersey::JerseyAssets>>,
    batter_identity: Query<&crate::game::roster::PlayerIdentity, With<Batter>>,
    mut commands: Commands,
) {
    for ev in events.read() {
        let (Some(rig_model), Some(palette)) = (&rig_model, &palette) else {
            return;
        };

        let (waypoints, ghost, delay) = match ev.kind {
            // The trot: every base, then home — after a look at the ball.
            ContactKind::HomeRun => {
                let mut wp: Vec<Vec3> = (0..field.base_count())
                    .map(|b| base_pos(&field, b))
                    .collect();
                wp.push(home_pos(&field));
                (wp, false, TROT_DELAY)
            }
            // A live ball, predicted fair or foul: run it out — nobody
            // knows the call yet. Per docs/BASEBALL.md ("The batter always
            // runs on contact (fair-ball assumption); the engine resets him
            // on a foul"): the call belongs to the actual first bounce, not
            // the swing-time prediction, so a pulled liner down the line is
            // run out either way — `retire_foul_ghosts` resets him if it
            // does land foul. Only a ball headed behind the plate, where no
            // fair outcome exists, holds the box (same forward test as
            // `rules::is_fair`).
            ContactKind::Live { .. } if ev.landing.z > 1.0 => {
                (path_between(&field, None, 0), true, RUN_OUT_DELAY)
            }
            ContactKind::Live { .. } => continue,
        };

        let mats = palette.for_team(score.batting_team());
        let entity = spawn_rig(
            &mut commands,
            rig_model,
            RigUnit::Batter,
            mats,
            PLATE_START,
            1.0,
        );
        commands.entity(entity).insert((
            BasePath { waypoints, next: 0 },
            DespawnAtPathEnd,
            RunDelay(Timer::from_seconds(delay, TimerMode::Once)),
            Visibility::Hidden,
            Legs(bases.batter().speed_factor()),
        ));
        if ghost {
            commands.entity(entity).insert(BatterGhost);
        } else {
            // The trot is pure celebration — no race reads it. Brisk, so
            // the lap ends with the result pause instead of ~7 s after it
            // (TODO 90).
            commands.entity(entity).insert(PathSpeed(TROT_SPEED));
        }
        if let Ok(id) = batter_identity.single() {
            commands.entity(entity).insert(*id);
        }
        if let Some(assets) = &assets {
            crate::game::jersey::attach_jerseys(&mut commands, entity, assets);
        }
    }
}

/// A ball that lands foul kills the run-out on the spot: the ghost was
/// sprinting out a play that just died, and [`RunnersSettled`] would gate
/// the next pitch ~3.8 s on that dead jog (TODO 93). Mirrors the same
/// [`rules::is_fair`] the umpire's call uses — reporting, never ruling.
fn retire_foul_ghosts(
    mut live: MessageReader<LiveBallEvent>,
    field: Res<FieldSpec>,
    ghosts: Query<Entity, With<BatterGhost>>,
    mut batter_q: Query<&mut Visibility, With<Batter>>,
    mut commands: Commands,
) {
    for event in live.read() {
        let LiveBallEvent::Landed { pos } = event else {
            continue;
        };
        if rules::is_fair(*pos, &field) {
            continue;
        }
        for entity in &ghosts {
            commands.entity(entity).despawn();
        }
        // The real batter steps straight back into the box — without this
        // the plate sat empty from the foul call to the next PrePitch.
        for mut visibility in &mut batter_q {
            if *visibility != Visibility::Inherited {
                *visibility = Visibility::Inherited;
            }
        }
    }
}

/// Counts down each [`RunDelay`]; on expiry the stand-in rig appears, the
/// real batter rig hides, and the run begins — a seamless handoff at the
/// plate that lets the swing follow-through actually be seen.
#[allow(clippy::type_complexity)]
fn tick_run_delays(
    time: Res<Time>,
    mut delayed: Query<(Entity, &mut RunDelay, &mut Visibility), Without<Batter>>,
    mut batter_q: Query<&mut Visibility, (With<Batter>, Without<RunDelay>)>,
    mut commands: Commands,
) {
    for (entity, mut delay, mut visibility) in &mut delayed {
        if delay.0.tick(time.delta()).is_finished() {
            commands.entity(entity).remove::<RunDelay>();
            *visibility = Visibility::Inherited;
            for mut batter_visibility in &mut batter_q {
                *batter_visibility = Visibility::Hidden;
            }
        }
    }
}

/// A hit has been decided but the throw is still in the air
/// ([`Play::pending_hit`]): the play is visually alive, so everyone breaks
/// for the bases the call will give them *now* — the batter ghost becomes a
/// real runner rounding first while the outfielder's throw comes in, and the
/// runners aboard sprint (or score) ahead of the announcement. When the call
/// applies, [`sync_runners`] finds every rig already on (or heading to) its
/// base and has nothing left to move. A caught fly the runner on third tags
/// on ([`Play::pending_tag_up`]) sends him home the same way.
#[allow(clippy::type_complexity)]
fn run_out_pending_call(
    play: Res<Play>,
    field: Res<FieldSpec>,
    mut handled: Local<bool>,
    ghosts: Query<(Entity, Has<Departed>), With<BatterGhost>>,
    mut runners: Query<(Entity, &mut Runner), Without<BatterGhost>>,
    mut commands: Commands,
) {
    if play.pending_tag_up() {
        // The runner on third tagged on the catch: retouch, then the dash
        // home against the throw. Either way he leaves the bag for good.
        if *handled {
            return;
        }
        *handled = true;
        let last = field.base_count().saturating_sub(1);
        for (entity, runner) in &runners {
            if runner.base == last {
                let mut waypoints = vec![base_pos(&field, last)];
                waypoints.extend(path_home(&field, last));
                commands
                    .entity(entity)
                    .insert((BasePath { waypoints, next: 0 }, DespawnAtPathEnd))
                    .remove::<Runner>();
            }
        }
        return;
    }
    let Some((hit_bases, extra)) = play.pending_hit() else {
        *handled = false;
        return;
    };
    if *handled {
        return;
    }
    *handled = true;
    let count = field.base_count();
    let jump = play.runners_going() as usize;

    // Runners aboard take the bases the decided call gives them; the one
    // reading for the extra base goes one further — and a runner cut down
    // there leaves the field at the bag.
    for (entity, mut runner) in &mut runners {
        let reading = extra.filter(|&(from, _)| from == runner.base);
        let dest = runner.base + hit_bases as usize + jump + reading.is_some() as usize;
        if dest >= count {
            commands.entity(entity).insert((
                BasePath {
                    waypoints: path_home(&field, runner.base),
                    next: 0,
                },
                DespawnAtPathEnd,
            ));
            commands.entity(entity).remove::<Runner>();
        } else if matches!(reading, Some((_, false))) {
            commands
                .entity(entity)
                .insert((
                    BasePath {
                        waypoints: path_between(&field, Some(runner.base), dest),
                        next: 0,
                    },
                    DespawnAtPathEnd,
                ))
                .remove::<Runner>();
        } else {
            commands.entity(entity).insert(BasePath {
                waypoints: path_between(&field, Some(runner.base), dest),
                next: 0,
            });
            runner.base = dest;
        }
    }

    // The run-out ghost becomes the real runner and keeps going for the
    // extra bases while the ball is in the air. `hit_bases` is provably >= 1
    // here (`pending_hit()` only ever surfaces `Outcome::Hit(n)` with n >= 1
    // — see `game::rules`'s `resolve_catch`/`resolve_thrown` construction sites),
    // but saturate rather than trust that invariant across future callers.
    let batter_dest = (hit_bases as usize).min(count).saturating_sub(1);
    if let Some((ghost, departed)) = ghosts.iter().next() {
        commands
            .entity(ghost)
            .remove::<(BatterGhost, DespawnAtPathEnd)>()
            .insert(Runner { base: batter_dest });
        if departed {
            // He had already reached first and left the field: back on it.
            commands
                .entity(ghost)
                .remove::<Departed>()
                .insert(Visibility::Inherited);
        }
        if batter_dest > 0 {
            // Queued behind the leg to first that's already running.
            commands.entity(ghost).insert(BasePath {
                waypoints: path_between(&field, Some(0), batter_dest),
                next: 0,
            });
        }
    }
}

/// World position of the bag one past `base` — home plate once the runner is
/// rounding the last base.
fn next_bag_pos(field: &FieldSpec, base: usize) -> Vec3 {
    if base + 1 >= field.base_count() {
        home_pos(field)
    } else {
        base_pos(field, base + 1)
    }
}

/// On fair contact, each runner aboard breaks off the bat per the real-baseball
/// read ([`rules::runner_break`]): a forced grounder or any two-out ball is a
/// break for the next bag; a catchable fly (or an unforced grounder) edges
/// halfway to read the play; a deep fly holds to tag up. The runner's `base`
/// is left as-is — this only starts the rig moving; the umpire's call still
/// comes from the live-play races and is reconciled at resolution. Home runs
/// (already resolved) and fouls are left to the trot / reset paths.
fn break_runners(
    mut events: MessageReader<BallInPlayEvent>,
    play: Res<Play>,
    score: Res<ScoreBoard>,
    bases: Res<Bases>,
    field: Res<FieldSpec>,
    mut runners: Query<(Entity, &Runner)>,
    mut commands: Commands,
) {
    for ev in events.read() {
        // (Live runners read the ball themselves: `live`.)
        if !matches!(ev.kind, ContactKind::Live { fair: true }) || play.live_run().is_some() {
            continue;
        }
        for (entity, runner) in &mut runners {
            let forced = rules::is_forced(&bases, runner.base);
            match rules::runner_break(score.outs, forced, ev.contact_class) {
                RunnerBreak::GoNow => {
                    commands.entity(entity).insert(Breaking::GoNow);
                }
                RunnerBreak::Halfway => {
                    let to_home = field.base_count().saturating_sub(runner.base);
                    commands.entity(entity).insert((
                        Breaking::Halfway,
                        ReadDepth(rules::read_depth(to_home, ev.contact_class)),
                    ));
                }
                // Tag-ups hold the bag; take_leadoffs parks them there.
                RunnerBreak::TagUp => {
                    commands.entity(entity).remove::<Breaking>();
                }
            }
        }
    }
}

/// Halfway runners read the fly: a catch turns them around (`Retreat` to the
/// bag); a fair landing commits them (`GoNow`) only once it's actually
/// through the infield (`rules::landed_past_infield`) — a fair ball that
/// drops but stays in the infield is the same "it got down but I can't make
/// it" read as a catch, so it also sends the runner back (`Retreat`). Only
/// active while the ball is live and uncalled.
fn read_break_reads(
    mut events: MessageReader<LiveBallEvent>,
    play: Res<Play>,
    field: Res<FieldSpec>,
    mut breaking: Query<&mut Breaking>,
) {
    if play.phase != Phase::InPlay {
        events.clear();
        return;
    }
    for ev in events.read() {
        let commit = match *ev {
            LiveBallEvent::Caught { .. } => Some(Breaking::Retreat),
            LiveBallEvent::Landed { pos } if rules::is_fair(pos, &field) => {
                Some(if rules::landed_past_infield(pos, &field) {
                    Breaking::GoNow
                } else {
                    Breaking::Retreat
                })
            }
            _ => None,
        };
        let Some(commit) = commit else { continue };
        for mut b in &mut breaking {
            if *b == Breaking::Halfway {
                *b = commit;
            }
        }
    }
}

/// Drives the rigs of runners currently breaking off contact toward the target
/// their read implies — the next bag (GoNow), the midpoint (Halfway), or back
/// to the origin bag (Retreat). All motion is a [`MoveIntent`]; the runner's
/// `base` stays put so resolution can re-path from the true origin. Runners
/// already handed an authoritative [`BasePath`] (a decided call) are left to it.
#[allow(clippy::type_complexity)]
fn drive_breaks(
    field: Res<FieldSpec>,
    ruleset: Res<Ruleset>,
    mut runners: Query<
        (
            &Runner,
            &Breaking,
            Option<&ReadDepth>,
            &Transform,
            &mut MoveIntent,
            Option<&Legs>,
        ),
        Without<BasePath>,
    >,
) {
    for (runner, breaking, depth, tf, mut intent, l) in &mut runners {
        let bag = base_pos(&field, runner.base);
        let next = next_bag_pos(&field, runner.base);
        let target = match breaking {
            Breaking::GoNow => next,
            Breaking::Halfway => bag.lerp(next, depth.map_or(0.5, |d| d.0)),
            Breaking::Retreat => bag,
        };
        if (tf.translation - target).length() > 0.25 {
            intent.target = Some(target);
            intent.speed = ruleset.pace.runner_speed * legs(l);
        }
    }
}

/// Clears the breaking state once it no longer applies: the play left `InPlay`
/// (reset for the next at-bat), or the runner was handed a real [`BasePath`] by
/// the resolution — from there the normal path/leadoff machinery takes over.
#[allow(clippy::type_complexity)]
fn clear_breaks(
    play: Res<Play>,
    breaking: Query<Entity, With<Breaking>>,
    pathed: Query<Entity, (With<Breaking>, With<BasePath>)>,
    mut commands: Commands,
) {
    if play.phase != Phase::InPlay {
        for entity in &breaking {
            commands.entity(entity).remove::<Breaking>();
        }
        return;
    }
    for entity in &pathed {
        commands.entity(entity).remove::<Breaking>();
    }
}

/// Seconds into a strikeout's result pause before the batter turns and
/// walks off — the follow-through and the call land first.
const WALK_OFF_DELAY: f32 = 0.7;
/// A walk, not a run (m/s).
const WALK_OFF_SPEED: f32 = 1.6;
/// Where the struck-out right-handed batter heads: off the third-base side
/// of the plate, away from the reaction cam on the first-base side. A lefty
/// (and his mirrored reaction cam) take the other side.
const WALK_OFF_SPOT: Vec3 = Vec3::new(3.5, 0.6, -3.5);

/// Strike three: a beat after the call the batter turns and walks off
/// toward the dugout for the rest of the pause (TODO 104), through the same
/// [`MoveIntent`] seam every rig moves on. Purely visual — the plate
/// appearance is already over.
fn batter_walks_off(
    play: Res<Play>,
    at_bat: Option<Res<crate::game::roster::AtBat>>,
    mut batter_q: Query<(&Transform, &mut MoveIntent), With<Batter>>,
) {
    let side = at_bat.map_or(1.0, |a| a.0.mirror());
    let strikeout = play.phase == Phase::Result
        && play.result_beat() == Some(ResultBeat::Strikeout)
        && play.result_elapsed_secs() >= WALK_OFF_DELAY;
    if !strikeout {
        return;
    }
    for (transform, mut intent) in &mut batter_q {
        let still_in_the_box = (transform.translation.x.abs() - BATTER_STAND_X).abs() < 0.05;
        if intent.target.is_none() && still_in_the_box {
            intent.target = Some(WALK_OFF_SPOT * Vec3::new(side, 1.0, 1.0));
            intent.speed = WALK_OFF_SPEED;
        }
    }
}

/// The next at-bat begins: the batter steps back into the box — visible,
/// standing in his spot facing the plate, any walk-off cut short. A
/// left-handed batter stands in the other box: the whole rig is mirrored
/// across the plate (x scale −1, yaw negated), so his stance, swing and bat
/// are the exact mirror of the right-hander's authored clips
/// (`player::mirror_batter` keeps his materials and lettering right).
fn batter_returns(
    play: Res<Play>,
    at_bat: Option<Res<crate::game::roster::AtBat>>,
    mut batter_q: Query<(&mut Transform, &mut Visibility, &mut MoveIntent), With<Batter>>,
) {
    if play.phase != Phase::PrePitch {
        return;
    }
    let side = at_bat.map_or(1.0, |a| a.0.mirror());
    for (mut transform, mut visibility, mut intent) in &mut batter_q {
        if *visibility != Visibility::Inherited {
            *visibility = Visibility::Inherited;
        }
        if intent.target.is_some() {
            intent.target = None;
        }
        let spot = Vec3::new(BATTER_STAND_X * side, transform.translation.y, 0.0);
        if transform.translation.distance(spot) > 0.01 || transform.scale.x != side {
            transform.translation = spot;
            transform.rotation = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2 * side);
            transform.scale.x = side;
        }
    }
}

pub struct RunnerPlugin;

impl Plugin for RunnerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RunnersSettled>()
            .init_resource::<PlaysAt>()
            .add_systems(
                Update,
                (
                    batter_runs,
                    retire_foul_ghosts,
                    break_runners,
                    tick_run_delays,
                    (live::cast_live_run, live::follow_live_run).chain(),
                    run_out_pending_call,
                    sync_runners,
                    clear_breaks,
                    read_break_reads,
                    drive_breaks,
                    advance_paths,
                    clear_departed,
                    take_leadoffs,
                    note_plays_at,
                    slide_into_base,
                    track_settled,
                    batter_walks_off,
                    batter_returns,
                )
                    .chain()
                    .in_set(crate::game::GameplayOrder::Runners)
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

#[cfg(test)]
#[path = "runner.test.rs"]
mod tests;
