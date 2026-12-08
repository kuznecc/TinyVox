//! The island: a black shape that grows out of the MacBook notch (or hangs from the top edge of a screen without
//! one), drawn by hand with AppKit. Top row beside the notch: level bars (left), elapsed time (right); below the
//! notch, once there are words: the island drops down (its width stays) and the live transcript runs in it,
//! centred while short, then scrolling like karaoke, older words fading out on the left.

use std::cell::RefCell;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBackingStoreType, NSBezierPath, NSColor, NSCompositingOperation, NSEvent,
    NSFont, NSGradient,
    NSFontAttributeName, NSFontWeightMedium, NSForegroundColorAttributeName, NSGraphicsContext, NSPanel, NSScreen,
    NSShadow, NSStatusWindowLevel, NSView, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_graphics::CGContext;
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSMutableAttributedString, NSPoint, NSRect, NSSize, NSString,
    NSTimer,
};

use crate::audio;

const WIN_W: f64 = 760.0;
const WIN_H: f64 = 150.0;
/// Width of each "wing" beside the notch.
const WING: f64 = 58.0;
/// Below the notch: the transcript line.
const ROW_H: f64 = 30.0;
const ROW_PAD_X: f64 = 20.0;
const BOTTOM_PAD: f64 = 8.0;
const RADIUS: f64 = 20.0;
/// The outward curves where the island meets the top edge, like the notch's own.
const EAR: f64 = 7.0;
/// The island's width: the notch plus a wing each side, at least this (screens without a notch).
const MIN_W: f64 = 300.0;
/// Width of the fade where older words leave on the left.
const FADE: f64 = 44.0;
/// Words kept for drawing: enough to overflow the line, bounded for long dictations.
const KEEP_WORDS: usize = 60;
const FONT_SIZE: f64 = 13.5;
const BAR_N: usize = 5;
const BAR_W: f64 = 3.0;
const BAR_GAP: f64 = 2.5;
const BAR_MIN: f64 = 3.0;
const BAR_MAX: f64 = 16.0;
const FPS: f64 = 60.0;
/// The line until the first words arrive.
const PLACEHOLDER: &str = "Speak…";
/// Extra height under the line for the download bar.
const PROGRESS_H: f64 = 12.0;
const HINT_SECS: f64 = 12.0;
/// Spring of the shape: slightly underdamped, so it settles with a hint of bounce.
const STIFF: f64 = 300.0;
const DAMP: f64 = 30.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// Holding the key.
    Rec,
    /// Final pass after the key went up.
    Busy,
    /// A model downloading: the line names it, a bar below fills, the right wing shows the percentage.
    Download,
    /// A faint hint in the line (how to start), wings empty.
    Hint,
    Error,
}

#[derive(Default)]
struct Spring {
    x: f64,
    v: f64,
}

impl Spring {
    fn step(&mut self, target: f64, dt: f64) {
        let a = STIFF * (target - self.x) - DAMP * self.v;
        self.v += a * dt;
        self.x += self.v * dt;
    }

    fn at(&self, target: f64) -> bool {
        (self.x - target).abs() < 0.5 && self.v.abs() < 5.0
    }
}

struct State {
    mode: Mode,
    visible: bool,
    /// Notch size on the current screen (width 0 without a notch; height: the menu bar's).
    notch: NSSize,
    w: Spring,
    h: Spring,
    level: f64,
    t: f64,
    hide_at: Option<f64>,
    stable: String,
    tail: String,
    line: Option<(Retained<NSAttributedString>, NSSize)>,
    /// Left edge of the text relative to the centre (eased, so new words slide in).
    text_x: f64,
    /// Download progress, 0..1, and as drawn (eased).
    percent: f64,
    shown_percent: f64,
}

struct Ui {
    panel: Retained<NSPanel>,
    view: Retained<IslandView>,
    timer: Option<Retained<NSTimer>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        mode: Mode::Rec, visible: false, notch: NSSize::new(0.0, 0.0), w: Spring::default(), h: Spring::default(),
        level: 0.0, t: 0.0, hide_at: None, stable: String::new(), tail: String::new(), line: None, text_x: 0.0, percent: 0.0, shown_percent: 0.0,
    });
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct IslandView;

    impl IslandView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            STATE.with_borrow(|s| draw(s, self.bounds()));
        }
    }
);

