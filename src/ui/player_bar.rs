//! The now-playing bar along the bottom of the window.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, UiBuilder, Vec2, pos2, vec2};

use crate::app::{App, NowPlaying};
use crate::i18n::gettext;
use crate::model::{Action, DragTrack, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};
use crate::util;

use super::widgets::{PlaylistChecks, SliderEvent, thin_slider};

/// How much of the playing art's tint the bar's fill carries.
const TINT_STRENGTH: f32 = 0.12;
/// How long the bar takes to cross over to a new song's tint.
const TINT_FADE_SECONDS: f32 = 0.45;
const TINT_SESSION_ID: &str = "player-bar-tint-session";
/// The playlist checklist a liked song's heart opens.
const LIKED_POPUP_ID: &str = "player-bar-liked-playlists";
/// How strongly the visualizer shows through behind the controls: the
/// spectrum's bars fade from their foot to their top, with a glow around
/// them, a brighter cap above, and a pulse along the foot with the bass.
const SPECTRUM_ALPHA: (f32, f32) = (0.28, 0.08);
const GLOW_ALPHA: f32 = 0.12;
const PEAK_ALPHA: f32 = 0.7;
const PULSE_ALPHA: f32 = 0.35;
/// The peak cap's thickness, and its gap above the band.
const PEAK_HEIGHT: f32 = 2.0;
const PEAK_GAP: f32 = 2.0;
/// The waveform's line, as layers from the widest glow to the core, the
/// shading under it, and its mirrored echo.
const WAVE_LAYERS: [(f32, f32); 3] = [(9.0, 0.06), (4.0, 0.16), (1.6, 0.85)];
const WAVE_FILL_ALPHA: f32 = 0.14;
const WAVE_ECHO_ALPHA: f32 = 0.18;
/// How much more strongly the visualizer paints over a light bar.
const LIGHT_STRENGTH: f32 = 1.5;
/// The gap between spectrum bars.
const SPECTRUM_GAP: f32 = 2.0;

/// Forget this bar's animation session while the sign-in screen is shown.
pub(crate) fn end_tint_session(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<u64>(egui::Id::new(TINT_SESSION_ID)));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let fill = eased_fill(ui.ctx(), palette.panel, app.now_playing_tint());
    egui::Panel::bottom("player-bar")
        .exact_size(theme::PLAYER_BAR_HEIGHT + super::panel_gap())
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(super::glass(fill)).corner_radius(super::panel_radius()).outer_margin(super::panel_gaps(true, true, false, true)).shadow(super::panel_shadow())
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let now = app.now_playing();
            // The whole bar, margins included, behind everything else.
            let behind = rect.expand2(vec2(16.0, 0.0));
            if visualizer(app, ui, behind, now.as_ref()) {
                theme::visualiser_frame(ui.ctx(), app.visualiser_fps());
            }
            // Its empty space is the visualizer's control, as Winamp's
            // visualizer was: a click moves to the next mode. The controls
            // drawn after it take their own clicks.
            if app.settings.player_bar_vis_click && app.visualizers_available() {
                let empty = ui.interact(
                    behind,
                    ui.id().with("player-bar-visualizer"),
                    Sense::click(),
                );
                // An open tooltip stays while the pointer is inside its widget's
                // rect, and this one spans the bar: offer it only while the empty
                // space itself is hovered, not the controls over it.
                let empty = if empty.hovered() {
                    empty.on_hover_text_at_pointer(gettext(
                        app.locale,
                        "Click to change the visualizer",
                    ))
                } else {
                    empty
                };
                if empty.clicked() {
                    app.actions.push(Action::CyclePlayerBarVis);
                }
            }
            ui.painter().hline(
                rect.x_range(),
                rect.top() + 0.5,
                egui::Stroke::new(if super::FLOATING_PANELS { 0.0 } else { 1.0 }, palette.outline)
            );
            let width = rect.width();
            let side = (width * 0.3).clamp(200.0, 420.0);
            let cy = rect.center().y;
            let left = Rect::from_min_max(rect.min, pos2(rect.left() + side, rect.bottom()));
            let center = Rect::from_min_max(
                pos2(rect.left() + side, rect.top()),
                pos2(rect.right() - side, rect.bottom()),
            );

            // egui's cross-axis centring is unreliable across nested layouts of
            // mixed heights, so each region is placed in an explicit band that
            // is sized to its content and centred on the bar's midline.
            now_playing_block(app, ui, left, now.as_ref());

            transport(app, ui, now.as_ref(), center);

            let right_band =
                Rect::from_min_size(pos2(rect.right() - side, cy - 15.0), vec2(side, 30.0));
            let mut right_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(right_band)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let transport_right = center.center().x + transport_width() / 2.0;
            extras(app, &mut right_ui, now.as_ref(), transport_right);
        });
}

/// Draws the chosen spectrum or waveform of the song playing on this
/// computer across `rect`, in colours drawn from the cover. It reads the
/// same post-equalizer, pre-volume sound as the mini player's visualizer,
/// so the volume never moves it. Returns whether it is still moving.
fn visualizer(app: &mut App, ui: &egui::Ui, rect: Rect, now: Option<&NowPlaying>) -> bool {
    use crate::settings::PlayerBarVis;
    use crate::vis;
    let mode = app.settings.player_bar_vis;
    let sounding = app.visualizer_sounding(now);
    let dark = ui.visuals().dark_mode;
    let colours = vis_colours(app.now_playing_palette(), app.palette.accent, dark);
    // Over a light bar the same colour paints more strongly, or white
    // would wash it out.
    let strength = if dark { 1.0 } else { LIGHT_STRENGTH };
    let painter = ui.painter().with_clip_rect(rect);
    match mode {
        PlayerBarVis::Off => false,
        PlayerBarVis::Spectrum | PlayerBarVis::Capsules | PlayerBarVis::Softwaves | PlayerBarVis::Dusk | PlayerBarVis::Piano | PlayerBarVis::Snow => {
            if !sounding && app.player_bar_analyser.settled() {
                return false;
            }
            let samples = if sounding {
                app.winamp
                    .tap
                    .window(vis::WIDE_SAMPLES, app.visualizer_lag())
            } else {
                Vec::new()
            };
            let levels = app
                .player_bar_analyser
                .step(&samples, std::time::Instant::now());
            let peaks = app.player_bar_analyser.peaks();
            match mode {
                PlayerBarVis::Capsules => {
                    capsules(&painter, rect, &levels, &colours, strength)
                }
                PlayerBarVis::Softwaves => {
                    soft_waves(&painter, rect, &levels, &colours, strength)
                }
                PlayerBarVis::Dusk => dusk_gradient(&painter, rect, &levels, &colours, strength),
                PlayerBarVis::Piano => piano_keys(&painter, rect, &levels, &colours, strength),
                PlayerBarVis::Snow => snowfall(&painter, rect, &levels, &colours, strength),
                _ => skyline(&painter, rect, &levels, &peaks, &colours, strength),
            }            sounding || !app.player_bar_analyser.settled()
        }
        PlayerBarVis::Waveform => {
            if !sounding {
                return false;
            }
            // Winamp's scope with a column every eight points or so.
            let count = (rect.width() / 8.0).clamp(75.0, 320.0) as usize;
            let samples = app
                .winamp
                .tap
                .window(count * vis::SCOPE_STEP, app.visualizer_lag());
            echo_line(
                &painter,
                rect,
                &vis::scope_line(&samples, count),
                &colours,
                strength,
            );
            true
        }
    }
}

/// The visualizer's colours, swept across from the bass to the treble. With
/// colour from album art they are the cover's own: its hues in the cover's
/// order, then its grey, drawn as a plain grey even when it is a near-black
/// with a cast, so the bass and its pulse carry a hue whenever the cover has
/// one. Otherwise they are the theme's accent for the bass, and the same
/// turned a sixth of the way round the colour wheel for the treble. Each hue
/// is made vivid, then all are kept to a band of
/// brightness, so the words the bars pass behind always stand out: no lighter
/// than [`DARK_CEILING`] under the dark theme's white text, no darker than
/// [`LIGHT_FLOOR`] under the light theme's dark text.
fn vis_colours(art: Option<&[[u8; 3]]>, accent: Color32, dark: bool) -> Vec<Color32> {
    use crate::images::has_hue;
    use egui::ecolor::Hsva;
    let keep = |mut colour: Hsva, vivid: bool| {
        colour.s = if vivid { colour.s.max(0.55) } else { 0.0 };
        colour.v = 1.0;
        colour.a = 1.0;
        within_brightness(Color32::from(colour), dark)
    };
    if let Some(art) = art.filter(|art| !art.is_empty()) {
        let colours = |vivid: bool| {
            art.iter()
                .filter(move |&&rgb| has_hue(rgb) == vivid)
                .map(move |&rgb| keep(Hsva::from_srgb(rgb), vivid))
        };
        return colours(true).chain(colours(false)).collect();
    }
    let low = Hsva::from(accent);
    let mut high = low;
    high.h = (high.h + 1.0 / 6.0).fract();
    vec![keep(low, true), keep(high, true)]
}

/// The colour `at` the given fraction of the way along `colours`, from the
/// first at 0 to the last at 1.
fn swept(colours: &[Color32], at: f32) -> Color32 {
    let Some(last) = colours.len().checked_sub(1) else {
        return Color32::TRANSPARENT;
    };
    if last == 0 {
        return colours[0];
    }
    let place = at.clamp(0.0, 1.0) * last as f32;
    let index = (place as usize).min(last - 1);
    colours[index].lerp_to_gamma(colours[index + 1], place - index as f32)
}

/// The most luminance a visualizer colour has under the dark theme, and the
/// band it is kept in under the light theme, as relative luminance from 0
/// to 1. On white the colour must be dark enough to show at all yet light
/// enough that dark words stay clear over it.
const DARK_CEILING: f32 = 0.35;
const LIGHT_FLOOR: f32 = 0.2;
const LIGHT_CEILING: f32 = 0.4;

