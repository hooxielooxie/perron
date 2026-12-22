//! How things move. Every animation asks here first, so one setting stills them all, and each
//! one asks for the next frame only while it is on its way: a window at rest costs nothing.

use eframe::egui::{self, Pos2};

use crate::config::Motion;
use crate::win;

/// What hovering and small changes take, in seconds.
const BRIEF: f32 = 0.12;

#[derive(Clone, Copy, PartialEq)]
struct MayMove(bool);

/// Something that has come into view: since when, and when it was last seen there.
#[derive(Clone, Copy, Default)]
struct Seen {
    since: f64,
    frame: u64,
}

/// A value on its way to another.
#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    since: f64,
}

fn key() -> egui::Id {
    egui::Id::unique("motion")
}

/// Follows the setting, and the system's own one. Cheap enough for every frame.
pub fn set(ctx: &egui::Context, motion: Motion) {
    let may_move = MayMove(match motion {
        Motion::System => win::shows_animations(),
        Motion::Full => true,
        Motion::Off => false,
    });
    if ctx.data(|data| data.get_temp::<MayMove>(key())) == Some(may_move) {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(key(), may_move));
    ctx.all_styles_mut(|style| style.animation_time = if may_move.0 { BRIEF } else { 0.0 });
}

/// Whether anything may move now.
pub fn is_on(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<MayMove>(key())).is_none_or(|may_move| may_move.0)
}

/// Fast at first, then slower: how things here come to rest.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Slow, fast, slow: how a train leaves and arrives.
pub fn ease_both(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far something that has just appeared has come, 0 to 1, eased. `id` names the thing, which
/// has to ask on every frame it is shown: after a frame without it, it appears anew.
pub fn appear(ctx: &egui::Context, id: egui::Id, seconds: f32) -> f32 {
    if !is_on(ctx) {
        return 1.0;
    }
    let (now, frame) = (ctx.input(|input| input.time), ctx.cumulative_frame_nr());
    let seen = ctx.data(|data| data.get_temp::<Seen>(id)).filter(|seen| frame <= seen.frame + 1);
    let since = seen.map_or(now, |seen| seen.since);
    ctx.data_mut(|data| data.insert_temp(id, Seen { since, frame }));
    let t = (now - since) as f32 / seconds;
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease_out(t)
}

/// Lets something that stays in view appear anew, such as a chart that now shows other data.
pub fn forget(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|data| data.remove_temp::<Seen>(id));
}

/// Takes a value smoothly to where it should be. A new one starts at `first`.
pub fn glide(ctx: &egui::Context, id: egui::Id, first: f32, to: f32, seconds: f32) -> f32 {
    if !is_on(ctx) {
        put(ctx, id, to);
        return to;
    }
    let now = ctx.input(|input| input.time);
    let mut glide = ctx.data(|data| data.get_temp(id)).unwrap_or(Glide { from: first, to: first, since: now });
    let at = |glide: &Glide| egui::lerp(glide.from..=glide.to, ease_out((now - glide.since) as f32 / seconds));
    if glide.to != to {
        glide = Glide { from: at(&glide), to, since: now };
    }
    ctx.data_mut(|data| data.insert_temp(id, glide));
    if glide.from != glide.to && now - glide.since < f64::from(seconds) {
        ctx.request_repaint();
    }
    at(&glide)
}

/// Sets a gliding value at once; it moves on from there.
pub fn put(ctx: &egui::Context, id: egui::Id, value: f32) {
    ctx.data_mut(|data| data.insert_temp(id, Glide { from: value, to: value, since: 0.0 }));
}

pub fn length(line: &[Pos2]) -> f32 {
    line.windows(2).map(|pair| pair[0].distance(pair[1])).sum()
}

/// The part of a line between two distances from its start.
pub fn part(line: &[Pos2], from: f32, to: f32) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(line.len());
    let mut start = 0.0;
    for pair in line.windows(2) {
        let long = pair[0].distance(pair[1]);
        let (a, b) = ((from - start) / long, (to - start) / long);
        if long > 0.0 && a < 1.0 && b > 0.0 {
            if out.is_empty() {
                out.push(pair[0].lerp(pair[1], a.max(0.0)));
            }
            out.push(pair[0].lerp(pair[1], b.min(1.0)));
        }
        start += long;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn a_part_of_a_line_keeps_its_bends() {
        let line = [pos2(0.0, 0.0), pos2(0.0, 10.0), pos2(10.0, 10.0)];
        assert_eq!(length(&line), 20.0);
        assert_eq!(part(&line, 5.0, 15.0), [pos2(0.0, 5.0), pos2(0.0, 10.0), pos2(5.0, 10.0)]);
        assert_eq!(part(&line, -5.0, 5.0), [pos2(0.0, 0.0), pos2(0.0, 5.0)]);
        assert_eq!(part(&line, 0.0, 99.0), line);
        assert!(part(&line, 25.0, 30.0).is_empty());
    }

    #[test]
    fn a_value_glides_to_its_place_and_stops() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("value");
        let at = |time: f64, to: f32| {
            let mut shown = 0.0;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| shown = glide(ui.ctx(), id, 0.0, to, 0.2));
            // Nothing paints here, so the textures have nowhere to go.
            output.textures_delta.clear();
            shown
        };
        assert_eq!(at(1.0, 50.0), 0.0);
        let on_the_way = at(1.1, 50.0);
        assert!(on_the_way > 0.0 && on_the_way < 50.0);
        assert_eq!(at(1.3, 50.0), 50.0);
        assert_eq!(at(1.4, 20.0), 50.0);
        assert_eq!(at(1.7, 20.0), 20.0);
    }

    #[test]
    fn nothing_moves_when_motion_is_off() {
        let ctx = egui::Context::default();
        set(&ctx, Motion::Off);
        let id = egui::Id::unique("still");
        assert!(!is_on(&ctx));
        assert_eq!(appear(&ctx, id, 1.0), 1.0);
        assert_eq!(glide(&ctx, id.with("value"), 0.0, 5.0, 1.0), 5.0);
        assert_eq!(ctx.global_style().animation_time, 0.0);
    }
}
