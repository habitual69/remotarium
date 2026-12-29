//! How things move. Everything is a spring: it starts from where a thing is on the screen and
//! keeps its speed, so it can be turned around at any moment. Nothing waits for a movement to
//! end, and nothing is drawn again once all of them have settled.
use eframe::egui::{
    Context, Id, Order, Plugin, Pos2, Rect, Shape, Ui, Vec2, ViewportId,
    emath::TSTransform,
    epaint::{ClippedShape, Color32, shape_transform::adjust_colors},
    layers::ShapeIdx,
    mutex::Mutex,
    pos2, vec2,
};
use std::{collections::HashMap, f32::consts::TAU, sync::Arc, time::Duration};

/// How much may move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Full,
    /// Things fade, but stay in their place. For people who get dizzy from movement.
    Calm,
    /// Everything is at its end at once. For pictures in tests.
    Still,
}

fn level_id() -> Id {
    Id::unique("motion")
}

pub fn level(ctx: &Context) -> Level {
    // egui's own switch for the same thing.
    if ctx.global_style().animation_time == 0.0 {
        return Level::Still;
    }
    ctx.data(|d| d.get_temp(level_id())).unwrap_or(Level::Full)
}

/// As the person chose it, or else as their computer has it.
pub fn choose(ctx: &Context, name: Option<&str>) {
    match name {
        Some("full") => set(ctx, Level::Full),
        Some("calm") => set(ctx, Level::Calm),
        _ => {
            let ask = |ctx: &Context| {
                let calm = crate::desktop::calm::is_wanted();
                set(ctx, if calm { Level::Calm } else { Level::Full });
            };
            if cfg!(windows) {
                return ask(ctx);
            }
            let ctx = ctx.clone();
            std::thread::spawn(move || ask(&ctx));
        }
    }
}

pub fn set(ctx: &Context, level: Level) {
    ctx.data_mut(|d| d.insert_temp(level_id(), level));
    ctx.all_styles_mut(|s| {
        s.animation_time = match level {
            Level::Full => 0.14,
            Level::Calm => 0.12,
            Level::Still => 0.0,
        };
    });
}

/// How fast a thing gets to its place, in seconds, and whether it swings: not at all with a
/// `damping` of 1.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub response: f32,
    pub damping: f32,
}

const fn spring(response: f32, damping: f32) -> Spring {
    Spring { response, damping }
}

/// For things that move across the screen.
pub const MOVE: Spring = spring(0.34, 1.0);
/// For colors, and for what answers the pointer.
pub const QUICK: Spring = spring(0.2, 1.0);
/// The moment a button goes down.
const PRESS: Spring = spring(0.1, 1.0);
/// For what a hand let go of.
pub const THROWN: Spring = spring(0.36, 0.8);

/// Where a thing is and how fast it moves.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct At {
    pub value: f32,
    pub speed: f32,
}

/// Close enough to be there: less than anyone can see, in points or as a part of 1.
const THERE: f32 = 0.002;

impl At {
    pub fn new(value: f32) -> Self {
        Self { value, speed: 0.0 }
    }

    /// Exact for any `dt`, so a slow frame can't make it shake.
    pub fn step(self, to: f32, s: Spring, dt: f32) -> Self {
        let w = TAU / s.response;
        let (x, v) = (self.value - to, self.speed);
        let (x, v) = if s.damping >= 1.0 {
            let e = (-w * dt).exp();
            let b = v + w * x;
            ((x + b * dt) * e, (v - w * b * dt) * e)
        } else {
            let e = (-s.damping * w * dt).exp();
            let wd = w * (1.0 - s.damping * s.damping).sqrt();
            let (sin, cos) = (wd * dt).sin_cos();
            let pull = s.damping * w;
            (
                e * (x * cos + (v + pull * x) / wd * sin),
                e * (v * cos - (w * w * x + pull * v) / wd * sin),
            )
        };
        if x.abs() < THERE && v.abs() < THERE * 20.0 {
            return Self::new(to);
        }
        Self {
            value: to + x,
            speed: v,
        }
    }

    pub fn is_at(self, to: f32) -> bool {
        self == Self::new(to)
    }
}

/// For how long things have moved since the last frame.
fn passed(ctx: &Context, last: f64) -> f32 {
    ctx.input(|i| ((i.time - last) as f32).clamp(0.0, i.stable_dt.min(0.1)))
}