pub fn init(mtm: MainThreadMarker) {
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIN_W, WIN_H));
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        rect,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    // Above the menu bar, so the wings cover it beside the notch.
    panel.setLevel(NSStatusWindowLevel);
    panel.setIgnoresMouseEvents(true);
    panel.setHidesOnDeactivate(false);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::CanJoinAllApplications
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    let view: Retained<IslandView> = unsafe { msg_send![IslandView::alloc(mtm), initWithFrame: rect] };
    panel.setContentView(Some(&view));
    UI.set(Some(Ui { panel, view, timer: None }));
}

/// Shows the island (no text yet) in `mode`.
pub fn show(mode: Mode) {
    let hidden = UI.with_borrow(|ui| ui.as_ref().is_some_and(|ui| ui.timer.is_none()));
    let notch = if hidden { with_ui(|ui| place(&ui.panel)) } else { None };
    STATE.with_borrow_mut(|s| {
        s.mode = mode;
        s.visible = true;
        s.hide_at = None;
        s.stable.clear();
        s.tail.clear();
        // Dictation opens with its line already down, a faint prompt in it.
        s.line = (mode == Mode::Rec).then(|| faint(PLACEHOLDER));
        s.text_x = 0.0;
        if let Some(n) = notch {
            // Grows out of the notch.
            s.notch = n;
            s.w = Spring { x: n.width, v: 0.0 };
            s.h = Spring { x: n.height, v: 0.0 };
            s.t = 0.0;
            s.level = 0.0;
        }
    });
    with_ui(|ui| ui.panel.orderFrontRegardless());
    start_timer();
}

pub fn set_mode(mode: Mode) {
    STATE.with_borrow_mut(|s| s.mode = mode);
}

pub fn set_text(stable: &str, tail: &str) {
    STATE.with_borrow_mut(|s| {
        if s.stable == stable && s.tail == tail {
            return;
        }
        s.stable = stable.to_string();
        s.tail = tail.to_string();
        s.line = layout(&s.stable, &s.tail).or_else(|| Some(faint(PLACEHOLDER)));
    });
}

/// A faint one-line hint, until the next dictation or HINT_SECS.
pub fn hint(msg: &str) {
    show(Mode::Hint);
    STATE.with_borrow_mut(|s| {
        s.line = Some(faint(msg));
        s.hide_at = Some(s.t + HINT_SECS);
    });
}

pub fn error(msg: &str) {
    show(Mode::Error);
    STATE.with_borrow_mut(|s| {
        let line = styled(msg, &NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.45, 0.42, 1.0));
        let size = line.size();
        s.line = Some((line, size));
        s.hide_at = Some(s.t + 2.5);
    });
}

/// Shows a download of `title` at `frac` (0..1).
pub fn progress(title: &str, frac: f64) {
    if !STATE.with_borrow(|s| s.visible && s.mode == Mode::Download) {
        show(Mode::Download);
        STATE.with_borrow_mut(|s| {
            s.line = layout(title, "");
            s.shown_percent = 0.0;
        });
    }
    STATE.with_borrow_mut(|s| s.percent = frac);
}

/// Back into the notch.
pub fn hide() {
    STATE.with_borrow_mut(|s| s.visible = false);
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with_borrow_mut(|ui| f(ui.as_mut().expect("hud::init not called")))
}

/// Moves the window to the top centre of the screen under the mouse; returns that screen's notch size.
fn place(panel: &NSPanel) -> Option<NSSize> {
    let mtm = MainThreadMarker::new().unwrap();
    let mouse = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let screen = screens
        .iter()
        .find(|s| {
            let f = s.frame();
            mouse.x >= f.origin.x
                && mouse.x <= f.origin.x + f.size.width
                && mouse.y >= f.origin.y
                && mouse.y <= f.origin.y + f.size.height
        })
        .or_else(|| screens.firstObject())?;
    let f = screen.frame();
    let top = f.origin.y + f.size.height;
    let inset = screen.safeAreaInsets().top;
    let notch = if inset > 0.0 {
        let gap = f.size.width - screen.auxiliaryTopLeftArea().size.width - screen.auxiliaryTopRightArea().size.width;
        NSSize::new(gap, inset)
    } else {
        let bar = top - (screen.visibleFrame().origin.y + screen.visibleFrame().size.height);
        NSSize::new(0.0, bar.max(28.0))
    };
    let origin = NSPoint::new(f.origin.x + (f.size.width - WIN_W) / 2.0, top - WIN_H);
    panel.setFrame_display(NSRect::new(origin, NSSize::new(WIN_W, WIN_H)), false);
    Some(notch)
}

