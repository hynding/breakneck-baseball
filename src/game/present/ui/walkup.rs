//! The walk-up card (TODO 103): the incoming batter's name, number,
//! lineup slot and mojo, shown beside the walk-up shot while `Play::walkup_active`.
//! Painted at spawn with the near-invisible tint and shown by mutating its
//! children — the wasm UI rule (see [`hidden_tint`]) — and, on top of that,
//! `Visibility::Hidden` while off: the tint alone read as a ghost card over
//! a black sky (TODO 97).

use bevy::prelude::*;

use crate::game::fatigue::Fatigue;
use crate::game::flow::Play;
use crate::game::mojo::{Mojo, MojoLevel};
use crate::game::roster::Rosters;
use crate::game::rules::BattingOrder;
use crate::game::theme::Theme;
use crate::game::{GameplayEntity, ScoreBoard};

use super::{KeepAliveUi, hidden_tint, set_color_if_neq, set_text_if_neq};

/// The card's root.
#[derive(Component)]
pub(super) struct WalkUpCard;

/// One line of the card. Public so e2e tests can read the text.
#[derive(Component)]
pub struct WalkUpText(pub WalkUpLine);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WalkUpLine {
    Title,
    Name,
    Number,
    Slot,
    /// His scouting grades at the plate and on the bases
    /// ([`crate::game::roster::Ratings`]): contact, power, speed.
    Ratings,
    /// His mojo ([`crate::game::mojo`]), named and toned.
    Mojo,
    /// Who he faces and that pitcher's count ([`crate::game::fatigue`]),
    /// toned once the arm starts to fade — a human manager's cue to go to
    /// the bullpen.
    Pitcher,
}

pub(super) fn spawn_walkup_card(mut commands: Commands, theme: Res<Theme>) {
    let ui = &theme.ui;
    commands
        .spawn((
            WalkUpCard,
            GameplayEntity,
            KeepAliveUi,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(30.0),
                left: Val::Percent(6.0),
                width: Val::Px(260.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(14.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(14.0)),
                ..default()
            },
            BackgroundColor(hidden_tint(ui.panel_bg)),
            BorderColor::all(hidden_tint(ui.panel_border)),
        ))
        .with_children(|card| {
            for (line, size) in [
                (WalkUpLine::Title, 14.0),
                (WalkUpLine::Name, 30.0),
                (WalkUpLine::Number, 22.0),
                (WalkUpLine::Slot, 14.0),
                (WalkUpLine::Ratings, 14.0),
                (WalkUpLine::Mojo, 16.0),
                (WalkUpLine::Pitcher, 14.0),
            ] {
                card.spawn((
                    WalkUpText(line),
                    Text::new(""),
                    TextFont {
                        font_size: size,
                        ..default()
                    },
                    TextColor(ui.text_primary),
                ));
            }
        });
}

/// Fills the card while the walk-up is on, blanks it otherwise.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_walkup_card(
    play: Res<Play>,
    score: Res<ScoreBoard>,
    order: Res<BattingOrder>,
    rosters: Res<Rosters>,
    (mojo, fatigue): (Option<Res<Mojo>>, Option<Res<Fatigue>>),
    (theme, intro): (Res<Theme>, Res<crate::game::intro::Intro>),
    mut cards: Query<(&mut BackgroundColor, &mut BorderColor, &mut Visibility), With<WalkUpCard>>,
    mut lines: Query<(&WalkUpText, &mut Text, &mut TextColor)>,
) {
    let ui = &theme.ui;
    // Not over the intro: the lineup card has the screen (and any walk-up
    // hold is frozen under it with the clock).
    let on = play.walkup_active() && !intro.is_playing();
    for (mut bg, mut border, mut visibility) in &mut cards {
        let want_visibility = if on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != want_visibility {
            *visibility = want_visibility;
        }
        let (want_bg, want_border) = if on {
            (ui.panel_bg, ui.panel_border)
        } else {
            (hidden_tint(ui.panel_bg), hidden_tint(ui.panel_border))
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        let want_border = BorderColor::all(want_border);
        if *border != want_border {
            *border = want_border;
        }
    }
    let batting = score.batting_team();
    let slot = order.current(batting);
    let card = rosters.team(batting).batting(slot);
    for (line, mut text, mut color) in &mut lines {
        let (value, tint) = if !on {
            (String::new(), ui.text_primary)
        } else {
            match line.0 {
                WalkUpLine::Title => ("UP TO BAT".to_string(), ui.accent),
                WalkUpLine::Name => (card.name.clone(), ui.text_primary),
                WalkUpLine::Number => (
                    format!("#{}  BATS {}", card.number, card.bats.letter()),
                    ui.text_primary,
                ),
                WalkUpLine::Slot => (
                    // Plain ASCII: the bundled font has no middle dot, and a glyph
                    // fallback is not worth risking on wasm.
                    format!("{}  -  AB {slot}/{}", batting.label(), order.size()),
                    ui.text_dim,
                ),
                WalkUpLine::Ratings => {
                    let r = card.ratings;
                    (
                        format!("CON {}  POW {}  SPD {}", r.contact, r.power, r.speed),
                        ui.text_primary,
                    )
                }
                WalkUpLine::Mojo => {
                    let score = mojo.as_ref().map_or(0.0, |m| m.batter(batting, slot));
                    let level = MojoLevel::of(score);
                    let tint = match level {
                        MojoLevel::OnFire => ui.tone_epic,
                        MojoLevel::Hot => ui.tone_good,
                        MojoLevel::Even => ui.text_dim,
                        MojoLevel::Cold | MojoLevel::IceCold => ui.tone_info,
                    };
                    (format!("MOJO  {}", level.label()), tint)
                }
                WalkUpLine::Pitcher => {
                    let fielding = score.fielding_team();
                    let pitcher = rosters.team(fielding).card(0);
                    let (pitches, tired) = fatigue.as_ref().map_or((0, 0.0), |f| {
                        (
                            f.pitches(fielding, pitcher.number),
                            f.tiredness(fielding, pitcher.number),
                        )
                    });
                    let tint = if tired > 0.0 {
                        ui.tone_bad
                    } else {
                        ui.text_dim
                    };
                    (
                        format!(
                            "VS {} ({}HP)  -  {pitches} PITCHES",
                            pitcher.name,
                            pitcher.throws.letter()
                        ),
                        tint,
                    )
                }
            }
        };
        set_text_if_neq(&mut text, &value);
        set_color_if_neq(&mut color, tint);
    }
}