#[derive(Clone, Copy)]
struct Kept {
    at: At,
    time: f64,
    frame: u64,
}

fn moved(ctx: &Context, id: Id, to: f32, s: Spring) -> f32 {
    let (time, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let old = ctx.data(|d| d.get_temp::<Kept>(id));
    // What was not on the screen has nowhere to come from.
    let at = match old.filter(|k| k.frame + 1 >= frame) {
        Some(k) => k.at.step(to, s, passed(ctx, k.time)),
        None => At::new(to),
    };
    ctx.data_mut(|d| d.insert_temp(id, Kept { at, time, frame }));
    if !at.is_at(to) {
        ctx.request_repaint();
    }
    at.value
}

/// Follows a position or a size.
pub fn follow(ctx: &Context, id: Id, to: f32, s: Spring) -> f32 {
    match level(ctx) {
        Level::Full => moved(ctx, id, to, s),
        _ => to,
    }
}

/// Puts it there at once, as a hand that holds it does.
pub fn jump(ctx: &Context, id: Id, to: f32) {
    let (time, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let at = At::new(to);
    ctx.data_mut(|d| d.insert_temp(id, Kept { at, time, frame }));
}

/// From 0 to 1 while something becomes true, for colors.
pub fn fade(ctx: &Context, id: Id, on: bool) -> f32 {
    let to = f32::from(u8::from(on));
    match level(ctx) {
        Level::Still => to,
        _ => moved(ctx, id, to, QUICK).clamp(0.0, 1.0),
    }
}

/// From 0 to 1 a moment after it was drawn for the first time. For what says that something
/// takes long, which is not worth a flicker if it does not.
pub fn late(ctx: &Context, id: Id) -> f32 {
    if level(ctx) == Level::Still {
        return 1.0;
    }
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let old = ctx.data(|d| d.get_temp::<(f64, u64)>(id));
    let since = old.filter(|o| o.1 + 1 >= frame).map_or(now, |o| o.0);
    ctx.data_mut(|d| d.insert_temp(id, (since, frame)));
    let part = ((now - since - 0.1) / 0.2).clamp(0.0, 1.0) as f32;
    if part < 1.0 {
        ctx.request_repaint();
    }
    part
}

/// A box that glides to where it is needed next, such as the mark of what is chosen. The side
/// that goes ahead is faster, so the box stretches a little on its way. `origin` is what it
/// belongs to, and moves along with.
pub fn glide(ctx: &Context, id: Id, to: Rect, origin: Pos2) -> Rect {
    if level(ctx) != Level::Full {
        return to;
    }
    let (ahead, behind) = (spring(0.24, 1.0), spring(0.36, 1.0));
    let to = to.translate(-origin.to_vec2());
    let last = ctx.data(|d| d.get_temp::<Rect>(id)).unwrap_or(to);
    let side = |name: &str, to: f32, on: bool| {
        let s = if on { ahead } else { behind };
        moved(ctx, id.with(name), to, s)
    };
    let on = to.center() - last.center();
    let now = Rect::from_min_max(
        pos2(
            side("left", to.left(), on.x < 0.0),
            side("top", to.top(), on.y < 0.0),
        ),
        pos2(
            side("right", to.right(), on.x > 0.0),
            side("bottom", to.bottom(), on.y > 0.0),
        ),
    );
    ctx.data_mut(|d| d.insert_temp(id, now));
    now.translate(origin.to_vec2())
}

fn all_colors(shape: &mut Shape, opacity: f32) {
    adjust_colors(shape, move |c| {
        if *c != Color32::PLACEHOLDER {
            *c = c.gamma_multiply(opacity);
        }
    });
}

/// Smaller or larger, seen from a point that stays.
pub fn zoom(around: Pos2, by: f32) -> TSTransform {
    TSTransform::from_translation(around.to_vec2() * (1.0 - by)) * TSTransform::from_scaling(by)
}

/// Draws what was drawn before, fainter and elsewhere.
fn again(
    ctx: &Context,
    layer: eframe::egui::LayerId,
    shapes: &[ClippedShape],
    opacity: f32,
    by: TSTransform,
    inside: Rect,
) {
    if opacity <= 0.0 {
        return;
    }
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        for s in shapes {
            let mut shape = s.shape.clone();
            if opacity < 1.0 {
                all_colors(&mut shape, opacity);
            }
            let clip = by.mul_rect(s.clip_rect).intersect(inside);
            let i = list.add(clip, shape);
            list.mutate_shape(i, |c| {
                c.transform_after_tessellation = by * s.transform_after_tessellation;
            });
        }
    });
}

