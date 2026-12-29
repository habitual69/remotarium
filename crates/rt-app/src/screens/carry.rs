//! Files on their way with the pointer. The row that was grabbed turns into a small card that
//! follows the hand, goes into the folder where it is let go, or back to its row.
use crate::{
    motion::{self, At, Level, MOVE, QUICK, THROWN},
    theme::{Tokens, regular, semibold, solid},
};
use eframe::egui::{
    Align2, Color32, Context, CornerRadius, Id, LayerId, Order, Painter, Pos2, Rect, StrokeKind,
    Vec2, lerp, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;

/// The row that was grabbed, and where the pointer had it.
#[derive(Clone)]
pub struct Grab {
    pub row: Rect,
    pub at: Pos2,
    pub glyph: &'static str,
    pub name: String,
}

/// What would happen if the files were let go here.
#[derive(Clone, Copy, PartialEq)]
pub enum Verb {
    Nothing,
    Copy,
    Move,
}

#[derive(Clone)]
struct Card {
    grab: Grab,
    count: usize,
    text: String,
    verb: Verb,
    /// From the size of the row to that of the card.
    lift: At,
    /// How far it is from the pointer, which matters only once it is let go.
    corner: Pos2,
    time: f64,
}

#[derive(Clone)]
struct Flight {
    card: Card,
    x: At,
    y: At,
    left: At,
    to: Rect,
    home: bool,
}

const SIZE: Vec2 = vec2(216.0, 46.0);
/// From the pointer to the card, so that the card never hides the folder below it.
const AWAY: Vec2 = vec2(12.0, 10.0);

fn grab_id() -> Id {
    Id::unique("grabbed row")
}
fn card_id() -> Id {
    Id::unique("carried card")
}
fn flight_id() -> Id {
    Id::unique("card in flight")
}

pub fn painter(ctx: &Context) -> Painter {
    ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("drop")))
}

pub fn grab(ctx: &Context, grab: Grab) {
    ctx.data_mut(|d| {
        d.insert_temp(grab_id(), grab);
        d.remove::<Card>(card_id());
    });
}

/// Draws the card at the pointer.
pub fn show(ctx: &Context, t: Tokens, p: Pos2, count: usize, verb: Verb, text: String) {
    let Some(grab) = ctx.data(|d| d.get_temp::<Grab>(grab_id())) else {
        return;
    };
    let now = ctx.input(|i| i.time);
    let start = match motion::level(ctx) {
        Level::Full => At::default(),
        _ => At::new(1.0),
    };
    let old = ctx.data(|d| d.get_temp::<Card>(card_id()));
    let (lift, time) = old.map_or((start, now), |c| (c.lift, c.time));
    let dt = ctx.input(|i| i.stable_dt.min(0.1)).min((now - time) as f32);
    let lift = lift.step(1.0, MOVE, dt);
    if !lift.is_at(1.0) {
        ctx.request_repaint();
    }
    // It is always where the hand is, also while it is still getting smaller.
    let whole = ctx.content_rect();
    let mut corner = p + AWAY;
    corner.x = corner.x.min(whole.right() - SIZE.x - 8.0);
    corner.y = corner.y.min(whole.bottom() - SIZE.y - 8.0);
    let row = grab.row.min + (p - grab.at);
    let card = Card {
        corner: row + (corner - row) * lift.value,
        grab,
        count,
        text,
        verb,
        lift,
        time: now,
    };
    draw(ctx, &painter(ctx), t, &card, 1.0, 1.0);
    ctx.data_mut(|d| d.insert_temp(card_id(), card));
}

/// Lets go of the card: over `into`, or else where it can't stay.
pub fn release(ctx: &Context, into: Option<Rect>) {
    let card = ctx.data_mut(|d| {
        let card = d.get_temp::<Card>(card_id());
        d.remove::<Card>(card_id());
        d.remove::<Grab>(grab_id());
        card
    });
    let Some(card) = card.filter(|_| motion::level(ctx) != Level::Still) else {
        return;
    };
    // It goes on as fast as the hand was.
    let speed = ctx.input(|i| i.pointer.velocity());
    let at = |value, speed| At { value, speed };
    let flight = Flight {
        x: at(card.corner.x, speed.x),
        y: at(card.corner.y, speed.y),
        left: At::new(1.0),
        to: into.unwrap_or(card.grab.row),
        home: into.is_none(),
        card,
    };
    ctx.data_mut(|d| d.insert_temp(flight_id(), flight));
    ctx.request_repaint();
}

/// Whether a card is with the pointer.
pub fn is_carried(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<Card>(card_id())).is_some()
}