/// `colour` with its hue kept and its brightness moved into the band the
/// theme's text reads against: darkened towards black when too light,
/// lightened towards white when too dark.
fn within_brightness(colour: Color32, dark: bool) -> Color32 {
    let linear = egui::Rgba::from(colour);
    let luminance = 0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b();
    let ceiling = if dark { DARK_CEILING } else { LIGHT_CEILING };
    let adjusted = if luminance > ceiling {
        linear * (ceiling / luminance)
    } else if !dark && luminance < LIGHT_FLOOR {
        let toward_white = (LIGHT_FLOOR - luminance) / (1.0 - luminance).max(f32::EPSILON);
        egui::Rgba::from_rgb(
            linear.r() + (1.0 - linear.r()) * toward_white,
            linear.g() + (1.0 - linear.g()) * toward_white,
            linear.b() + (1.0 - linear.b()) * toward_white,
        )
    } else {
        linear
    };
    Color32::from(egui::Rgba::from_rgb(
        adjusted.r(),
        adjusted.g(),
        adjusted.b(),
    ))
}

/// Adds a rectangle shaded from `top` to `bottom`.
fn shaded(mesh: &mut egui::Mesh, rect: Rect, top: Color32, bottom: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

/// Bars rising from the foot of the player bar, swept across the
/// visualizer's colours from the bass to the treble, with a soft glow, a
/// peak cap hanging above each, and the whole foot of the bar breathing with
/// the bass.
fn spectrum(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    peaks: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let bands = levels.len() as f32;
    let width = (rect.width() - SPECTRUM_GAP * (bands - 1.0)) / bands;
    // A full band reaches the top, with room above for its cap.
    let reach = rect.height() - PEAK_GAP - PEAK_HEIGHT - 1.0;
    let mut mesh = egui::Mesh::default();

    // The bass pulse: a glow along the foot, as strong as the low bands.
    let bass = levels.iter().take(levels.len() / 8).copied().sum::<f32>()
        / (levels.len() / 8).max(1) as f32;
    let pulse = Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.right_bottom());
    shaded(
        &mut mesh,
        pulse,
        Color32::TRANSPARENT,
        swept(colours, 0.0).gamma_multiply(PULSE_ALPHA * strength * bass * bass),
    );

    for (index, (level, peak)) in levels.iter().zip(peaks).enumerate() {
        let left = rect.left() + index as f32 * (width + SPECTRUM_GAP);
        let colour = swept(colours, index as f32 / (bands - 1.0));
        let height = level * reach;
        if height >= 1.0 {
            let bar = Rect::from_min_max(
                pos2(left, rect.bottom() - height),
                pos2(left + width, rect.bottom()),
            );
            // The glow: the bar again, wider and fainter.
            shaded(
                &mut mesh,
                bar.expand2(vec2(SPECTRUM_GAP, 3.0)),
                colour.gamma_multiply(GLOW_ALPHA * strength * 0.3),
                colour.gamma_multiply(GLOW_ALPHA * strength),
            );
            let (foot, top) = (SPECTRUM_ALPHA.0 * strength, SPECTRUM_ALPHA.1 * strength);
            shaded(
                &mut mesh,
                bar,
                colour.gamma_multiply(foot + (top - foot) * level),
                colour.gamma_multiply(foot),
            );
        }
        let cap = peak * reach;
        if cap >= 2.0 {
            let y = rect.bottom() - cap - PEAK_GAP;
            shaded(
                &mut mesh,
                Rect::from_min_max(pos2(left, y - PEAK_HEIGHT), pos2(left + width, y)),
                colour.gamma_multiply(PEAK_ALPHA),
                colour.gamma_multiply(PEAK_ALPHA),
            );
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The wave as a neon line in layers of glow, swept across the visualizer's
/// colours from the bass to the treble, over a faint shading down to the
/// midline and a dim mirrored echo.
fn waveform(
    painter: &egui::Painter,
    rect: Rect,
    trace: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    if trace.len() < 2 {
        return;
    }
    let reach = rect.height() * 0.46;
    let step = rect.width() / (trace.len() - 1) as f32;
    let midline = rect.center().y;
    let point =
        |index: usize, value: f32| pos2(rect.left() + index as f32 * step, midline - value * reach);
    let colour_at = |index: usize| swept(colours, index as f32 / (trace.len() - 1) as f32);

    // The shading between the wave and the midline.
    let mut mesh = egui::Mesh::default();
    for index in 0..trace.len() - 1 {
        let colour = colour_at(index).gamma_multiply(WAVE_FILL_ALPHA * strength);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(point(index, trace[index]), colour);
        mesh.colored_vertex(point(index + 1, trace[index + 1]), colour);
        mesh.colored_vertex(pos2(point(index + 1, 0.0).x, midline), Color32::TRANSPARENT);
        mesh.colored_vertex(pos2(point(index, 0.0).x, midline), Color32::TRANSPARENT);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));

    // Short runs of line, so the colour can sweep along the wave.
    let run = 8;
    let stroke = |mirror: f32, width: f32, alpha: f32| {
        let mut start = 0;
        while start < trace.len() - 1 {
            let end = (start + run).min(trace.len() - 1);
            let points = (start..=end)
                .map(|index| point(index, trace[index] * mirror))
                .collect();
            let colour = colour_at((start + end) / 2).gamma_multiply(alpha);
            painter.add(egui::Shape::line(points, egui::Stroke::new(width, colour)));
            start = end;
        }
    };
    stroke(-0.6, 1.0, WAVE_ECHO_ALPHA);
    for (width, alpha) in WAVE_LAYERS {
        stroke(1.0, width, alpha);
    }
}

/// Ease the final fill's RGB. Untinted custom panels keep their alpha while
/// the colour returns to the panel colour.
fn eased_fill(ctx: &egui::Context, panel: Color32, tint: Option<Color32>) -> Color32 {
    let target = tint.map_or(panel, |tint| super::blend(panel, tint, TINT_STRENGTH));
    // Color32 stores premultiplied RGB, so interpolate unmultiplied channels.
    let [r, g, b, _] = target.to_srgba_unmultiplied();
    // A new pass after sign-out gets new ids without clearing other animations.
    let pass = ctx.cumulative_pass_nr();
    let session = ctx.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(egui::Id::new(TINT_SESSION_ID), || pass)
    });
    let channel = |axis: &'static str, value: u8| {
        ctx.animate_value_with_time(
            egui::Id::new(("player-bar-tint", session, axis)),
            f32::from(value),
            crate::motion::seconds(ctx, TINT_FADE_SECONDS),
        )
        .round() as u8
    };
    let eased = [channel("r", r), channel("g", g), channel("b", b)];
    if eased == [r, g, b] {
        target
    } else {
        Color32::from_rgba_unmultiplied(eased[0], eased[1], eased[2], target.a())
    }
}