/// What was drawn since `from`.
fn drawn(ctx: &Context, layer: eframe::egui::LayerId, from: ShapeIdx) -> Vec<ClippedShape> {
    ctx.graphics(|g| {
        let all = g.get(layer).map(|l| l.all_entries().skip(from.0));
        let real = |s: &&ClippedShape| s.shape != Shape::Noop;
        all.map(|all| all.filter(real).cloned().collect())
            .unwrap_or_default()
    })
}

fn next(ctx: &Context, layer: eframe::egui::LayerId) -> ShapeIdx {
    ctx.graphics(|g| g.get(layer).map_or(ShapeIdx(0), |l| l.next_idx()))
}

struct Stage<K> {
    key: K,
    /// From 0, when something new came, to 1.
    p: At,
    way: Vec2,
    /// What the last frame showed, and how far from its place.
    last: Vec<ClippedShape>,
    off: Vec2,
    old: Vec<ClippedShape>,
    old_off: Vec2,
    time: f64,
    frame: u64,
    held: Option<f64>,
}

/// For how long the old contents stay, in case the new ones are there soon.
const PATIENCE: f64 = 0.16;

/// Shows something in place of something else. When `key` changes, the new contents come from
/// `way`, and the old ones leave to the other side.
///
/// With `wait`, the new contents are only a notice that something is loading. The old ones
/// stay for a moment, so nothing flickers if it does not take long.
pub fn swap<K: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut Ui,
    id: Id,
    key: &K,
    wait: bool,
    way: impl FnOnce(&K, &K) -> Vec2,
    add: impl FnOnce(&mut Ui),
) {
    let ctx = ui.ctx().clone();
    let level = level(&ctx);
    if level == Level::Still {
        return add(ui);
    }
    let (layer, inside) = (ui.layer_id(), ui.clip_rect());
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let stage = ctx.data_mut(|d| {
        let new = || {
            Arc::new(Mutex::new(Stage {
                key: key.clone(),
                p: At::new(1.0),
                way: Vec2::ZERO,
                last: vec![],
                off: Vec2::ZERO,
                old: vec![],
                old_off: Vec2::ZERO,
                time: now,
                frame,
                held: None,
            }))
        };
        d.get_temp_mut_or_insert_with(id, new).clone()
    });
    let mut s = stage.lock();
    if s.frame + 1 < frame {
        // Not on the screen until now.
        s.p = At::new(1.0);
        s.key = key.clone();
        (s.last, s.old, s.held) = (vec![], vec![], None);
    }
    s.frame = frame;
    if s.key != *key {
        let since = *s.held.get_or_insert(now);
        let left = PATIENCE - (now - since);
        if wait && left > 0.0 && !s.last.is_empty() {
            let there = TSTransform::from_translation(s.off);
            again(&ctx, layer, &s.last, 1.0, there, inside);
            s.time = now;
            ctx.request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
        let way = way(&s.key, key);
        s.way = if level == Level::Full {
            way
        } else {
            Vec2::ZERO
        };
        s.key = key.clone();
        s.p = At::new(0.0);
        s.old = std::mem::take(&mut s.last);
        s.old_off = s.off;
    }
    s.held = None;
    let dt = passed(&ctx, s.time);
    s.time = now;
    s.p = s.p.step(1.0, MOVE, dt);
    let p = s.p.value.clamp(0.0, 1.0);
    if s.p.is_at(1.0) {
        (s.old, s.off) = (vec![], Vec2::ZERO);
    } else {
        ctx.request_repaint();
        s.off = s.way * (1.0 - p);
        let gone = s.old_off - s.way * p * 0.6;
        let gone = TSTransform::from_translation(gone);
        again(&ctx, layer, &s.old, 1.0 - p * 1.5, gone, inside);
    }
    let from = next(&ctx, layer);
    let before = ui.opacity();
    if p < 1.0 {
        ui.multiply_opacity(p);
    }
    add(ui);
    ui.set_opacity(before);
    s.last = drawn(&ctx, layer, from);
    if s.off != Vec2::ZERO {
        let by = TSTransform::from_translation(s.off);
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            for i in from.0..list.next_idx().0 {
                list.mutate_shape(ShapeIdx(i), |c| {
                    c.clip_rect = by.mul_rect(c.clip_rect).intersect(inside);
                    c.transform_after_tessellation = by * c.transform_after_tessellation;
                });
            }
        });
    }
}

