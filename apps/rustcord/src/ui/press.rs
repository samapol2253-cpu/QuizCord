//! Phoenix's press look on whatever you click: while the mouse button is down
//! on a button or row, it shrinks by 8 points of its width on a clamped
//! 300/27 spring (Phoenix's `press_look`, read from its buttons), and springs
//! back when you let go. It answers the moment the button goes down, before
//! the click itself does anything.
//!
//! It's applied once a frame to the pressed widget, wherever it is, so no
//! widget has to ask for it. What it leaves alone: things that drag (text
//! selection, sliders, scroll bars; a widget can opt in with [`target`]),
//! anything bigger than a button or a row (a whole message, a card), and
//! everything while Reduced Motion is on. RustCord caps the shrink at 6 % so a
//! small icon doesn't lose a sixth of itself.

use super::motion::Spring;
use eframe::egui::{self, emath::TSTransform, Id, LayerId, Rect};
use std::cell::RefCell;

/// How far a pressed widget shrinks: 8 points of its width (Phoenix), at
/// most 6 % (RustCord's).
const SHRINK: f32 = 8.0;
const MOST: f32 = 0.06;
/// Bigger than this isn't a button or a row.
const MAX_W: f32 = 480.0;
const MAX_H: f32 = 160.0;

/// The widget the look is on: its spring (`depth` 1 = fully pressed),
/// where it's drawn, and whether it's still held.
#[derive(Clone, Copy)]
struct Pressed {
    id: Id,
    /// `depth - target` when the spring last started, its speed then, and when.
    x0: f32,
    v0: f32,
    since: f64,
    target: f32,
}

#[derive(Default)]
struct State {
    pressed: Option<Pressed>,
    /// Widgets that asked for the look on part of themselves this frame (or
    /// though they drag): id → the part that shrinks.
    targets: Vec<(Id, Rect)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Give the widget `id` the press look on `visual` only (a rail icon in its
/// 72 px row, without the selection pill), and even though it drags. Call it
/// each frame the widget is drawn.
pub fn target(id: Id, visual: Rect) {
    STATE.with(|s| s.borrow_mut().targets.push((id, visual)));
}

/// Find the pressed widget and shrink what it painted. Once a frame, after
/// everything is drawn.
pub fn end_frame(ctx: &egui::Context) {
    let targets = STATE.with(|s| std::mem::take(&mut s.borrow_mut().targets));
    if super::REDUCED_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
        STATE.with(|s| s.borrow_mut().pressed = None);
        return;
    }
    let visual_of = |r: &egui::Response| targets.iter().find(|(id, _)| *id == r.id).map(|(_, v)| *v);
    let down = ctx.input(|i| i.pointer.primary_down());
    let hovered = if down { ctx.interaction_snapshot(|i| i.hovered.iter().copied().collect::<Vec<_>>()) } else { Vec::new() };
    let held = hovered
        .into_iter()
        .filter_map(|id| ctx.read_response(id))
        .find(|r| {
            r.is_pointer_button_down_on()
                && r.sense.click
                && r.enabled()
                && (visual_of(r).is_some() || !r.sense.drag)
                && r.rect.width() <= MAX_W
                && r.rect.height() <= MAX_H
        });
    let now = ctx.input(|i| i.time);
    let spring = Spring::PRESS;
    let (id, depth) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let mut p = match (s.pressed, &held) {
            // A new press starts from rest.
            (Some(p), Some(r)) if p.id != r.id => Pressed { id: r.id, x0: -1.0, v0: 0.0, since: now, target: 1.0 },
            (None, Some(r)) => Pressed { id: r.id, x0: -1.0, v0: 0.0, since: now, target: 1.0 },
            (Some(p), _) => p,
            (None, None) => return (None, 0.0),
        };
        let (mut x, mut v) = spring.solve(p.x0, p.v0, (now - p.since) as f32);
        // Clamped like Phoenix's: it stops at its target rather than passing it.
        if x * p.x0 < 0.0 {
            (x, v) = (0.0, 0.0);
        }
        let target = if held.is_some() { 1.0 } else { 0.0 };
        if target != p.target {
            // Turn round from where it is, keeping its speed.
            p = Pressed { x0: p.target + x - target, v0: v, since: now, target, ..p };
            (x, v) = (p.x0, p.v0);
        }
        let settled = spring.settled(x, v);
        if settled && target == 0.0 {
            s.pressed = None;
            return (None, 0.0);
        }
        s.pressed = Some(p);
        if !settled {
            ctx.request_repaint();
        }
        (Some(p.id), if settled { target } else { target + x })
    });
    let Some(id) = id.filter(|_| depth > 0.0) else { return };
    let Some(resp) = held.filter(|r| r.id == id).or_else(|| ctx.read_response(id)) else { return };
    // A widget that named its visual part shrinks that (and what sits on its
    // edge, like a badge); others shrink everything drawn inside them.
    let (visual, reach) = match visual_of(&resp) {
        Some(v) => (v, v.expand(8.0)),
        None => (resp.rect, resp.rect.expand(1.0)),
    };
    let scale = 1.0 - depth * (SHRINK / visual.width().max(1.0)).min(MOST);
    shrink_inside(ctx, resp.layer_id, reach, visual.center(), scale);
}

/// Scale every shape on `layer` lying wholly inside `reach` about `centre`.
fn shrink_inside(ctx: &egui::Context, layer: LayerId, reach: Rect, centre: egui::Pos2, scale: f32) {
    let transform = TSTransform::new(centre.to_vec2() * (1.0 - scale), scale);
    ctx.graphics_mut(|g| {
        let list = g.entry(layer);
        let inside: Vec<usize> = list
            .all_entries()
            .enumerate()
            .filter(|(_, c)| !matches!(c.shape, egui::Shape::Noop) && reach.contains_rect(c.shape.visual_bounding_rect()))
            .map(|(i, _)| i)
            .collect();
        for i in inside {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                c.clip_rect = transform.mul_rect(c.clip_rect);
                c.shape.transform(transform);
            });
        }
    });
}