fn now_playing_block(app: &mut App, ui: &mut egui::Ui, region: Rect, now: Option<&NowPlaying>) {
    let palette = app.palette;
    let cy = region.center().y;
    let cover_rect = Rect::from_min_size(pos2(region.left() + 4.0, cy - 28.0), Vec2::splat(56.0));

    let Some(now) = now else {
        super::widgets::paint_cover(ui, &palette, None, cover_rect, 6.0, Icon::Music, None);
        let text_left = cover_rect.right() + 12.0;
        let text_rect = Rect::from_min_size(
            pos2(text_left, cy - 17.0),
            vec2((region.right() - text_left - 8.0).max(40.0), 34.0),
        );
        let mut text_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        text_ui.spacing_mut().item_spacing.y = 2.0;
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Nothing playing"),
            theme::medium(14.0),
            palette.secondary,
        );
        theme::text(
            &mut text_ui,
            gettext(app.locale, "Pick a song, album, or playlist"),
            theme::regular(12.0),
            palette.dim,
        );
        return;
    };

    super::widgets::playing_cover(
        ui,
        &palette,
        app.backend.art(),
        "player-bar",
        app.small_art(now, cover_rect.width()),
        cover_rect,
        6.0,
    );
    let song = app.now_playing_item();
    let drag_sense = if song.is_some() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let cover_response = ui
        .interact(cover_rect, egui::Id::new("now-playing-cover"), drag_sense)
        .on_hover_cursor(if song.is_some() {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::Default
        });
    // Hovering the cover offers to dock the art large at the sidebar's
    // bottom, the way Spotify expands it. (#92)
    let art_available = now.art_url.is_some() || now.art_small.is_some();
    let expand_rect = Rect::from_center_size(
        pos2(cover_rect.right() - 10.0, cover_rect.top() + 10.0),
        Vec2::splat(18.0),
    );
    let offer_expand = art_available && !app.settings.art_expanded && app.settings.sidebar_visible;
    let over_expand = offer_expand && ui.rect_contains_pointer(expand_rect);
    let np_rect = Rect::from_center_size(
        pos2(cover_rect.right() - 10.0, cover_rect.bottom() - 10.0),
        Vec2::splat(18.0),
    );
    let over_np = ui.rect_contains_pointer(np_rect);
    if cover_response.clicked() && !over_expand && !over_np {
        if let Some(id) = &now.album_id {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    if offer_expand && (cover_response.hovered() || over_expand) {
        let expand = ui.interact(
            expand_rect,
            egui::Id::new("now-playing-art-expand"),
            Sense::click(),
        );
        ui.painter()
            .circle_filled(expand_rect.center(), 9.0, palette.panel.gamma_multiply(0.9));
        Icon::ChevronUp.image(palette.text, 12.0).paint_at(
            ui,
            Rect::from_center_size(expand_rect.center(), Vec2::splat(12.0)),
        );
        if expand.clicked() {
            app.settings.art_expanded = true;
            app.actions.push(Action::SettingsChanged);
        }
    }
    if cover_response.hovered() || over_np {
        let open = ui.interact(np_rect, egui::Id::new("now-playing-open"), Sense::click());
        ui.painter()
            .circle_filled(np_rect.center(), 9.0, palette.panel.gamma_multiply(0.9));
        Icon::ChevronUp.image(palette.text, 12.0).paint_at(
            ui,
            Rect::from_center_size(np_rect.center(), Vec2::splat(12.0)),
        );
        if open.clicked() {
            let was_open = super::now_playing_open(ui.ctx());
            super::set_now_playing_open(ui.ctx(), !was_open);
        }
    }
    let heart_width = if now.is_episode { 0.0 } else { 42.0 };
    let text_left = cover_rect.right() + 12.0;
    let text_width = (region.right() - text_left - heart_width).max(40.0);
    let displayed_text_width: f32 = {
        let title =
            ui.painter()
                .layout_no_wrap(now.title.clone(), theme::medium(14.0), palette.text);
        let subtitle = ui.painter().layout_no_wrap(
            now.subtitle.clone(),
            theme::regular(12.0),
            palette.secondary,
        );
        title.size().x.max(subtitle.size().x).min(text_width)
    };
    let info_rect = Rect::from_min_size(pos2(text_left, cy - 18.0), vec2(text_width, 36.0));

    let mut text_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(info_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text_ui.set_clip_rect(info_rect.intersect(ui.clip_rect()));
    text_ui.spacing_mut().item_spacing.y = 2.0;
    let title_response = theme::link(&mut text_ui, &now.title, theme::medium(14.0), palette.text)
        .interact(drag_sense);
    if title_response.clicked() {
        if let Some(id) = &now.album_id {
            app.actions.push(Action::Open(Page::Album(id.clone())));
        } else if let Some(id) = &now.show_id {
            app.actions.push(Action::Open(Page::Show(id.clone())));
        }
    }
    let mut responses = vec![cover_response, title_response];
    text_ui.horizontal_top(|ui| {
        if now.artists.is_empty() {
            let response = theme::link(ui, &now.subtitle, theme::regular(12.0), palette.secondary)
                .interact(drag_sense);
            if response.clicked()
                && let Some(id) = &now.show_id
            {
                app.actions.push(Action::Open(Page::Show(id.clone())));
            }
            responses.push(response);
        } else {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (index, artist) in now.artists.iter().enumerate() {
                if index > 0 {
                    theme::text(ui, ", ", theme::regular(12.0), palette.secondary);
                }
                let response = if artist.id.is_some() {
                    theme::link(ui, &artist.name, theme::regular(12.0), palette.secondary)
                } else {
                    theme::text(ui, &artist.name, theme::regular(12.0), palette.secondary)
                }
                .interact(drag_sense);
                if response.clicked()
                    && let Some(id) = &artist.id
                {
                    app.actions.push(Action::Open(Page::Artist(id.clone())));
                }
                responses.push(response);
            }
        }
    });
    if responses
        .iter()
        .any(|response| response.drag_started_by(egui::PointerButton::Primary))
        && let Some(item) = &song
    {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                title: item.name().to_string(),
                image: app.item_image(item, 64),
                items: vec![item.clone()],
                from: None,
                source_playlist: None,
            },
        );
    }

    // The playing thing answers the same right-click menu as a table row,
    // from the cover or the words.
    if let Some(item) = &song {
        let context = app.editable_context_playlist();
        for response in &responses {
            egui::Popup::context_menu(response)
                .frame(super::widgets::menu_frame(&palette))
                .show(|ui| super::widgets::item_menu(ui, app, item, context.as_ref(), None));
        }
    }

    if !now.is_episode {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        // A liked heart stays green under the pointer, like shuffle.
        let (icon, color, hover, tooltip) = if saved {
            (
                Icon::HeartFilled,
                palette.accent,
                palette.accent_hover,
                gettext(app.locale, "Add to playlist"),
            )
        } else {
            (
                Icon::Heart,
                palette.secondary,
                palette.text,
                gettext(app.locale, "Save to Liked Songs"),
            )
        };
        // Sit the heart just past the actual text, not at the region's far
        // edge, so it stays visually attached to the title.
        let heart_x = (text_left + displayed_text_width + 21.0).min(region.right() - 21.0);
        let heart_rect = Rect::from_center_size(pos2(heart_x, cy), Vec2::splat(30.0));
        let mut heart_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(heart_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        let response = theme::icon_button(&mut heart_ui, icon, 17.0, color, hover, &tooltip);
        let popup_id = egui::Id::new(LIKED_POPUP_ID);
        let query_id = popup_id.with("query");
        let checks_id = popup_id.with("checks");
        // What the menu holds while open, dropped once it closes.
        let forget = |ui: &mut egui::Ui| {
            ui.data_mut(|data| {
                data.remove::<String>(query_id);
                data.remove::<PlaylistChecks>(checks_id);
            });
        };
        // A liked song's heart opens a checklist of Liked Songs and the
        // playlists, as Spotify's phone app does: checks change nothing
        // until Done, and a click outside drops them. The first click on a
        // song not yet liked still likes it at once (#792).
        match song.as_ref().filter(|_| saved) {
            None => {
                egui::Popup::close_id(ui.ctx(), popup_id);
                forget(ui);
                if response.clicked() {
                    app.actions.push(Action::ToggleSaved(now.uri.clone()));
                }
            }
            Some(item) => {
                let shown = egui::Popup::menu(&response)
                    .id(popup_id)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .frame(super::widgets::menu_frame(&palette))
                    .show(|ui| {
                        let stored = ui.data(|data| data.get_temp::<String>(query_id));
                        let fresh = stored.is_none();
                        let mut query = stored.unwrap_or_default();
                        let mut checks = ui
                            .data(|data| data.get_temp::<PlaylistChecks>(checks_id))
                            .filter(|checks| checks.uri == item.uri())
                            .unwrap_or_else(|| PlaylistChecks::new(app, item));
                        let before = app.actions.len();
                        let field = super::widgets::playlist_picker(
                            ui,
                            app,
                            std::slice::from_ref(item),
                            &mut query,
                            Some(&mut checks),
                        );
                        if fresh {
                            field.request_focus();
                        }
                        super::widgets::menu_separator(ui, &palette);
                        let done = ui
                            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                                theme::pill_button(ui, &palette, &gettext(app.locale, "Done"), true)
                            })
                            .inner
                            .clicked();
                        if done {
                            if !checks.liked {
                                app.actions.push(Action::ToggleSaved(now.uri.clone()));
                            }
                            let changes = checks.changes(app, item);
                            app.actions.extend(changes);
                        }
                        ui.data_mut(|data| {
                            data.insert_temp(query_id, query);
                            data.insert_temp(checks_id, checks);
                        });
                        // Done or New playlist closes it.
                        if done || app.actions.len() > before {
                            ui.close();
                        }
                    });
                if shown.is_none() {
                    forget(ui);
                }
            }
        }
    }
}

/// The transport's button widths: icon buttons occupy icon size + 12; the
/// disc is 36.
const TRANSPORT_WIDTHS: [f32; 5] = [29.0, 30.0, 36.0, 30.0, 29.0];
const TRANSPORT_GAP: f32 = 10.0;

/// The transport's buttons from Shuffle to Repeat, centred in the bar.
fn transport_width() -> f32 {
    TRANSPORT_WIDTHS.iter().sum::<f32>() + TRANSPORT_GAP * 4.0
}

