//! The scoreboard card, Swing Meter load bar, and base ring — the HUD's
//! always-on read-outs, spawned once at game start and kept live off
//! [`ScoreBoard`]/[`Bases`]/[`BattingOrder`].

use bevy::prelude::*;

use crate::game::rules::{Bases, BattingOrder};
use crate::game::theme::Theme;
use crate::game::variant::{FieldSpec, Ruleset};
use crate::game::{GameplayEntity, ScoreBoard};

use super::{
    BannerPill, BannerText, BaseIndicator, ContactStampText, CountDot, CountKind, InningText,
    MeterFill, PitchSpeedText, RunGameHintText, ScoreText, WindText, hidden_tint,
};

// ── Build the UI tree ─────────────────────────────────────────────────────────

pub(super) fn spawn_hud(
    mut commands: Commands,
    field: Res<FieldSpec>,
    rules: Res<Ruleset>,
    theme: Res<Theme>,
) {
    let ui = &theme.ui;

    // Bottom-right cluster: the Swing Meter track sits to the left of the
    // scoreboard card inside one right-anchored row, so the card's
    // text-driven width can never swallow the track (the old absolute
    // `right: 210` landed the track inside the ~233 px card — TODO 62).
    // The wrapper is painted with `hidden_tint` per the wasm container rule.
    commands
        .spawn((
            GameplayEntity,
            super::HudCornerCluster,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(14.0),
                right: Val::Px(14.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            BackgroundColor(hidden_tint(ui.panel_bg)),
        ))
        .with_children(|cluster| {
            // Swing Meter load bar: a slim vertical track. Painted (dim
            // shell, accent fill) at spawn per the wasm UI rule; the fill's
            // height is driven from `MeterLoad`, and a zero-height fill is
            // the hidden state (never despawned).
            cluster
                .spawn((
                    Node {
                        width: Val::Px(14.0),
                        height: Val::Px(120.0),
                        border: UiRect::all(Val::Px(1.5)),
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::FlexEnd, // fill grows from the base
                        border_radius: BorderRadius::all(Val::Px(6.0)),
                        ..default()
                    },
                    BackgroundColor(hidden_tint(ui.panel_bg)),
                    BorderColor::all(hidden_tint(ui.panel_border)),
                ))
                .with_children(|track| {
                    track.spawn((
                        MeterFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(0.0),
                            border_radius: BorderRadius::all(Val::Px(5.0)),
                            ..default()
                        },
                        BackgroundColor(ui.accent),
                    ));
                });

            // Scoreboard card.
            cluster
                .spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(16.0), Val::Px(12.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(6.0),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(12.0)),
                        ..default()
                    },
                    BackgroundColor(ui.panel_bg),
                    BorderColor::all(ui.panel_border),
                ))
                .with_children(|card| {
                    card.spawn((
                        InningText,
                        Text::new(""),
                        TextFont {
                            font_size: 16.0,
                            ..default()
                        },
                        TextColor(ui.accent),
                    ));
                    card.spawn((
                        ScoreText,
                        Text::new(""),
                        TextFont {
                            font_size: 22.0,
                            ..default()
                        },
                        TextColor(ui.text_primary),
                    ));
                    card.spawn((
                        WindText,
                        Text::new(""),
                        TextFont {
                            font_size: 13.0,
                            ..default()
                        },
                        TextColor(ui.text_dim),
                    ));

                    // Count row: classic B / S / O indicator lights. The dot counts
                    // follow the active ruleset, so custom thresholds render right.
                    card.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(12.0),
                        align_items: AlignItems::Center,
                        margin: UiRect::top(Val::Px(2.0)),
                        ..default()
                    })
                    .with_children(|row| {
                        let groups = [
                            (CountKind::Ball, "B", rules.counts.balls_per_walk - 1),
                            (CountKind::Strike, "S", rules.counts.strikes_per_out - 1),
                            (CountKind::Out, "O", rules.counts.outs_per_half - 1),
                        ];
                        for (kind, label, dots) in groups {
                            row.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                column_gap: Val::Px(4.0),
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|group| {
                                group.spawn((
                                    Text::new(label),
                                    TextFont {
                                        font_size: 14.0,
                                        ..default()
                                    },
                                    TextColor(ui.text_dim),
                                ));
                                for index in 0..dots {
                                    group.spawn((
                                        CountDot { kind, index },
                                        Node {
                                            width: Val::Px(10.0),
                                            height: Val::Px(10.0),
                                            border_radius: BorderRadius::MAX,
                                            ..default()
                                        },
                                        BackgroundColor(ui.pip_off),
                                    ));
                                }
                            });
                        }
                    });
                });
        });

    spawn_base_ring(&mut commands, field.base_count(), &theme);
    super::banner::spawn_duel_panels(&mut commands, &theme);

    // Banner: persistent wrapper root + pill child + text grandchild.
    // wasm/WebGL2 dictates the structure: an element that is fully
    // transparent (or has no renderable at all) when first extracted is
    // never rendered again, even after its colors change. So every banner
    // element keeps a nonzero alpha at all times — "hidden" is a near-zero
    // alpha and an empty string, and show/fade only mutate children of this
    // painted root. This exact two-wrapper shape is the proven-rendering
    // one — a cycle-2 attempt to merge banner+stamp into one column with a
    // GlobalZIndex stopped extracting on wasm (reverted; see TODO 66/67
    // notes in the 2026-08-27 review).
    commands
        .spawn((
            GameplayEntity,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(26.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
        ))
        .with_children(|wrap| {
            wrap.spawn((
                BannerPill,
                // Hidden until a call raises it (`banner::show_banner`), on
                // top of the tint: the near-zero alpha alone read as a ghost
                // pill against Midnight Neon's black sky (TODO 97). Hidden at
                // spawn is safe on 0.17 wasm — verified 2026-09-25 — as long
                // as the paint underneath still follows the tint rule.
                Visibility::Hidden,
                Node {
                    padding: UiRect::axes(Val::Px(30.0), Val::Px(10.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    // The longest call ("DROPPED 3RD STRIKE!") wraps inside
                    // this cap instead of running into the px-anchored
                    // corner cards on narrow windows (TODO 66).
                    max_width: Val::Percent(60.0),
                    border_radius: BorderRadius::all(Val::Px(26.0)),
                    ..default()
                },
                BackgroundColor(hidden_tint(ui.panel_bg)),
                BorderColor::all(hidden_tint(ui.panel_border)),
            ))
            .with_children(|pill| {
                pill.spawn((
                    BannerText,
                    Text::new(""),
                    TextFont {
                        font_size: 46.0,
                        ..default()
                    },
                    TextColor(ui.text_primary),
                ));
            });
        });

    // Contact stamp (Task B4): a text element on a [`TextPlate`] in its
    // own wrapper — same wasm-safe idiom as the banner above. Anchored to
    // the banner's own 26% line plus a fixed pixel drop, so however short
    // the viewport gets the stamp can never climb into the pill (the old
    // independent 38% anchor crossed it below ~642 px — TODO 66).
    commands
        .spawn((
            GameplayEntity,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(26.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                padding: UiRect::top(Val::Px(92.0)),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
        ))
        .with_children(|wrap| {
            text_plate(wrap, ui, (16.0, 4.0)).with_children(|plate| {
                plate.spawn((
                    ContactStampText,
                    Text::new(""),
                    TextFont {
                        font_size: 34.0,
                        ..default()
                    },
                    TextColor(ui.text_primary),
                ));
            });
        });
    // Pitch-speed read-out (TODO 101): a bare text element in its own
    // wrapper, same wasm-safe idiom, low on the screen by the plate where
    // the batting view puts the eye — a percent anchor well under the
    // stamp's 26% + 92 px line at any viewport height.
    commands
        .spawn((
            GameplayEntity,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(80.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
        ))
        .with_children(|wrap| {
            text_plate(wrap, ui, (12.0, 3.0)).with_children(|plate| {
                plate.spawn((
                    PitchSpeedText,
                    Text::new(""),
                    TextFont {
                        font_size: 24.0,
                        ..default()
                    },
                    TextColor(ui.text_primary),
                ));
            });
        });
    // The running-game prompt (pickoff / steal buttons): same bare-text
    // idiom, high and centred, clear of the base ring (top-left) and the
    // banner pill (26%).
    commands
        .spawn((
            GameplayEntity,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(13.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
        ))
        .with_children(|wrap| {
            text_plate(wrap, ui, (12.0, 4.0)).with_children(|plate| {
                plate.spawn((
                    RunGameHintText,
                    Text::new(""),
                    TextFont {
                        font_size: 20.0,
                        ..default()
                    },
                    TextColor(ui.text_primary),
                ));
            });
        });
    // Controls help now lives in the pause dialog (see `subs.rs`) rather
    // than a bar pinned to the bottom of the screen during play.
}

/// A dark plate behind a read-out that floats over the field (the contact
/// stamp, the pitch speed, the steal/pickoff prompt). White or tone-coloured
/// text straight on a sunlit outfield or a pale sky was the hardest thing
/// on the screen to read (2027-01 audit). The plate follows the wasm rule
/// for hidden chrome: spawned `Hidden` and painted with [`hidden_tint`],
/// then shown by [`paint_text_plates`] mutating it in place.
#[derive(Component)]
pub(super) struct TextPlate;

fn text_plate<'a>(
    parent: &'a mut ChildSpawnerCommands,
    ui: &crate::game::theme::UiTheme,
    (pad_x, pad_y): (f32, f32),
) -> EntityCommands<'a> {
    parent.spawn((
        TextPlate,
        Visibility::Hidden,
        Node {
            padding: UiRect::axes(Val::Px(pad_x), Val::Px(pad_y)),
            border_radius: BorderRadius::all(Val::Px(8.0)),
            ..default()
        },
        BackgroundColor(hidden_tint(ui.panel_bg)),
    ))
}

/// Shows a [`TextPlate`] while its read-out has words and hides it when the
/// words clear. Keyed off `Changed<Text>` so the systems that write those
/// read-outs (and the tests that read them) stay as they were; the plate
/// trails the text by at most a frame.
pub(super) fn paint_text_plates(
    theme: Res<Theme>,
    texts: Query<(&Text, &ChildOf), Changed<Text>>,
    mut plates: Query<(&mut BackgroundColor, &mut Visibility), With<TextPlate>>,
) {
    for (text, parent) in &texts {
        let Ok((mut bg, mut vis)) = plates.get_mut(parent.parent()) else {
            continue;
        };
        if text.0.is_empty() {
            bg.0 = hidden_tint(theme.ui.panel_bg);
            *vis = Visibility::Hidden;
        } else {
            bg.0 = theme.ui.panel_bg.with_alpha(0.78);
            *vis = Visibility::Inherited;
        }
    }
}

/// A 96×96 px ring of base pips (top-left): one pip per base, laid out like
/// the field — home at the bottom, first base to the right, counter-clockwise.
fn spawn_base_ring(commands: &mut Commands, base_count: usize, theme: &Theme) {
    const BOX: f32 = 96.0;
    const RADIUS: f32 = 34.0;
    const PIP: f32 = 17.0;

    commands
        .spawn((
            GameplayEntity,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(14.0),
                left: Val::Px(14.0),
                width: Val::Px(BOX),
                height: Val::Px(BOX),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(theme.ui.panel_bg),
            BorderColor::all(theme.ui.panel_border),
        ))
        .with_children(|ring| {
            let step = std::f32::consts::TAU / (base_count as f32 + 1.0);
            for base in 0..base_count {
                let angle = -std::f32::consts::FRAC_PI_2 + step * (base as f32 + 1.0);
                let left = BOX / 2.0 + RADIUS * angle.cos() - PIP / 2.0;
                let top = BOX / 2.0 - RADIUS * angle.sin() - PIP / 2.0;
                ring.spawn((
                    BaseIndicator(base),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(top),
                        left: Val::Px(left),
                        width: Val::Px(PIP),
                        height: Val::Px(PIP),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(theme.ui.pip_off),
                    // Rotate 45° so the square reads as a base. UI nodes
                    // rotate through `UiTransform`; a 3D `Transform` here did
                    // nothing since Bevy 0.17 and drew the B0004 warnings.
                    UiTransform::from_rotation(Rot2::degrees(45.0)),
                ));
            }
        });
}

// ── Update systems ────────────────────────────────────────────────────────────

/// The scoreboard as the HUD shows it. The rules flip the half the instant
/// the third out is made, but the call (OUT 3), the curtain and the walk-up
/// play out afterwards — so through a result beat that ended the half the
/// HUD keeps the finished half on screen with all its outs, and only moves
/// on once the beat is over (Dec 2026 QA play test: the HUD read BOT 3 while
/// OUT 3 was still being called on the top half).
#[derive(Resource, Default, Clone, PartialEq, Debug)]
pub(super) struct HudScore {
    pub(super) shown: ScoreBoard,
    /// The half in play the last time no result beat was on.
    live_half: Option<(u32, bool)>,
}

/// What the HUD shows for `score`: the half that just ended, with its outs
/// full and a clean count, when `holding`; otherwise `score` itself.
pub(super) fn held_score(score: &ScoreBoard, holding: bool, outs_per_half: u32) -> ScoreBoard {
    if !holding {
        return score.clone();
    }
    let (inning, top) = if score.top_of_inning {
        (score.inning.saturating_sub(1).max(1), false)
    } else {
        (score.inning, true)
    };
    ScoreBoard {
        inning,
        top_of_inning: top,
        outs: outs_per_half,
        balls: 0,
        strikes: 0,
        ..score.clone()
    }
}

/// Keeps [`HudScore`] in step with the rules, holding the finished half
/// through the beat that ended it. Writes only on a change, so the HUD
/// systems below can keep keying on change detection.
pub(super) fn track_hud_score(
    score: Res<ScoreBoard>,
    play: Res<crate::game::flow::Play>,
    rules: Res<crate::game::variant::Ruleset>,
    mut hud: ResMut<HudScore>,
) {
    let half = (score.inning, score.top_of_inning);
    let in_beat = play.result_beat().is_some();
    let live_half = if in_beat { hud.live_half } else { Some(half) };
    let holding = in_beat && live_half.is_some_and(|h| h != half);
    let shown = held_score(&score, holding, rules.counts.outs_per_half);
    if hud.shown != shown || hud.live_half != live_half {
        hud.shown = shown;
        hud.live_half = live_half;
    }
}

pub(super) fn update_inning_text(
    hud: Res<HudScore>,
    order: Res<BattingOrder>,
    mut query: Query<&mut Text, With<InningText>>,
) {
    if !hud.is_changed() && !order.is_changed() {
        return;
    }
    let score = &hud.shown;
    let half = if score.top_of_inning { "TOP" } else { "BOT" };
    let slot = order.current(score.batting_team());
    for mut text in &mut query {
        **text = format!("{half} {}  AB {slot}/{}", score.inning, order.size());
    }
}

pub(super) fn update_score_text(hud: Res<HudScore>, mut query: Query<&mut Text, With<ScoreText>>) {
    // A freshly spawned line is empty, and a second game of the session
    // starts from the same 0-0 the resource already holds, so nothing
    // "changed": the line stayed blank until the first call (play test
    // 2026-12-18). An empty line is always due a write.
    if !hud.is_changed() && !query.iter().any(|text| text.0.is_empty()) {
        return;
    }
    let score = &hud.shown;
    for mut text in &mut query {
        **text = format!("AWAY {}   HOME {}", score.away_runs, score.home_runs);
    }
}

/// The day's temperature and wind, as the broadcast reads them
/// ("72F  WIND 8 OUT TO LF", `rules::wind_report`).
pub(super) fn update_wind_text(
    wind: Res<crate::game::rules::Wind>,
    conditions: Option<Res<crate::game::weather::Conditions>>,
    mut query: Query<&mut Text, With<WindText>>,
) {
    let wind = crate::game::rules::wind_report(wind.0);
    let report = match conditions {
        Some(c) => format!("{}  {wind}", c.temp_report()),
        None => wind,
    };
    for mut text in &mut query {
        if text.0 != report {
            text.0 = report.clone();
        }
    }
}

pub(super) fn update_count_dots(
    hud: Res<HudScore>,
    theme: Res<Theme>,
    mut query: Query<(&CountDot, &mut BackgroundColor)>,
) {
    if !hud.is_changed() {
        return;
    }
    let score = &hud.shown;
    for (dot, mut color) in &mut query {
        let (value, on_color) = match dot.kind {
            CountKind::Ball => (score.balls, theme.ui.count_ball),
            CountKind::Strike => (score.strikes, theme.ui.count_strike),
            CountKind::Out => (score.outs, theme.ui.count_out),
        };
        color.0 = if dot.index < value {
            on_color
        } else {
            theme.ui.pip_off
        };
    }
}

/// Drives the Swing Meter fill height from the batting team's live load. Height
/// 0 is the hidden state (Classic/PCI, or between holds); the shell stays
/// painted so the element is never a fresh mid-`Playing` root (wasm UI rule).
pub(super) fn update_meter_bar(
    load: Res<crate::game::batting::MeterLoad>,
    theme: Res<Theme>,
    mut query: Query<(&mut Node, &mut BackgroundColor), With<MeterFill>>,
) {
    // Guarded like every other HUD system: an unconditional Node write per
    // frame forced a full-tree relayout even in Classic, where MeterLoad
    // never changes (TODO 78).
    if !load.is_changed() && !theme.is_changed() {
        return;
    }
    let frac = load.0.clamp(0.0, 1.0);
    for (mut node, mut color) in &mut query {
        node.height = Val::Percent(frac * 100.0);
        color.0 = theme.ui.accent;
    }
}

pub(super) fn update_base_ring(
    bases: Res<Bases>,
    theme: Res<Theme>,
    mut query: Query<(&BaseIndicator, &mut BackgroundColor)>,
) {
    if !bases.is_changed() {
        return;
    }
    for (indicator, mut color) in &mut query {
        color.0 = if bases.is_occupied(indicator.0) {
            theme.ui.accent
        } else {
            theme.ui.pip_off
        };
    }
}

#[cfg(test)]
#[path = "hud.test.rs"]
mod tests;