type Textures = Vec<(f64, crate::canvas::Canvas)>;

fn textures() -> Id {
    Id::unique("kept textures")
}

/// Keeps a picture until what showed it has faded away.
pub fn keep(ctx: &Context, texture: &crate::canvas::Canvas) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        let all: &mut Textures = d.get_temp_mut_or_default(textures());
        all.retain(|(at, t)| now - at < 1.0 && t.id() != texture.id());
        all.push((now, texture.clone()));
    });
}

struct Float {
    p: At,
    from: Pos2,
    shapes: Vec<ClippedShape>,
}

struct Pressed {
    id: Id,
    down: bool,
    p: At,
}

/// What all windows, menus and buttons have in common: menus and dialogs grow out of the place
/// that was clicked and go back there, and buttons give way when they are pressed.
#[derive(Default)]
pub struct Moves {
    open: HashMap<eframe::egui::LayerId, Float>,
    gone: Vec<(eframe::egui::LayerId, Float)>,
    pressed: Vec<Pressed>,
    /// Where and when the pointer last went down.
    click: Option<(Pos2, f64)>,
    time: f64,
}

/// Larger things are places and not buttons.
const LARGEST: Vec2 = vec2(640.0, 64.0);

impl Moves {
    fn press(&mut self, ctx: &Context, dt: f32) {
        let held = ctx.input(|i| i.pointer.primary_down());
        let over = ctx.interaction_snapshot(|i| i.hovered.clone());
        let down = over.iter().copied().find(|id| {
            held && ctx.read_response(*id).is_some_and(|r| {
                let button = r.sense.senses_click() && !r.sense.senses_drag();
                let small = r.rect.width() <= LARGEST.x && r.rect.height() <= LARGEST.y;
                button && small && r.enabled() && r.is_pointer_button_down_on()
            })
        });
        for p in &mut self.pressed {
            p.down = Some(p.id) == down;
        }
        if let Some(id) = down
            && !self.pressed.iter().any(|p| p.id == id)
        {
            let (p, down) = (At::default(), true);
            self.pressed.push(Pressed { id, down, p });
        }
        self.pressed.retain_mut(|p| {
            p.p = match p.down {
                true => p.p.step(1.0, PRESS, dt),
                false => p.p.step(0.0, QUICK, dt),
            };
            let end = if p.down { 1.0 } else { 0.0 };
            if !p.p.is_at(end) {
                ctx.request_repaint();
            }
            p.down || !p.p.is_at(0.0)
        });
        for p in &self.pressed {
            let Some(r) = ctx.read_response(p.id) else {
                continue;
            };
            // As many points at every size, as a finger would push it in.
            let less = (3.5 / r.rect.width().max(1.0)).clamp(0.008, 0.08);
            let by = zoom(r.rect.center(), 1.0 - less * p.p.value);
            let place = r.rect.expand(1.5);
            ctx.graphics_mut(|g| {
                let Some(list) = g.get_mut(r.layer_id) else {
                    return;
                };
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(ShapeIdx(i), |c| {
                        let b = c.shape.visual_bounding_rect();
                        if b.is_positive() && place.contains_rect(b) {
                            c.transform_after_tessellation = by * c.transform_after_tessellation;
                        }
                    });
                }
            });
        }
    }

    fn float(&mut self, ctx: &Context, dt: f32, moves: bool) {
        let whole = ctx.content_rect();
        let now = ctx.input(|i| i.time);
        let layers: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
        let mut open = HashMap::new();
        for layer in layers {
            if !matches!(layer.order, Order::Foreground | Order::Tooltip) {
                continue;
            }
            let shapes = drawn(ctx, layer, ShapeIdx(0));
            if shapes.is_empty() {
                continue;
            }
            let mut f = self.open.remove(&layer).unwrap_or_else(|| {
                let rect = ctx.memory(|m| m.area_rect(layer.id)).unwrap_or(whole);
                let click = self.click.filter(|(_, at)| now - at < 0.6);
                Float {
                    p: At::default(),
                    from: click.map_or(rect.center(), |(p, _)| rect.clamp(p)),
                    shapes: vec![],
                }
            });
            f.p = f.p.step(1.0, spring(0.26, 1.0), dt);
            f.shapes = shapes;
            if !f.p.is_at(1.0) {
                ctx.request_repaint();
                if moves {
                    let by = zoom(f.from, 0.94 + 0.06 * f.p.value);
                    ctx.graphics_mut(|g| {
                        let list = g.entry(layer);
                        for i in 0..list.next_idx().0 {
                            list.mutate_shape(ShapeIdx(i), |c| move_shape(c, by, whole));
                        }
                    });
                }
            }
            self.gone.retain(|(l, _)| *l != layer);
            open.insert(layer, f);
        }
        // What is left is no longer there.
        let gone = std::mem::replace(&mut self.open, open);
        self.gone.extend(gone);
        self.gone.retain_mut(|(layer, f)| {
            f.p = f.p.step(0.0, spring(0.2, 1.0), dt);
            let p = f.p.value.clamp(0.0, 1.0);
            if p < 0.02 {
                return false;
            }
            ctx.request_repaint();
            let by = match moves {
                true => zoom(f.from, 0.95 + 0.05 * p),
                false => TSTransform::IDENTITY,
            };
            ctx.graphics_mut(|g| {
                let list = g.entry(*layer);
                for s in &f.shapes {
                    let mut s = s.clone();
                    all_colors(&mut s.shape, p);
                    move_shape(&mut s, by, whole);
                    let i = list.add(s.clip_rect, Shape::Noop);
                    list.mutate_shape(i, |c| *c = s);
                }
            });
            true
        });
    }
}