fn transport(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, region: Rect) {
    let palette = app.palette;
    // Everything here is placed with explicit rects: egui's implicit rows
    // centre each widget in the row height known when it is added, which
    // left earlier icons riding high next to the play disc.
    //
    // The buttons row (36) and the progress row (~15, after a 6px gap) form
    // one cluster, centred as a group in the 88px bar: the buttons sit 8px
    // above the bar's midline and the progress row 23px below it. Measured
    // on screen this puts equal breathing room above and beneath the
    // cluster.
    let cy = region.center().y - 8.0;
    let enabled = now.is_some_and(|now| now.can_control) || app.is_connected();
    let playing = now.is_some_and(|now| now.playing);
    let loading = now.is_some_and(|now| now.loading);
    let shuffle = now.map_or_else(|| app.playing_context_shuffle(), |now| now.shuffle);
    let repeat = now.map(|now| now.repeat).unwrap_or_default();
    let dim = if enabled {
        palette.secondary
    } else {
        palette.dim
    };

    let widths = TRANSPORT_WIDTHS;
    let mut x = region.center().x - transport_width() / 2.0;
    let mut slot = |width: f32| {
        let rect = Rect::from_center_size(pos2(x + width / 2.0, cy), vec2(width, 36.0));
        x += width + TRANSPORT_GAP;
        rect
    };
    let centered = |ui: &mut egui::Ui, rect: Rect| {
        ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        )
    };

    let shuffle_color = if shuffle { palette.accent } else { dim };
    let mut cell = centered(ui, slot(widths[0]));
    let shuffle_button = theme::icon_button(
        &mut cell,
        Icon::Shuffle,
        17.0,
        shuffle_color,
        if shuffle {
            palette.accent_hover
        } else {
            palette.text
        },
        &gettext(app.locale, "Shuffle"),
    );
    shuffle_button.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            cell.is_enabled(),
            shuffle,
            gettext(app.locale, "Shuffle"),
        )
    });
    if shuffle_button.clicked() {
        app.actions.push(Action::ToggleShuffle);
    }

    let mut cell = centered(ui, slot(widths[1]));
    if theme::icon_button(
        &mut cell,
        Icon::SkipBackFilled,
        18.0,
        dim,
        palette.text,
        &gettext(app.locale, "Previous"),
    )
    .clicked()
    {
        app.actions.push(Action::Previous);
    }

    let disc = slot(widths[2]);
    if loading || app.any_play_pending() {
        let mut cell = centered(ui, disc);
        theme::circle_spinner(
            &mut cell,
            36.0,
            palette.text,
            palette.window,
            &gettext(app.locale, "Loading…"),
        );
    } else {
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        let hover = if palette.dark {
            egui::Color32::WHITE
        } else {
            palette.text
        };
        let mut cell = centered(ui, disc);
        if theme::circle_button(
            &mut cell,
            icon,
            36.0,
            palette.text,
            hover,
            palette.window,
            &if playing {
                gettext(app.locale, "Pause")
            } else {
                gettext(app.locale, "Play")
            },
        )
        .clicked()
        {
            app.actions.push(Action::TogglePlay);
        }
    }

    let mut cell = centered(ui, slot(widths[3]));
    if theme::icon_button(
        &mut cell,
        Icon::SkipForwardFilled,
        18.0,
        dim,
        palette.text,
        &gettext(app.locale, "Next"),
    )
    .clicked()
    {
        app.actions.push(Action::Next);
    }

    let (repeat_icon, repeat_color, tooltip) = match repeat {
        RepeatMode::Off => (Icon::Repeat, dim, gettext(app.locale, "Repeat")),
        RepeatMode::Context => (
            Icon::Repeat,
            palette.accent,
            gettext(app.locale, "Repeat one"),
        ),
        RepeatMode::Track => (
            Icon::Repeat1,
            palette.accent,
            gettext(app.locale, "Repeat off"),
        ),
    };
    let mut cell = centered(ui, slot(widths[4]));
    if theme::icon_button(
        &mut cell,
        repeat_icon,
        17.0,
        repeat_color,
        if repeat == RepeatMode::Off {
            palette.text
        } else {
            palette.accent_hover
        },
        &tooltip,
    )
    .clicked()
    {
        app.actions.push(Action::CycleRepeat);
    }

    // Progress row, just below the buttons (disc bottom + 6px gap + half of
    // the time text's line height).
    let row_cy = cy + 31.0;
    let slider_width = (region.width() - 120.0).clamp(120.0, 620.0);
    let (position, duration) = now
        .map(|now| (now.position_ms, now.duration_ms))
        .unwrap_or((0, 0));
    let shown_position = match app.seek_preview {
        Some(fraction) => (fraction * duration as f32) as u32,
        None => position,
    };
    let time_color = if now.is_some() {
        palette.secondary
    } else {
        palette.dim
    };
    let slider_left = region.center().x - slider_width / 2.0;
    ui.painter().text(
        pos2(slider_left - 8.0, row_cy),
        egui::Align2::RIGHT_CENTER,
        util::format_duration_ms(shown_position),
        theme::regular(11.5),
        time_color,
    );
    let slider_rect =
        Rect::from_center_size(pos2(region.center().x, row_cy), vec2(slider_width, 16.0));
    let mut slider_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(slider_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let fraction = if duration > 0 {
        position as f32 / duration as f32
    } else {
        0.0
    };
    match thin_slider(
        &mut slider_ui,
        &palette,
        egui::Id::new("seek-slider"),
        &gettext(app.locale, "Playback position (%)"),
        fraction,
        slider_width,
        None,
    ) {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            if duration > 0 {
                app.actions
                    .push(Action::Seek((value * duration as f32) as u32));
            }
        }
        SliderEvent::None => {}
    }
    ui.painter().text(
        pos2(slider_left + slider_width + 8.0, row_cy),
        egui::Align2::LEFT_CENTER,
        util::format_duration_ms(duration),
        theme::regular(11.5),
        time_color,
    );
}

/// What the right of the bar always holds, in points: the volume slider and
/// its button, the devices, queue and lyrics buttons, and the gaps.
const EXTRAS_WIDTH: f32 = 92.0 + 4.0 * (18.0 + theme::ICON_BUTTON_PAD) + 4.0 * 6.0 + 4.0;

/// Whether the full screen button has room beside the rest, keeping clear of
/// the transport, with `room` points to the right of it.
fn full_screen_button_fits(room: f32) -> bool {
    room >= EXTRAS_WIDTH + 18.0 + theme::ICON_BUTTON_PAD + 6.0 + TRANSPORT_GAP
}

fn extras(app: &mut App, ui: &mut egui::Ui, now: Option<&NowPlaying>, transport_right: f32) {
    let palette = app.palette;
    ui.spacing_mut().item_spacing.x = 6.0;
    let volume = now
        .map(|now| now.volume_percent)
        .unwrap_or_else(|| crate::app::volume_to_percent(app.local.volume));
    let shown = match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u8,
        None => volume,
    };
    // Some remote devices, such as a phone playing over Bluetooth, refuse
    // volume changes from other apps: show their volume but don't offer to
    // change it.
    let adjustable = !app.soloist_waiting() && now.is_none_or(|now| now.can_set_volume);
    // The bar's last control, right of the volume, like Spotify's. It gives
    // way before anything else, once Listening activity has; **F** stays.
    let room = ui.max_rect().right() - transport_right;
    if full_screen_button_fits(room) {
        let inside = app.lyrics_fullscreen.is_some();
        let (icon, tip) = if inside {
            (Icon::Shrink, gettext(app.locale, "Leave full screen (Esc)"))
        } else {
            (Icon::Expand, gettext(app.locale, "Full screen lyrics"))
        };
        if theme::icon_button(ui, icon, 18.0, palette.secondary, palette.text, &tip).clicked() {
            app.actions.push(Action::SetLyricsFullscreen(!inside));
        }
    }
    let controls = ui.add_enabled_ui(adjustable, |ui| {
        match thin_slider(
            ui,
            &palette,
            egui::Id::new("volume-slider"),
            &gettext(app.locale, "Volume (%)"),
            shown as f32 / 100.0,
            92.0,
            Some(0.05),
        ) {
            SliderEvent::Dragging(value) => {
                app.volume_preview = Some(value);
                app.actions
                    .push(Action::PreviewVolume((value * 100.0).round() as u8));
            }
            SliderEvent::Committed(value) => {
                app.volume_preview = None;
                app.actions
                    .push(Action::SetVolume((value * 100.0).round() as u8));
            }
            SliderEvent::None => {}
        }
        let volume_icon = match shown {
            0 => Icon::VolumeX,
            1..=33 => Icon::Volume,
            34..=66 => Icon::Volume1,
            _ => Icon::Volume2,
        };
        if theme::icon_button(
            ui,
            volume_icon,
            18.0,
            palette.secondary,
            palette.text,
            &if shown == 0 {
                gettext(app.locale, "Unmute")
            } else {
                gettext(app.locale, "Mute")
            },
        )
        .clicked()
        {
            app.actions.push(Action::ToggleMute);
        }
    });
    if !adjustable {
        ui.interact(
            controls.response.rect,
            egui::Id::new("volume-fixed"),
            egui::Sense::hover(),
        )
        .on_hover_text(gettext(
            app.locale,
            "This device's volume can't be changed from Spotifast",
        ));
    }
    ui.add_space(4.0);
    let remote = now.is_some_and(|now| !now.local) && !app.targets_own_soloist();
    // Playing elsewhere, the button shows that device's own icon.
    let icon = now
        .filter(|_| remote)
        .and_then(|now| now.device_kind.as_deref())
        .map_or(Icon::Speaker, super::devices::device_icon);
    let devices = theme::icon_button(
        ui,
        icon,
        18.0,
        if remote {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Connect to a device"),
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new(super::devices::BUTTON_RECT_ID), devices.rect)
    });
    if devices.clicked() {
        app.actions.push(Action::ToggleDevicesPopup);
    }
    let queue_open = app.show_queue_panel || matches!(app.page(), Page::Queue);
    let queue_button = theme::icon_button(
        ui,
        Icon::ListVideo,
        18.0,
        if queue_open {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Queue"),
    );
    if queue_button.clicked() {
        app.actions.push(Action::ToggleQueuePanel);
    }
    // A dragged song dropped on the queue button queues it, same as the
    // "Add to queue" menu item.
    if let Some(track) = queue_button.dnd_release_payload::<DragTrack>() {
        app.actions.push(Action::QueueMany {
            songs: track
                .items
                .iter()
                .map(|item| (item.uri().to_string(), item.name().to_string()))
                .collect(),
        });
    }
    if theme::icon_button(
        ui,
        Icon::Mic,
        18.0,
        if app.show_lyrics_panel {
            palette.accent
        } else {
            palette.secondary
        },
        palette.text,
        &gettext(app.locale, "Lyrics"),
    )
    .clicked()
    {
        app.actions.push(Action::ToggleLyricsPanel);
    }
    // The Listening activity button is the first to go in a narrow window,
    // so it never crowds the transport.
    let left = ui.min_rect().left() - ui.spacing().item_spacing.x - (18.0 + theme::ICON_BUTTON_PAD);
    if left - transport_right >= TRANSPORT_GAP
        && theme::icon_button(
            ui,
            Icon::Users,
            18.0,
            if app.show_friends_panel {
                palette.accent
            } else {
                palette.secondary
            },
            palette.text,
            &gettext(app.locale, "Listening activity"),
        )
        .clicked()
    {
        app.actions.push(Action::ToggleFriendsPanel);
    }
}

#[cfg(test)]
mod player_bar_tint_tests {
    use super::*;
    use crate::theme::Palette;