fn start_timer() {
    let running = UI.with_borrow(|ui| ui.as_ref().is_some_and(|ui| ui.timer.is_some()));
    if running {
        return;
    }
    let block = RcBlock::new(|_| tick());
    let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / FPS, true, &block) };
    with_ui(|ui| ui.timer = Some(timer));
}

fn tick() {
    let dt = 1.0 / FPS;
    let done = STATE.with_borrow_mut(|s| {
        s.t += dt;
        if s.hide_at.is_some_and(|h| s.t >= h) {
            s.visible = false;
        }
        s.shown_percent += (s.percent - s.shown_percent) * 0.2;
        // Level: fast attack, slow release.
        let rms = audio::level() as f64;
        let v = ((20.0 * (rms + 1e-7).log10() + 55.0) / 40.0).clamp(0.0, 1.0);
        let k = if v > s.level { 0.55 } else { 0.12 };
        s.level += (v - s.level) * k;
        let (tw, th) = target_size(s);
        if let Some((_, size)) = &s.line {
            // Centred while it fits the island as it is now, else its newest end at the right edge.
            let avail = s.w.x - 2.0 * ROW_PAD_X;
            let want = if size.width <= avail { -size.width / 2.0 } else { avail / 2.0 - size.width };
            let fresh = s.text_x == 0.0;
            s.text_x = if fresh { want } else { s.text_x + (want - s.text_x) * 0.3 };
        }
        s.w.step(tw, dt);
        s.h.step(th, dt);
        !s.visible && s.w.at(tw) && s.h.at(th)
    });
    with_ui(|ui| {
        if done {
            ui.panel.orderOut(None);
            if let Some(t) = ui.timer.take() {
                t.invalidate();
            }
        } else {
            ui.view.setNeedsDisplay(true);
        }
    });
}

fn island_w(s: &State) -> f64 {
    (s.notch.width + 2.0 * WING).max(MIN_W)
}

fn target_size(s: &State) -> (f64, f64) {
    if !s.visible {
        return (s.notch.width, s.notch.height);
    }
    let w = island_w(s);
    let bar = if s.mode == Mode::Download { PROGRESS_H } else { 0.0 };
    let h = if s.line.is_some() { s.notch.height + ROW_H + bar + BOTTOM_PAD } else { s.notch.height };
    (w, h)
}