/// All but the shade behind a dialog, which covers the window.
fn move_shape(c: &mut ClippedShape, by: TSTransform, whole: Rect) {
    if c.shape.visual_bounding_rect().contains_rect(whole) {
        return;
    }
    c.clip_rect = by.mul_rect(c.clip_rect);
    c.transform_after_tessellation = by * c.transform_after_tessellation;
}

impl Plugin for Moves {
    fn debug_name(&self) -> &'static str {
        "motion"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let level = level(&ctx);
        if ctx.viewport_id() != ViewportId::ROOT || level == Level::Still {
            return;
        }
        let dt = passed(&ctx, self.time);
        self.time = ctx.input(|i| i.time);
        if let Some(p) = ctx.input(|i| {
            let down = i.pointer.any_pressed();
            i.pointer.interact_pos().filter(|_| down)
        }) {
            self.click = Some((p, self.time));
        }
        if level == Level::Full {
            self.press(&ctx, dt);
        }
        self.float(&ctx, dt, level == Level::Full);
        if self.gone.is_empty() {
            ctx.data_mut(|d| {
                let all: &mut Textures = d.get_temp_mut_or_default(textures());
                all.retain(|(at, _)| self.time - at < 0.5);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut at: At, to: f32, s: Spring, dt: f32, time: f32) -> At {
        for _ in 0..(time / dt).round() as usize {
            at = at.step(to, s, dt);
        }
        at
    }

    #[test]
    fn a_spring_arrives_and_stops() {
        for s in [MOVE, QUICK, PRESS, THROWN] {
            let at = run(At::new(0.0), 500.0, s, 1.0 / 60.0, 2.0);
            assert!(at.is_at(500.0), "{s:?} {at:?}");
        }
    }

    #[test]
    fn the_way_does_not_depend_on_the_frame_rate() {
        for s in [MOVE, THROWN] {
            let slow = run(At::new(0.0), 100.0, s, 0.05, 0.1);
            let fast = run(At::new(0.0), 100.0, s, 0.005, 0.1);
            assert!((slow.value - fast.value).abs() < 0.1, "{slow:?} {fast:?}");
        }
    }

    #[test]
    fn only_what_was_thrown_goes_too_far() {
        let most = |s| {
            let (mut at, mut most) = (At::new(0.0), 0.0_f32);
            for _ in 0..120 {
                at = at.step(1.0, s, 1.0 / 60.0);
                most = most.max(at.value);
            }
            most
        };
        assert!(most(MOVE) <= 1.0);
        assert!(most(QUICK) <= 1.0);
        let thrown = most(THROWN);
        assert!(thrown > 1.0 && thrown < 1.05, "{thrown}");
    }

    #[test]
    fn turning_around_keeps_the_speed() {
        let at = run(At::new(0.0), 1.0, MOVE, 1.0 / 60.0, 0.1);
        let back = at.step(0.0, MOVE, 0.001);
        assert!(at.speed > 0.0);
        assert!((at.speed - back.speed).abs() < at.speed * 0.2);
    }
}