    /// Run one frame at `time` and report the bar's actual fill.
    fn frame(ctx: &egui::Context, time: f64, panel: Color32, tint: Option<Color32>) -> Color32 {
        let mut fill = Color32::PLACEHOLDER;
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| fill = eased_fill(ui.ctx(), panel, tint),
        );
        output.textures_delta.clear();
        fill
    }

    #[test]
    fn a_song_without_art_preserves_translucent_panel() {
        for panel in [
            Palette::dark().panel,
            Palette::light().panel,
            Color32::from_rgba_unmultiplied(80, 120, 180, 128),
        ] {
            let ctx = egui::Context::default();
            assert_eq!(frame(&ctx, 0.0, panel, None), panel);
            let art = Color32::from_rgb(200, 40, 90);
            frame(&ctx, 0.1, panel, Some(art));
            frame(&ctx, 0.6, panel, Some(art));
            assert_eq!(frame(&ctx, 0.7, panel, None).a(), panel.a());
            assert_eq!(frame(&ctx, 1.2, panel, None), panel);
        }
    }

    #[test]
    fn the_first_frame_shows_the_tint_without_fading_in() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let art = Color32::from_rgb(200, 40, 90);
        assert_eq!(
            frame(&ctx, 0.0, panel, Some(art)),
            super::super::blend(panel, art, TINT_STRENGTH)
        );
    }

    #[test]
    fn first_art_after_an_untinted_frame_fades_in() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let art = Color32::from_rgb(220, 140, 160);
        let target = super::super::blend(panel, art, TINT_STRENGTH);
        let fade = f64::from(TINT_FADE_SECONDS);

        assert_eq!(frame(&ctx, 0.0, panel, None), panel);
        assert_eq!(frame(&ctx, 0.1, panel, Some(art)), panel);
        let middle = frame(&ctx, 0.1 + fade / 2.0, panel, Some(art));
        assert_ne!(middle, panel);
        assert_ne!(middle, target);
        assert_eq!(frame(&ctx, 0.1 + fade, panel, Some(art)), target);
    }

    #[test]
    fn changing_songs_mid_fade_continues_from_the_visible_colour() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let first = Color32::from_rgb(20, 40, 60);
        let second = Color32::from_rgb(220, 140, 160);
        let third = Color32::from_rgb(40, 230, 30);
        let first_fill = super::super::blend(panel, first, TINT_STRENGTH);
        let second_fill = super::super::blend(panel, second, TINT_STRENGTH);
        let third_fill = super::super::blend(panel, third, TINT_STRENGTH);
        let fade = f64::from(TINT_FADE_SECONDS);

        assert_eq!(frame(&ctx, 0.0, panel, Some(first)), first_fill);
        assert_eq!(frame(&ctx, 0.05, panel, Some(second)), first_fill);
        let middle = frame(&ctx, 0.2, panel, Some(second));
        assert_ne!(middle, first_fill);
        assert_ne!(middle, second_fill);
        assert_eq!(frame(&ctx, 0.2, panel, Some(third)), middle);
        assert_ne!(frame(&ctx, 0.2 + fade / 2.0, panel, Some(third)), middle);
        assert_eq!(frame(&ctx, 0.2 + fade, panel, Some(third)), third_fill);
    }

    #[test]
    fn a_new_session_does_not_reuse_the_previous_tint() {
        let ctx = egui::Context::default();
        let panel = Palette::dark().panel;
        let first = Color32::from_rgb(20, 40, 60);
        let second = Color32::from_rgb(220, 140, 160);
        let next_session = Color32::from_rgb(40, 230, 30);

        frame(&ctx, 0.0, panel, Some(first));
        frame(&ctx, 0.1, panel, Some(second));
        assert_ne!(
            frame(&ctx, 0.2, panel, Some(second)),
            super::super::blend(panel, second, TINT_STRENGTH)
        );

        end_tint_session(&ctx);
        assert_eq!(
            frame(&ctx, 0.21, panel, Some(next_session)),
            super::super::blend(panel, next_session, TINT_STRENGTH)
        );

        end_tint_session(&ctx);
        assert_eq!(frame(&ctx, 0.22, panel, None), panel);
    }

    /// However light or dark the cover or the theme's accent, the
    /// visualizer's colours stay in the band the theme's text reads against,
    /// and keep their hue.
    #[test]
    fn visualizer_colours_stay_behind_the_words() {
        let luminance = |colour: Color32| {
            let linear = egui::Rgba::from(colour);
            0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
        };
        for base in [
            Color32::from_rgb(255, 240, 80),
            Color32::from_rgb(20, 30, 90),
            Color32::WHITE,
            Color32::BLACK,
            Color32::from_rgb(30, 215, 96),
        ] {
            let art = [[base.r(), base.g(), base.b()]];
            for (art, accent) in [(Some(&art[..]), Color32::RED), (None, base)] {
                for colour in vis_colours(art, accent, true) {
                    assert!(
                        luminance(colour) <= DARK_CEILING + 0.01,
                        "{base:?} on dark: {colour:?}"
                    );
                }
                for colour in vis_colours(art, accent, false) {
                    assert!(
                        (LIGHT_FLOOR - 0.01..=LIGHT_CEILING + 0.01).contains(&luminance(colour)),
                        "{base:?} on light: {colour:?}"
                    );
                }
            }
        }
        // A yellow cover stays yellow, only deeper.
        let low = vis_colours(Some(&[[255, 240, 80]]), Color32::RED, true)[0];
        assert!(low.r() > low.b() && low.g() > low.b(), "{low:?}");
    }

    /// With colour from album art the bars take the cover's own colours,
    /// its accent at the bass and its last colour at the treble, and a grey
    /// cover's bars stay grey. Without, they turn the theme's accent.
    #[test]
    fn visualizer_sweeps_across_the_covers_colours() {
        let art = [[200, 40, 40], [40, 200, 60], [40, 40, 200]];
        let colours = vis_colours(Some(&art), Color32::WHITE, true);
        assert_eq!(colours.len(), 3);
        let [red, green, blue] = [colours[0], colours[1], colours[2]];
        assert!(red.r() > red.g() && red.r() > red.b(), "{red:?}");
        assert!(green.g() > green.r() && green.g() > green.b(), "{green:?}");
        assert!(blue.b() > blue.r() && blue.b() > blue.g(), "{blue:?}");
        assert_eq!(swept(&colours, 0.0), red);
        assert_eq!(swept(&colours, 0.5), green);
        assert_eq!(swept(&colours, 1.0), blue);
        assert_eq!(swept(&colours[..1], 0.7), red);

        let spread = |c: Color32| c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b());
        for cover in [[150, 140, 140], [40, 20, 8]] {
            let grey = vis_colours(Some(&[cover]), Color32::RED, true)[0];
            assert!(spread(grey) < 4, "{cover:?} stays grey: {grey:?}");
        }
        // A grey accent gives the bass to the cover's hue.
        let colours = vis_colours(
            Some(&[[150, 140, 140], [200, 40, 40]]),
            Color32::WHITE,
            true,
        );
        assert!(colours[0].r() > colours[0].g() * 2, "{colours:?}");
        assert!(spread(colours[1]) < 24, "{colours:?}");

        let accent = Color32::from_rgb(30, 215, 96);
        assert_eq!(vis_colours(None, accent, true).len(), 2);
    }

    /// A window too narrow for it loses the button, not the volume.
    #[test]
    fn the_full_screen_button_goes_when_the_bar_is_tight() {
        assert!(full_screen_button_fits(320.0));
        assert!(!full_screen_button_fits(200.0));
    }
}

// ---- Custom visualizers: Skyline and Echo line ----

/// true = always pastel purple; false = colours from the album art.
const LOCK_PURPLE: bool = true;
/// How many past frames the echo line remembers.
const ECHO_FRAMES: usize = 18;

fn purple_colours(light: bool) -> Vec<Color32> {
    if light {
        vec![
            Color32::from_rgb(110, 80, 180),
            Color32::from_rgb(140, 105, 205),
            Color32::from_rgb(180, 110, 190),
        ]
    } else {
        vec![
            Color32::from_rgb(155, 127, 214),
            Color32::from_rgb(196, 174, 240),
            Color32::from_rgb(238, 195, 240),
        ]
    }
}