fn draw(s: &State, bounds: NSRect) {
    let (w, h) = (s.w.x.max(0.0), s.h.x.max(0.0));
    if w < 1.0 {
        return;
    }
    let top = bounds.size.height;
    let cx = bounds.size.width / 2.0;
    let (l, r, b) = (cx - w / 2.0, cx + w / 2.0, top - h);
    let island = island_path(l, r, top, b, RADIUS.min(h / 2.0).min(w / 2.0));

    // Soft shadow, only visible over light content.
    NSGraphicsContext::saveGraphicsState_class();
    let shadow = NSShadow::new();
    shadow.setShadowColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.45)));
    shadow.setShadowBlurRadius(18.0);
    shadow.setShadowOffset(NSSize::new(0.0, -5.0));
    shadow.set();
    NSColor::blackColor().setFill();
    island.fill();
    NSGraphicsContext::restoreGraphicsState_class();

    let Some(ctx) = NSGraphicsContext::currentContext() else { return };
    let cg = ctx.CGContext();
    NSGraphicsContext::saveGraphicsState_class();
    island.addClip();

    // Top row: fades in as the wings open.
    let full = island_w(s);
    let open = ((w - s.notch.width - 24.0) / (full - s.notch.width - 24.0)).clamp(0.0, 1.0);
    let row_cy = top - s.notch.height / 2.0;
    CGContext::set_alpha(Some(&cg), open);
    if !matches!(s.mode, Mode::Error | Mode::Hint) {
        draw_bars(s, cx - full / 2.0 + 18.0, row_cy);
        draw_time(s, cx + full / 2.0 - 16.0, row_cy);
    }

    // Transcript row: fades in as the island drops below the notch.
    if let Some((line, size)) = &s.line {
        let drop = ((h - s.notch.height - 8.0) / (ROW_H + BOTTOM_PAD - 8.0)).clamp(0.0, 1.0);
        CGContext::set_alpha(Some(&cg), drop);
        let avail = (w - 2.0 * ROW_PAD_X).max(0.0);
        let row = NSRect::new(
            NSPoint::new(cx - avail / 2.0, top - s.notch.height - ROW_H),
            NSSize::new(avail, ROW_H),
        );
        if s.mode == Mode::Download {
            draw_progress(s.shown_percent, row.origin.x, row.origin.y - PROGRESS_H / 2.0 - 2.0, avail);
        }
        NSBezierPath::clipRect(row);
        unsafe { CGContext::begin_transparency_layer(Some(&cg), None) };
        let x = cx + s.text_x;
        let y = row.origin.y + (ROW_H - size.height) / 2.0 + 1.0;
        line.drawAtPoint(NSPoint::new(x, y.round()));
        // Text past the line's edges dissolves instead of being cut: older words on the left, and on the right
        // while new ones slide in.
        ctx.setCompositingOperation(NSCompositingOperation::DestinationOut);
        let hidden_left = row.origin.x - x;
        let hidden_right = x + size.width - (row.origin.x + avail);
        erase_edge(NSRect::new(row.origin, NSSize::new(FADE, ROW_H)), (hidden_left / 16.0).clamp(0.0, 1.0), 0.0);
        let right = NSPoint::new(row.origin.x + avail - FADE / 2.0, row.origin.y);
        erase_edge(NSRect::new(right, NSSize::new(FADE / 2.0, ROW_H)), (hidden_right / 8.0).clamp(0.0, 1.0), 180.0);
        CGContext::end_transparency_layer(Some(&cg));
    }
    NSGraphicsContext::restoreGraphicsState_class();
}

/// A thin rounded bar: track and fill, `y`: its centre.
fn draw_progress(frac: f64, x: f64, y: f64, width: f64) {
    const H: f64 = 4.0;
    let track = NSRect::new(NSPoint::new(x, y - H / 2.0), NSSize::new(width, H));
    NSColor::colorWithWhite_alpha(1.0, 0.14).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track, H / 2.0, H / 2.0).fill();
    let fill = NSRect::new(track.origin, NSSize::new((width * frac.clamp(0.0, 1.0)).max(H), H));
    NSColor::colorWithWhite_alpha(1.0, 0.85).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(fill, H / 2.0, H / 2.0).fill();
}

/// Erases `rect` with a gradient: `amount` at the edge the angle points away from, nothing at the other.
fn erase_edge(rect: NSRect, amount: f64, angle: f64) {
    if amount <= 0.0 {
        return;
    }
    NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &NSColor::colorWithWhite_alpha(0.0, amount),
        &NSColor::colorWithWhite_alpha(0.0, 0.0),
    )
    .expect("gradient")
    .drawInRect_angle(rect, angle);
}

/// Flat top flush with the screen edge (with outward ears), rounded bottom corners.
fn island_path(l: f64, r: f64, top: f64, b: f64, rad: f64) -> Retained<NSBezierPath> {
    let p = NSBezierPath::new();
    let e = EAR.min(top - b);
    let k = 0.55;
    p.moveToPoint(NSPoint::new(l - e, top));
    p.curveToPoint_controlPoint1_controlPoint2(
        NSPoint::new(l, top - e),
        NSPoint::new(l - e * (1.0 - k), top),
        NSPoint::new(l, top - e * k),
    );
    p.appendBezierPathWithArcFromPoint_toPoint_radius(NSPoint::new(l, b), NSPoint::new(r, b), rad);
    p.appendBezierPathWithArcFromPoint_toPoint_radius(NSPoint::new(r, b), NSPoint::new(r, top), rad);
    p.lineToPoint(NSPoint::new(r, top - e));
    p.curveToPoint_controlPoint1_controlPoint2(
        NSPoint::new(r + e, top),
        NSPoint::new(r, top - e * k),
        NSPoint::new(r + e * (1.0 - k), top),
    );
    p.closePath();
    p
}