/// Goes on with a card that was let go. Call in every frame.
pub fn fly(ctx: &Context, t: Tokens) {
    let Some(mut f) = ctx.data(|d| d.get_temp::<Flight>(flight_id())) else {
        return;
    };
    let now = ctx.input(|i| i.time);
    let dt = ctx
        .input(|i| i.stable_dt.min(0.1))
        .min((now - f.card.time) as f32);
    f.card.time = now;
    let moves = motion::level(ctx) == Level::Full;
    let to = match f.home {
        true => f.to.min,
        // Into the picture at the start of the row, or the middle of a larger place.
        false if f.to.height() < 60.0 => f.to.left_center() + vec2(8.0, -8.0),
        false => f.to.center(),
    };
    if moves {
        f.x = f.x.step(to.x, THROWN, dt);
        f.y = f.y.step(to.y, THROWN, dt);
        if f.home {
            f.card.lift = f.card.lift.step(0.0, MOVE, dt);
        }
    }
    f.left = f.left.step(0.0, if f.home { MOVE } else { QUICK }, dt);
    let left = f.left.value.clamp(0.0, 1.0);
    if left < 0.01 {
        ctx.data_mut(|d| d.remove::<Flight>(flight_id()));
        return;
    }
    ctx.request_repaint();
    f.card.corner = pos2(f.x.value, f.y.value);
    let size = match f.home || !moves {
        true => 1.0,
        false => lerp(0.25..=1.0, left),
    };
    // Back home it is seen until it is there.
    let opacity = if f.home { (left * 2.5).min(1.0) } else { left };
    draw(ctx, &painter(ctx), t, &f.card, size, opacity);
    ctx.data_mut(|d| d.insert_temp(flight_id(), f));
}

fn draw(ctx: &Context, p: &Painter, t: Tokens, c: &Card, size: f32, opacity: f32) {
    let mut p = p.clone();
    p.set_opacity(opacity);
    let lift = c.lift.value.clamp(0.0, 1.0);
    let whole = c.grab.row.size() + (SIZE - c.grab.row.size()) * lift;
    let rect = Rect::from_min_size(c.corner, whole * size);
    let round = CornerRadius::same((14.0 * size) as u8);
    let edge = (1.0, t.line.lerp_to_gamma(t.accent, 0.35 * lift));
    // One sheet behind it for two files, and two for more.
    for i in (1..c.count.min(3)).rev() {
        let more = vec2(1.0, 1.0) * 5.0 * i as f32 * lift * size;
        let sheet = rect.translate(more).shrink2(vec2(2.0 * i as f32, 0.0));
        p.rect(sheet, round, t.raised, (1.0, t.line), StrokeKind::Inside);
    }
    let shadow = eframe::egui::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha((90.0 * lift) as u8),
    };
    p.add(shadow.as_shape(rect, round));
    p.rect(rect, round, t.raised, edge, StrokeKind::Inside);
    if size < 0.7 {
        return;
    }
    let inside = p.with_clip_rect(rect);
    let middle = Align2::CENTER_CENTER;
    let picture = rect.left_center() + vec2(lerp(21.0..=23.0, lift), 0.0) * size;
    let tint = match c.grab.glyph {
        icon::FOLDER_SIMPLE => t.parts[0],
        _ => t.muted,
    };
    inside.text(picture, middle, c.grab.glyph, solid(18.0 * size), tint);
    let line = |text: &str, font, color, up: f32| {
        let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = TextWrapping::truncate_at_width((rect.width() - 58.0 * size).max(20.0));
        let text = inside.layout_job(job);
        let at = rect.left_center() + vec2(42.0 * size, up * lift * size - text.size().y / 2.0);
        inside.galley(at, text, color);
    };
    line(&c.grab.name, semibold(13.0 * size), t.text, -8.0);
    let more = t.muted.gamma_multiply(lift);
    line(&c.text, regular(12.0 * size), more, 9.0);
    // What would happen, at the corner of the picture.
    for (verb, glyph, color) in [
        (Verb::Copy, icon::PLUS, t.up),
        (Verb::Move, icon::ARROW_RIGHT, t.parts[0]),
    ] {
        let on = motion::fade(ctx, card_id().with(glyph), c.verb == verb) * lift;
        if on > 0.0 {
            let at = picture + vec2(9.0, 9.0) * size;
            p.circle(at, 8.0 * size * on, color, (1.5, t.raised));
            let white = Color32::WHITE.gamma_multiply(on);
            p.text(at, middle, glyph, regular(9.5 * size), white);
        }
    }
    if c.count > 1 {
        let text = p.layout_no_wrap(c.count.to_string(), semibold(11.0), t.on_accent);
        let wide = (text.size().x + 12.0).max(20.0);
        let at = rect.right_top() + vec2(-4.0, 3.0);
        let back = Rect::from_center_size(at, vec2(wide, 20.0) * lift);
        p.rect_filled(back, 10, t.fill);
        if lift > 0.6 {
            p.galley(back.center() - text.size() / 2.0, text, t.on_accent);
        }
    }
}

/// Marks where things would go. The mark glides from one place to the next.
pub fn mark(ctx: &Context, t: Tokens, place: Option<Rect>) {
    let id = Id::unique("drop mark");
    let place = place.map(|r| motion::glide(ctx, id, r.shrink(1.0), Pos2::ZERO));
    if let Some(rect) = place {
        ctx.data_mut(|d| d.insert_temp(id.with("last"), rect));
    }
    let on = motion::fade(ctx, id.with("on"), place.is_some());
    let last = place.or_else(|| ctx.data(|d| d.get_temp(id.with("last"))));
    let (Some(rect), true) = (last, on > 0.0) else {
        return;
    };
    let p = painter(ctx);
    // A small place is lit more than a whole pane.
    let fill = if rect.height() < 60.0 { 0.18 } else { 0.05 };
    let round = if rect.height() < 60.0 {
        10
    } else {
        crate::theme::ROUND
    };
    let fill = t.accent.gamma_multiply(fill * on);
    let edge = (2.0, t.accent.gamma_multiply(on));
    p.rect(rect, round, fill, edge, StrokeKind::Inside);
}