/// Bars standing on a horizon, with a faint reflection below.
fn skyline(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    peaks: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let chosen: Vec<Color32> = if LOCK_PURPLE {
        purple_colours(light)
    } else {
        colours.to_vec()
    };
    if levels.len() < 2 || chosen.is_empty() {
        return;
    }
    let alpha = |value: f32| (value * strength).min(1.0);
    let bands = levels.len() as f32;
    let width = ((rect.width() - SPECTRUM_GAP * (bands - 1.0)) / bands).max(1.0);
    let baseline = rect.top() + rect.height() * 0.64;
    let reach = (baseline - rect.top() - PEAK_GAP - PEAK_HEIGHT - 1.0).max(1.0);
    let depth = (rect.bottom() - baseline - 2.0).max(1.0);
    let mut mesh = egui::Mesh::default();

    for (index, (level, peak)) in levels.iter().zip(peaks).enumerate() {
        let left = rect.left() + index as f32 * (width + SPECTRUM_GAP);
        let colour = swept(&chosen, index as f32 / (bands - 1.0));
        let height = level * reach;
        if height >= 1.0 {
            let bar = Rect::from_min_max(
                pos2(left, baseline - height),
                pos2(left + width, baseline),
            );
            shaded(
                &mut mesh,
                bar,
                colour.gamma_multiply(alpha(0.35)),
                colour.gamma_multiply(alpha(0.6)),
            );
            let reflection_height = (height * 0.5).min(depth);
            let reflection = Rect::from_min_max(
                pos2(left, baseline + 2.0),
                pos2(left + width, baseline + 2.0 + reflection_height),
            );
            shaded(
                &mut mesh,
                reflection,
                colour.gamma_multiply(alpha(0.22)),
                Color32::TRANSPARENT,
            );
        }
        let cap = peak * reach;
        if cap >= 2.0 {
            let y = baseline - cap - PEAK_GAP;
            shaded(
                &mut mesh,
                Rect::from_min_max(pos2(left, y - PEAK_HEIGHT), pos2(left + width, y)),
                colour.gamma_multiply(alpha(0.8)),
                colour.gamma_multiply(alpha(0.8)),
            );
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.hline(
        rect.x_range(),
        baseline,
        egui::Stroke::new(1.0, chosen[0].gamma_multiply(alpha(0.25))),
    );
}

/// The line's resting height, how much steady loudness lifts it, and how
/// hard a drum hit or bass beat kicks it.
const ECHO_REST: f32 = 0.15;
const ECHO_LEVEL: f32 = 0.75;
const ECHO_PUNCH: f32 = 2.0;

/// One flowing line with fading copies trailing behind it, lifted and
/// speeded up by the music's loudness and kicked by its beats.
fn echo_line(
    painter: &egui::Painter,
    rect: Rect,
    trace: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    if trace.len() < 2 {
        return;
    }
    let light = strength > 1.0;
    let chosen: Vec<Color32> = if LOCK_PURPLE {
        purple_colours(light)
    } else {
        colours.to_vec()
    };
    if chosen.is_empty() {
        return;
    }

    let rms = (trace.iter().map(|v| v * v).sum::<f32>() / trace.len() as f32).sqrt();
    let peak = trace.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let level = rms * 0.7 + peak * 0.3;
    let time = painter.ctx().input(|input| input.time);
    let (fast, punch, phase) = painter.ctx().data_mut(|data| {
        let state: &mut [f64; 5] = data
            .get_temp_mut_or_insert_with(egui::Id::new("player-bar-echo-state"), || {
                [0.0, 0.0, 0.03, 0.0, time]
            });
        let dt = (time - state[4]).clamp(0.0, 0.1);
        state[4] = time;
        let reference = (state[2] * 0.995).max(level as f64).max(0.03);
        state[2] = reference;
        let norm = (level as f64 / reference).clamp(0.0, 1.0);
        state[0] += (norm - state[0]) * 0.6;
        state[1] += (norm - state[1]) * 0.05;
        let punch = (state[0] - state[1]).max(0.0);
        state[3] += dt * (2.0 + state[0] * 3.0 + punch * 10.0);
        (state[0] as f32, punch as f32, state[3] as f32)
    });
    let amp = (ECHO_REST + ECHO_LEVEL * fast + ECHO_PUNCH * punch).clamp(0.08, 1.0);

    let count = ((rect.width() / 3.0) as usize).clamp(60, 700);
    let reach = rect.height() * 0.40;
    let midline = rect.center().y;
    let alpha = |value: f32| (value * strength).min(1.0);
    let echo_colour = swept(&chosen, 0.35);
    let main_colour = if !LOCK_PURPLE {
        swept(&chosen, 1.0)
    } else if light {
        chosen[0]
    } else {
        Color32::from_rgb(230, 216, 251)
    };

    let line = |lag: f32| -> Vec<egui::Pos2> {
        (0..count)
            .map(|i| {
                let f = i as f32 / (count - 1) as f32;
                let value = (f * 14.0 + phase - lag * 0.45).sin()
                    * (f * 3.1 + phase * 0.37 - lag * 0.2).sin()
                    * amp;
                pos2(rect.left() + f * rect.width(), midline - value * reach)
            })
            .collect()
    };

    for lag in (1..=4).rev() {
        let lag = lag as f32;
        painter.add(egui::Shape::line(
            line(lag),
            egui::Stroke::new(2.0, echo_colour.gamma_multiply(alpha(0.40 - lag * 0.07))),
        ));
    }
    painter.add(egui::Shape::line(
        line(0.0),
        egui::Stroke::new(2.5, main_colour.gamma_multiply(alpha(1.0))),
    ));
}
// ---- Capsules and Soft waves ----

/// Averages `levels` down to `count` evenly spaced values.
fn reduce_levels(levels: &[f32], count: usize) -> Vec<f32> {
    let len = levels.len();
    if len == 0 || count == 0 {
        return vec![0.0; count];
    }
    (0..count)
        .map(|i| {
            let start = (i * len / count).min(len - 1);
            let end = ((i + 1) * len / count).clamp(start + 1, len);
            levels[start..end].iter().sum::<f32>() / (end - start) as f32
        })
        .collect()
}

/// Rounded pills growing from the centre line, resting as dots when quiet.
fn capsules(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let chosen: Vec<Color32> = if LOCK_PURPLE {
        purple_colours(light)
    } else {
        colours.to_vec()
    };
    if levels.is_empty() || chosen.is_empty() {
        return;
    }
    let count = ((rect.width() / 14.0) as usize).max(8);
    let slot = rect.width() / count as f32;
    let thickness = 6.0_f32;
    let bars = reduce_levels(levels, count);
    let mid = rect.center().y;
    let bright = if light {
        chosen[chosen.len() - 1]
    } else {
        Color32::from_rgb(230, 216, 251)
    };
    for (index, level) in bars.iter().enumerate() {
        let height = (level * rect.height() * 0.86).max(thickness);
        let x = rect.left() + slot * index as f32 + slot / 2.0;
        let base = if LOCK_PURPLE {
            if *level > 0.6 { bright } else { chosen[1.min(chosen.len() - 1)] }
        } else {
            swept(&chosen, index as f32 / (count - 1) as f32)
        };
        let colour = base.gamma_multiply(((0.55 + level * 0.45) * strength).min(1.0));
        painter.rect_filled(
            Rect::from_center_size(pos2(x, mid), vec2(thickness, height)),
            thickness / 2.0,
            colour,
        );
    }
}

/// Smooths a row of band levels by blending each with its neighbours.
fn blur_bands(values: &[f32]) -> Vec<f32> {
    let last = values.len().saturating_sub(1);
    (0..values.len())
        .map(|i| {
            let a = values[i.saturating_sub(1)];
            let b = values[i];
            let c = values[(i + 1).min(last)];
            a * 0.25 + b * 0.5 + c * 0.25
        })
        .collect()
}

/// A smooth curve through the band levels, at `f` from 0 (left) to 1 (right).
fn bands_curve(bands: &[f32], f: f32) -> f32 {
    let last = bands.len() - 1;
    let place = f.clamp(0.0, 1.0) * last as f32;
    let i = (place.floor() as usize).min(last - 1);
    let t = place - i as f32;
    let p0 = bands[i.saturating_sub(1)];
    let p1 = bands[i];
    let p2 = bands[i + 1];
    let p3 = bands[(i + 2).min(last)];
    let t2 = t * t;
    let t3 = t2 * t;
    let value = 0.5
        * ((2.0 * p1)
            + (-p0 + p2) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
    value.max(0.0)
}

/// Three soft layers that roll like an aurora, each following the music at
/// its own pace.
fn soft_waves(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let chosen: Vec<Color32> = if LOCK_PURPLE {
        purple_colours(light)
    } else {
        colours.to_vec()
    };
    if levels.is_empty() || chosen.is_empty() {
        return;
    }

    const BANDS: usize = 16;
    let target = blur_bands(&reduce_levels(levels, BANDS));
    let dt = painter.ctx().input(|input| input.stable_dt).clamp(0.0, 0.1);
    // Seconds each layer takes to catch up when rising and when falling.
    let rises = [0.03_f32, 0.06, 0.11];
    let falls = [0.09_f32, 0.18, 0.33];
    let smoothed: Vec<Vec<f32>> = painter.ctx().data_mut(|data| {
        let state: &mut Vec<Vec<f32>> = data
            .get_temp_mut_or_insert_with(egui::Id::new("player-bar-soft-state"), Vec::new);
        if state.len() != 3 || state.iter().any(|layer| layer.len() != BANDS) {
            *state = vec![target.clone(); 3];
        }
        for layer in 0..3 {
            for (value, goal) in state[layer].iter_mut().zip(&target) {
                let tau = if *goal > *value {
                    rises[layer]
                } else {
                    falls[layer]
                };
                *value += (*goal - *value) * (1.0 - (-dt / tau).exp());
            }
        }
        state.clone()
    });

    let step = 2.0_f32;
    let columns = (rect.width() / step).ceil().max(1.0) as usize;
    let feather = 5.0_f32;
    for layer in 0..3usize {
        let scale = 0.95 - layer as f32 * 0.12;
        let base = if LOCK_PURPLE {
            chosen[layer.min(chosen.len() - 1)]
        } else {
            swept(&chosen, layer as f32 / 2.0)
        };
        let top_alpha = ((0.36 - layer as f32 * 0.06) * strength).min(1.0);
        let bottom_alpha = (0.10 * strength).min(1.0);
        let mut mesh = egui::Mesh::default();
        let mut edge: Vec<egui::Pos2> = Vec::with_capacity(columns + 1);
        for column in 0..=columns {
            let x = (rect.left() + column as f32 * step).min(rect.right());
            let f = (x - rect.left()) / rect.width();
            let height = (bands_curve(&smoothed[layer], f) * scale * rect.height())
                .clamp(1.0, rect.height());
            let y = rect.bottom() - height;
            mesh.colored_vertex(pos2(x, y - feather), Color32::TRANSPARENT);
            mesh.colored_vertex(pos2(x, y), base.gamma_multiply(top_alpha));
            mesh.colored_vertex(pos2(x, rect.bottom()), base.gamma_multiply(bottom_alpha));
            edge.push(pos2(x, y));
            if column > 0 {
                let i = (column * 3) as u32;
                mesh.add_triangle(i - 3, i, i + 1);
                mesh.add_triangle(i - 3, i + 1, i - 2);
                mesh.add_triangle(i - 2, i + 1, i + 2);
                mesh.add_triangle(i - 2, i + 2, i - 1);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::line(
            edge,
            egui::Stroke::new(1.5, base.gamma_multiply((0.45 * strength).min(1.0))),
        ));
    }
}

// ---- Dusk gradient, Piano keys and Snowfall ----

/// A small random number from 0 to 1 that needs no extra crates.
fn rnd(seed: &mut u32) -> f32 {
    if *seed == 0 {
        *seed = 0x9E37_79B9;
    }
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed >> 8) as f32 / 16_777_216.0
}

/// How the music is moving right now, for visualizers to react to.
#[derive(Clone, Copy, Default)]
struct Pulse {
    fast: f32,
    slow: f32,
    reference: f32,
    phase: f32,
    punch: f32,
}

/// Judges the music against its own recent loudest moments, so quiet and
/// loud songs both react, and spots drum and bass hits as `punch`. `phase`
/// is a clock that runs faster when the music is loud and surges on hits.
fn music_pulse(painter: &egui::Painter, key: &str, levels: &[f32], dt: f32, surge: f32) -> Pulse {
    let len = levels.len().max(1);
    let low = (len / 6).max(1);
    let bass = levels.iter().take(low).sum::<f32>() / low as f32;
    let all = levels.iter().sum::<f32>() / len as f32;
    let value = bass * 0.6 + all * 0.4;
    painter.ctx().data_mut(|data| {
        let state: &mut Pulse =
            data.get_temp_mut_or_insert_with(egui::Id::new(key), Pulse::default);
        state.reference = (state.reference * 0.995).max(value).max(0.03);
        let norm = (value / state.reference).clamp(0.0, 1.0);
        state.fast += (norm - state.fast) * 0.6;
        state.slow += (norm - state.slow) * 0.05;
        state.punch = (state.fast - state.slow).max(0.0);
        state.phase += dt * (0.3 + state.fast * 1.5 + state.punch * surge);
        *state
    })
}

/// A violet-to-pink wash along the bottom of the bar that fades away toward
/// the top, so it stays behind the controls. It swells and rises with the
/// music, and its colours drift faster the louder it gets.
fn dusk_gradient(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    _colours: &[Color32],
    strength: f32,
) {
    let dt = painter
        .ctx()
        .input(|input| input.stable_dt.clamp(0.0, 0.1));
    let pulse = music_pulse(painter, "player-bar-dusk-pulse", levels, dt, 6.0);
    let stops: Vec<Color32> = (0..5)
        .map(|k| {
            let m = 0.5 + 0.5 * (pulse.phase + k as f32 * 1.3).sin();
            Color32::from_rgb(
                (84.0 + (184.0 - 84.0) * m) as u8,
                (62.0 + (124.0 - 62.0) * m) as u8,
                (150.0 + (194.0 - 150.0) * m) as u8,
            )
        })
        .collect();
    let alpha = ((0.16 + 0.34 * pulse.fast + 0.5 * pulse.punch) * strength).min(1.0);
    let step = 6.0_f32;
    let columns = (rect.width() / step).ceil().max(1.0) as usize;
    let mid = rect.top() + rect.height() * (0.62 - 0.30 * pulse.fast);
    let mut mesh = egui::Mesh::default();
    for column in 0..=columns {
        let x = (rect.left() + column as f32 * step).min(rect.right());
        let colour = swept(&stops, (x - rect.left()) / rect.width());
        mesh.colored_vertex(pos2(x, rect.top()), Color32::TRANSPARENT);
        mesh.colored_vertex(pos2(x, mid), colour.gamma_multiply(alpha * 0.25));
        mesh.colored_vertex(pos2(x, rect.bottom()), colour.gamma_multiply(alpha));
        if column > 0 {
            let i = (column * 3) as u32;
            let p = i - 3;
            mesh.add_triangle(p, i, i + 1);
            mesh.add_triangle(p, i + 1, p + 1);
            mesh.add_triangle(p + 1, i + 1, i + 2);
            mesh.add_triangle(p + 1, i + 2, p + 2);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Rounded keys along the bottom that light up with the music and fade
/// slowly, with a faint glow rising above each lit key.
fn piano_keys(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    _colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let dt = painter
        .ctx()
        .input(|input| input.stable_dt.clamp(0.0, 0.1));
    let count = ((rect.width() / 16.0) as usize).max(8);
    let slot = rect.width() / count as f32;
    let key_width = (slot - 3.0).max(3.0);
    let key_height = 16.0_f32;
    let reduced = reduce_levels(levels, count);
    let lit: Vec<f32> = painter.ctx().data_mut(|data| {
        let state: &mut Vec<f32> =
            data.get_temp_mut_or_insert_with(egui::Id::new("player-bar-piano-lit"), Vec::new);
        if state.len() != count {
            *state = vec![0.0; count];
        }
        for (value, level) in state.iter_mut().zip(&reduced) {
            let now = (*level * 1.3).min(1.0);
            *value = now.max(*value - dt * 1.4);
        }
        state.clone()
    });
    let (dim, lit_colour, glow_colour) = if light {
        (
            Color32::from_rgb(200, 188, 225),
            Color32::from_rgb(110, 80, 180),
            Color32::from_rgb(140, 105, 205),
        )
    } else {
        (
            Color32::from_rgb(58, 47, 88),
            Color32::from_rgb(230, 216, 251),
            Color32::from_rgb(196, 174, 240),
        )
    };
    for (index, glow) in lit.iter().enumerate() {
        let x = rect.left() + slot * index as f32 + (slot - key_width) / 2.0;
        let key_top = rect.bottom() - key_height;
        let column = glow * rect.height() * 0.55;
        if column >= 1.0 {
            painter.rect_filled(
                Rect::from_min_max(pos2(x, key_top - column), pos2(x + key_width, key_top)),
                0.0,
                glow_colour.gamma_multiply((glow * 0.35 * strength).min(1.0)),
            );
        }
        let key = Rect::from_min_max(pos2(x, key_top), pos2(x + key_width, rect.bottom() - 2.0));
        painter.rect_filled(key, 3.0, dim);
        painter.rect_filled(key, 3.0, lit_colour.gamma_multiply((glow * strength).min(1.0)));
    }
}

#[derive(Clone, Copy)]
struct Flake {
    x: f32,
    y: f32,
    depth: f32,
    radius: f32,
    speed: f32,
    phase: f32,
    sway: f32,
    rate: f32,
}

#[derive(Clone, Default)]
struct SnowState {
    flakes: Vec<Flake>,
    seed: u32,
    spawn: f32,
    gust: f32,
    since_hit: f32,
    started: bool,
}

fn add_flake(state: &mut SnowState, width: f32, y: f32) {
    if state.flakes.len() >= 150 {
        return;
    }
    let depth = rnd(&mut state.seed);
    let flake = Flake {
        x: rnd(&mut state.seed) * width,
        y,
        depth,
        radius: 0.9 + depth * 2.4,
        speed: 14.0 + depth * 30.0,
        phase: rnd(&mut state.seed) * std::f32::consts::TAU,
        sway: 6.0 + rnd(&mut state.seed) * 10.0,
        rate: 0.6 + rnd(&mut state.seed) * 0.9,
    };
    state.flakes.push(flake);
}

/// Soft flakes drifting down in three depths. The music sets how much snow
/// falls and how fast, and a bass or drum hit blows a gust through it.
fn snowfall(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    _colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let (dt, time) = painter
        .ctx()
        .input(|input| (input.stable_dt.clamp(0.0, 0.1), input.time as f32));
    let pulse = music_pulse(painter, "player-bar-snow-pulse", levels, dt, 0.0);
    let width = rect.width();
    let height = rect.height();

    let flakes: Vec<Flake> = painter.ctx().data_mut(|data| {
        let state: &mut SnowState = data
            .get_temp_mut_or_insert_with(egui::Id::new("player-bar-snow"), || {
                SnowState::default()
            });
        if !state.started {
            state.started = true;
            for _ in 0..45 {
                let y = rnd(&mut state.seed) * height;
                add_flake(state, width, y);
            }
        }
        state.since_hit += dt;
        if pulse.punch > 0.12 && state.since_hit > 0.2 {
            state.since_hit = 0.0;
            state.gust = 1.0;
            for _ in 0..10 {
                add_flake(state, width, -4.0);
            }
        }
        state.spawn += dt * (4.0 + pulse.fast * 32.0);
        while state.spawn >= 1.0 {
            state.spawn -= 1.0;
            add_flake(state, width, -4.0);
        }
        state.gust *= 0.2_f32.powf(dt);
        let gust = state.gust;
        for flake in &mut state.flakes {
            flake.y += flake.speed * (0.7 + pulse.fast * 1.3) * dt;
            flake.x += ((time * flake.rate + flake.phase).cos() * flake.sway
                + gust * 40.0 * flake.depth)
                * dt;
            if flake.x < -4.0 {
                flake.x += width + 8.0;
            }
            if flake.x > width + 4.0 {
                flake.x -= width + 8.0;
            }
        }
        state.flakes.retain(|flake| flake.y < height + 4.0);
        state.flakes.clone()
    });

    let (halo, core) = if light {
        (Color32::from_rgb(140, 105, 205), Color32::from_rgb(110, 80, 180))
    } else {
        (Color32::from_rgb(196, 174, 240), Color32::from_rgb(230, 216, 251))
    };
    let glow = 0.12 + pulse.fast * 0.2 + pulse.punch * 0.5;
    for flake in &flakes {
        let fade_bottom = ((height - flake.y) / 16.0).clamp(0.0, 1.0);
        let fade_top = ((flake.y + 2.0) / 6.0).clamp(0.0, 1.0);
        let alpha = ((0.35 + flake.depth * 0.55) * fade_bottom * fade_top * strength).min(1.0);
        let centre = pos2(rect.left() + flake.x, rect.top() + flake.y);
        painter.circle_filled(centre, flake.radius * 2.8, halo.gamma_multiply((alpha * glow).min(1.0)));
        let colour = if flake.depth > 0.6 && !light {
            Color32::WHITE
        } else {
            core
        };
        painter.circle_filled(centre, flake.radius, colour.gamma_multiply(alpha));
    }
}
// ---- Full now-playing screen ----

/// How much of the cover's colour the screen's background carries.
const NP_TINT_STRENGTH: f32 = 0.34;
/// How solid the card is (1.0 = fully solid; lower shows the window through).
const NP_OPACITY: f32 = 0.86;
/// Set to false to turn the automatic pop-up off.
const NP_AUTO: bool = true;
/// Seconds away before the screen pops up by itself.
const NP_AUTO_SECONDS: f64 = 6.0;
/// false: pops up when Spotifast is not the focused window.
/// true: pops up when Spotifast is focused but you haven't touched the
/// mouse or keyboard for a while.
const NP_AUTO_WHEN_IDLE: bool = false;

#[derive(Clone, Copy)]
struct NpAuto {
    since: f64,
    auto: bool,
}

/// Soft waves for the now-playing screen, with their own memory so they
/// never disturb the player bar's visualizer. They fade out toward the
/// bottom and sides, so nothing pokes past the card's rounded corners.
fn now_playing_waves(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[f32],
    colours: &[Color32],
    strength: f32,
) {
    let light = strength > 1.0;
    let chosen: Vec<Color32> = if LOCK_PURPLE {
        purple_colours(light)
    } else {
        colours.to_vec()
    };
    if levels.is_empty() || chosen.is_empty() {
        return;
    }
    const BANDS: usize = 16;
    let target = blur_bands(&reduce_levels(levels, BANDS));
    let dt = painter.ctx().input(|input| input.stable_dt.clamp(0.0, 0.1));
    let rises = [0.03_f32, 0.06, 0.11];
    let falls = [0.12_f32, 0.24, 0.42];
    let smoothed: Vec<Vec<f32>> = painter.ctx().data_mut(|data| {
        let state: &mut Vec<Vec<f32>> = data
            .get_temp_mut_or_insert_with(egui::Id::new("now-playing-wave-state"), Vec::new);
        if state.len() != 3 || state.iter().any(|layer| layer.len() != BANDS) {
            *state = vec![target.clone(); 3];
        }
        for layer in 0..3 {
            for (value, goal) in state[layer].iter_mut().zip(&target) {
                let tau = if *goal > *value {
                    rises[layer]
                } else {
                    falls[layer]
                };
                *value += (*goal - *value) * (1.0 - (-dt / tau).exp());
            }
        }
        state.clone()
    });

    let step = 3.0_f32;
    let columns = (rect.width() / step).ceil().max(1.0) as usize;
    for layer in 0..3usize {
        let scale = 1.0 - layer as f32 * 0.14;
        let base = if LOCK_PURPLE {
            chosen[layer.min(chosen.len() - 1)]
        } else {
            swept(&chosen, layer as f32 / 2.0)
        };
        let alpha = ((0.42 - layer as f32 * 0.08) * strength).min(1.0);
        let mut mesh = egui::Mesh::default();
        for column in 0..=columns {
            let x = (rect.left() + column as f32 * step).min(rect.right());
            let f = (x - rect.left()) / rect.width();
            let edge = (f.min(1.0 - f) / 0.12).clamp(0.0, 1.0);
            let taper = edge * edge * (3.0 - 2.0 * edge);
            let height = bands_curve(&smoothed[layer], f) * scale * taper * rect.height();
            mesh.colored_vertex(
                pos2(x, rect.bottom() - height),
                base.gamma_multiply(alpha),
            );
            mesh.colored_vertex(pos2(x, rect.bottom()), Color32::TRANSPARENT);
            if column > 0 {
                let i = (column * 2) as u32;
                mesh.add_triangle(i - 2, i, i + 1);
                mesh.add_triangle(i - 2, i + 1, i - 1);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// The card laid over the whole window except the player bar: a big
/// cover, the title, and waves along the bottom, tinted with the cover's
/// colour. Press N to open or close it, Esc to close. It can also pop up
/// by itself after a few seconds away, and goes back down on return.
pub(crate) fn now_playing_screen(app: &mut App, ui: &mut egui::Ui, region: Rect) {
    let ctx = ui.ctx().clone();
    let (time, focused, active) = ctx.input(|input| {
        (
            input.time,
            input.viewport().focused.unwrap_or(true),
            !input.events.is_empty() || input.pointer.delta() != Vec2::ZERO,
        )
    });
    let typing = ctx.memory(|memory| memory.focused().is_some());
    if !typing && ctx.input(|input| input.key_pressed(egui::Key::N) && !input.modifiers.any()) {
        let open = super::now_playing_open(&ctx);
        super::set_now_playing_open(&ctx, !open);
    }

    // Pop up after a few seconds away, and back down on return.
    let playing = app.now_playing().is_some_and(|now| now.playing);
    let auto_id = egui::Id::new("now-playing-auto");
    let mut state = ctx
        .data(|data| data.get_temp::<NpAuto>(auto_id))
        .unwrap_or(NpAuto {
            since: time,
            auto: false,
        });
    let mut open = super::now_playing_open(&ctx);
    if !open {
        state.auto = false;
    }
    let away = if NP_AUTO_WHEN_IDLE {
        focused && !active
    } else {
        !focused
    };
    if !away {
        state.since = time;
    }
    if NP_AUTO {
        if away && playing && !open {
            if time - state.since >= NP_AUTO_SECONDS {
                super::set_now_playing_open(&ctx, true);
                state.auto = true;
                open = true;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(400));
            }
        }
        if state.auto && open && !away {
            super::set_now_playing_open(&ctx, false);
            state.auto = false;
            open = false;
        }
    }
    ctx.data_mut(|data| data.insert_temp(auto_id, state));

    if !open {
        return;
    }
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        super::set_now_playing_open(&ctx, false);
        return;
    }
    let Some(now) = app.now_playing() else {
        super::set_now_playing_open(&ctx, false);
        return;
    };
    let palette = app.palette;
    let gap = super::panel_gap();
    let card = Rect::from_min_max(
        pos2(region.left() + gap, region.top() + gap),
        pos2(
            region.right() - gap,
            region.bottom() - theme::PLAYER_BAR_HEIGHT - 2.0 * gap,
        ),
    );
    if card.width() < 220.0 || card.height() < 220.0 {
        return;
    }

    // The background: the window colour with the cover's colour in it,
    // easing across when the song changes, and a little see-through.
    let target = match app.now_playing_tint() {
        Some(tint) => super::blend(palette.window, super::calm(tint), NP_TINT_STRENGTH),
        None => super::blend(
            palette.window,
            super::calm(palette.accent),
            NP_TINT_STRENGTH * 0.6,
        ),
    };
    let [r, g, b, _] = target.to_srgba_unmultiplied();
    let seconds = crate::motion::seconds(&ctx, TINT_FADE_SECONDS);
    let channel = |axis: &'static str, value: u8| {
        ctx.animate_value_with_time(
            egui::Id::new(("now-playing-fill", axis)),
            f32::from(value),
            seconds,
        )
        .round()
        .clamp(0.0, 255.0) as u8
    };
    let fill = Color32::from_rgba_unmultiplied(
        channel("r", r),
        channel("g", g),
        channel("b", b),
        (NP_OPACITY.clamp(0.0, 1.0) * 255.0) as u8,
    );

    // The music, from the same source the player bar's visualizer uses.
    let dark = ui.visuals().dark_mode;
    let colours = vis_colours(app.now_playing_palette(), palette.accent, dark);
    let strength = if dark { 1.0 } else { LIGHT_STRENGTH };
    let sounding = app.visualizer_sounding(Some(&now));
    let samples = if sounding {
        app.winamp
            .tap
            .window(crate::vis::WIDE_SAMPLES, app.visualizer_lag())
    } else {
        Vec::new()
    };
    let levels: Vec<f32> = app
        .player_bar_analyser
        .step(&samples, std::time::Instant::now())
        .to_vec();
    if sounding || !app.player_bar_analyser.settled() {
        theme::visualiser_frame(&ctx, app.visualiser_fps());
    }

    let id = egui::Id::new("now-playing-screen");
    egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(card.min)
        .show(&ctx, |ui| {
            // This also stops clicks falling through to the page below.
            let (rect, _block) = ui.allocate_exact_size(card.size(), Sense::click_and_drag());
            let painter = ui.painter().clone();
            painter.rect_filled(rect, 12.0, fill);

            let waves = Rect::from_min_max(
                pos2(rect.left(), rect.bottom() - rect.height() * 0.45),
                rect.right_bottom(),
            );
            now_playing_waves(&painter.with_clip_rect(rect), waves, &levels, &colours, strength);

            let side = (rect.height() * 0.46)
                .min(rect.width() * 0.4)
                .clamp(120.0, 320.0);
            let cover = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + rect.height() * 0.10 + side / 2.0),
                Vec2::splat(side),
            );
            painter.rect_filled(
                cover.translate(vec2(0.0, 8.0)).expand(2.0),
                16.0,
                Color32::from_black_alpha(70),
            );
            super::widgets::playing_cover(
                ui,
                &palette,
                app.backend.art(),
                "now-playing-screen",
                app.small_art(&now, side),
                cover,
                14.0,
            );

            let text_painter = painter.with_clip_rect(rect.shrink(12.0));
            text_painter.text(
                pos2(rect.center().x, cover.bottom() + 18.0),
                egui::Align2::CENTER_TOP,
                &now.title,
                theme::medium(26.0),
                palette.text,
            );
            text_painter.text(
                pos2(rect.center().x, cover.bottom() + 54.0),
                egui::Align2::CENTER_TOP,
                &now.subtitle,
                theme::regular(15.0),
                palette.secondary,
            );
            painter.text(
                pos2(rect.left() + 20.0, rect.top() + 26.0),
                egui::Align2::LEFT_CENTER,
                "Now playing",
                theme::medium(12.0),
                palette.secondary,
            );

            let close_rect = Rect::from_center_size(
                pos2(rect.right() - 26.0, rect.top() + 26.0),
                Vec2::splat(32.0),
            );
            let close = ui.interact(close_rect, id.with("close"), Sense::click());
            let hover = if close.hovered() { 0.30 } else { 0.16 };
            painter.circle_filled(
                close_rect.center(),
                15.0,
                palette.text.gamma_multiply(hover),
            );
            let c = close_rect.center();
            let stroke = egui::Stroke::new(2.0, palette.text);
            painter.line_segment([pos2(c.x - 6.0, c.y - 3.0), pos2(c.x, c.y + 3.0)], stroke);
            painter.line_segment([pos2(c.x, c.y + 3.0), pos2(c.x + 6.0, c.y - 3.0)], stroke);
            if close.clicked() {
                super::set_now_playing_open(ui.ctx(), false);
            }
        });
}