fn draw_bars(s: &State, x0: f64, cy: f64) {
    const SHAPE: [f64; BAR_N] = [0.5, 0.8, 1.0, 0.8, 0.5];
    let color = match s.mode {
        Mode::Busy | Mode::Download => NSColor::colorWithWhite_alpha(1.0, 0.5),
        _ => NSColor::whiteColor(),
    };
    color.setFill();
    for (i, shape) in SHAPE.iter().enumerate() {
        let fi = i as f64;
        let h = if matches!(s.mode, Mode::Busy | Mode::Download) {
            // A wave running across: finishing.
            BAR_MIN + 6.0 * (s.t * 9.0 - fi * 0.9).sin().max(0.0)
        } else {
            let jitter = 0.72 + 0.28 * (s.t * (6.0 + fi * 1.7) + fi * 1.3).sin();
            BAR_MIN + (BAR_MAX - BAR_MIN) * (s.level * shape * jitter).clamp(0.0, 1.0)
        };
        let r = NSRect::new(NSPoint::new(x0 + fi * (BAR_W + BAR_GAP), cy - h / 2.0), NSSize::new(BAR_W, h));
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, BAR_W / 2.0, BAR_W / 2.0).fill();
    }
}

/// Elapsed time (or the download's percentage), right-aligned at `right`.
fn draw_time(s: &State, right: f64, cy: f64) {
    let secs = s.t as u64;
    let label = match s.mode {
        Mode::Download => format!("{:.0}%", s.percent * 100.0),
        _ => format!("{}:{:02}", secs / 60, secs % 60),
    };
    let font = NSFont::monospacedDigitSystemFontOfSize_weight(12.0, unsafe { NSFontWeightMedium });
    let text = attributed(&label, &font, &NSColor::colorWithWhite_alpha(1.0, 0.55));
    let size = text.size();
    text.drawAtPoint(NSPoint::new((right - size.width).round(), (cy - size.height / 2.0).round()));
}

/// One line: `stable` (bright) + `tail` (dim), the last KEEP_WORDS words.
fn layout(stable: &str, tail: &str) -> Option<(Retained<NSAttributedString>, NSSize)> {
    let words: Vec<(&str, bool)> = stable
        .split_whitespace()
        .map(|w| (w, false))
        .chain(tail.split_whitespace().map(|w| (w, true)))
        .collect();
    if words.is_empty() {
        return None;
    }
    let (mut a, mut b) = (String::new(), String::new());
    for &(w, is_tail) in &words[words.len().saturating_sub(KEEP_WORDS)..] {
        let space = !(a.is_empty() && b.is_empty());
        let buf = if is_tail { &mut b } else { &mut a };
        if space {
            buf.push(' ');
        }
        buf.push_str(w);
    }
    let line = NSMutableAttributedString::new();
    line.appendAttributedString(&styled(&a, &NSColor::whiteColor()));
    line.appendAttributedString(&styled(&b, &NSColor::colorWithWhite_alpha(1.0, 0.45)));
    let size = line.size();
    Some((Retained::into_super(line), size))
}

/// Grey, half transparent: prompts and hints, not content.
fn faint(text: &str) -> (Retained<NSAttributedString>, NSSize) {
    let line = styled(text, &NSColor::colorWithWhite_alpha(1.0, 0.38));
    let size = line.size();
    (line, size)
}

fn styled(text: &str, color: &NSColor) -> Retained<NSAttributedString> {
    attributed(text, &NSFont::systemFontOfSize_weight(FONT_SIZE, unsafe { NSFontWeightMedium }), color)
}

fn attributed(text: &str, font: &NSFont, color: &NSColor) -> Retained<NSAttributedString> {
    let attrs: Retained<NSDictionary<_, AnyObject>> = NSDictionary::from_slices(
        &[unsafe { NSFontAttributeName }, unsafe { NSForegroundColorAttributeName }],
        &[font as &AnyObject, color as &AnyObject],
    );
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs) }
}
