//! AppKit side of the agent (main thread): text observation loop, underline overlay, correction
//! card, menu-bar item and global hotkeys.
//!
//! ponytail: the focused field is polled every 300 ms instead of AXObserver callbacks. One AX read
//! per tick is negligible CPU; switch to AXObserver if idle CPU ever measures above ~0%.
use crate::{ax, CheckResult, Shared};
use block2::RcBlock;
use mypal_core::{text, Span};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ptr::NonNull;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::event::{CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType, CallbackResult, EventField};
use tokio::runtime::Handle;

/// One underlined mistake.
struct Mark {
    id: u64,
    sentence: String,
    span: Span,
    /// Absolute UTF-16 offset of the checked text when known (selection hotkey); otherwise the
    /// sentence is located in the field's current value on every tick.
    base: Option<usize>,
    /// Text rect in Cocoa screen coordinates, for drawing and hit-testing.
    rect: Option<NSRect>,
}

/// One drawn underline: mark id, x, y, width, Tab target, chip place (0: no chip).
type Line = (u64, i64, i64, i64, bool, usize);

struct Agent {
    mtm: MainThreadMarker,
    shared: Arc<Shared>,
    rt: Handle,
    handler: Retained<Handler>,
    /// One transparent overlay per screen: with "Displays have separate Spaces" (the macOS default)
    /// a window spanning two displays is shown on one of them only.
    overlays: Vec<Retained<NSWindow>>,
    card: Retained<NSPanel>,
    status_title: Retained<NSMenuItem>,
    pause_item: Retained<NSMenuItem>,
    _status_item: Retained<NSStatusItem>,
    _monitors: Vec<Retained<AnyObject>>,
    element: Option<ax::Element>,
    bundle: String,
    gen: u64,
    last_value: String,
    /// Apps already asked to switch their Accessibility tree on.
    woken: HashSet<i32>,
    last_change: Instant,
    checked: HashSet<String>,
    marks: Vec<Mark>,
    next_id: u64,
    /// What the overlay shows now: underlines (id, x, y, width, tab, chip place) and the badge.
    drawn: (Vec<Line>, Option<(usize, i64, i64)>),
    /// The one suggestion chip: the mark nearest the caret, its place in reading order and the
    /// count. Moving the caret (arrow keys, clicks) moves the chip; Tab takes it.
    chip: Option<(u64, usize, usize)>,
    /// The mark Tab would fix now: the one nearest the caret.
    tab_id: Option<u64>,
    /// Keyboard tap that turns Tab into "accept the nearest suggestion" (needs Accessibility).
    tap: Option<CGEventTap<'static>>,
    /// Suggestion chips (the myPal paw plus the suggested word) under each underline, screen coords.
    chips: Vec<(u64, NSRect)>,
    logo: Option<Retained<NSImage>>,
    card_mark: Option<u64>,
    rewrites: Vec<String>,
    asked_trust: bool,
    /// Card opened over the API stays until an API action closes it.
    pinned: bool,
    /// Consecutive ticks without a readable text field; a single AX timeout is not a focus change.
    misses: u32,
    /// Better-word pairs (`ignore_key`) dismissed this session; never stored (F1-AC12).
    dismissed_words: HashSet<String>,
    /// The pal badge (F1-AC13): count and rect in Cocoa screen coordinates; None when hidden.
    badge: Option<(usize, NSRect)>,
    /// The field's scroll view or page, which cuts its visible part (looked up once per field).
    clip: Option<ax::Element>,
    /// The card in list mode (badge click): the marks it lists, in order. Empty when not listing.
    card_list: Vec<u64>,
    /// The last settings read: the fallback while the settings are being written.
    last_settings: (bool, Vec<String>, u64),
}

thread_local! {
    static AGENT: RefCell<Option<Agent>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Agent) -> R) -> Option<R> {
    AGENT.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Handler has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MyPalHandler"]
    struct Handler;

    impl Handler {
        #[unsafe(method(accept:))]
        fn accept(&self, _sender: Option<&AnyObject>) {
            with(|a| a.accept());
        }
        #[unsafe(method(dismiss:))]
        fn dismiss(&self, _sender: Option<&AnyObject>) {
            with(|a| a.dismiss());
        }
        #[unsafe(method(improve:))]
        fn improve(&self, _sender: Option<&AnyObject>) {
            with(|a| a.improve());
        }
        #[unsafe(method(pick:))]
        fn pick(&self, sender: Option<&NSControl>) {
            let i = sender.map(|s| s.tag()).unwrap_or(-1);
            with(|a| a.pick(i));
        }
        #[unsafe(method(closeCard:))]
        fn close_card(&self, _sender: Option<&AnyObject>) {
            with(|a| a.hide_card());
        }
        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _sender: Option<&AnyObject>) {
            with(|a| a.toggle_pause());
        }
        #[unsafe(method(openApp:))]
        fn open_app(&self, _sender: Option<&AnyObject>) {
            open_app();
        }
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            // terminate exits without unwinding: stop the ChironDB we started first.
            with(|a| a.shared.stop_chirondb());
            let mtm = MainThreadMarker::new().unwrap();
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    }
);

impl Handler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// The desktop app if installed, else the same UI in the browser.
fn open_app() {
    let app = std::env::var("MYPAL_APP").unwrap_or_else(|_| "/Applications/myPal.app".into());
    let port = std::env::var("MYPAL_PORT").unwrap_or_else(|_| "7410".into());
    let target = if std::path::Path::new(&app).exists() { app } else { format!("http://127.0.0.1:{port}") };
    let _ = std::process::Command::new("/usr/bin/open").arg(target).spawn();
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// Height of the primary screen: AX uses a top-left origin on it, Cocoa a bottom-left one.
/// A session keyboard tap that sees only key-downs and acts on Tab alone: when a suggestion is
/// near the caret it is accepted and the Tab is swallowed; every other key passes untouched.
fn make_tap() -> Option<CGEventTap<'static>> {
    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        vec![CGEventType::KeyDown],
        |_proxy, _kind, ev| {
            const TAB: i64 = 48;
            let mods = CGEventFlags::CGEventFlagShift | CGEventFlags::CGEventFlagCommand | CGEventFlags::CGEventFlagAlternate | CGEventFlags::CGEventFlagControl;
            if ev.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE) != TAB || ev.get_flags().intersects(mods) {
                return CallbackResult::Keep;
            }
            if with(|a| a.tab_fix()).unwrap_or(false) { CallbackResult::Drop } else { CallbackResult::Keep }
        },
    )
    .ok()?;
    let source = tap.mach_port().create_runloop_source(0).ok()?;
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    tap.enable();
    Some(tap)
}

/// How far from the caret Tab still reaches a suggestion (UTF-16 units, about a line of text).
const TAB_REACH: isize = 120;

/// UTF-16 distance from the caret to a range (0 inside it).
fn distance(caret: isize, r: &ax::CFRange) -> isize {
    if caret < r.location { r.location - caret } else if caret > r.location + r.length { caret - r.location - r.length } else { 0 }
}

/// The myPal logo, drawn in each suggestion chip.
fn logo() -> Option<Retained<NSImage>> {
    let data = NSData::with_bytes(include_bytes!("../../../app/public/favicon.png"));
    let img = NSImage::initWithData(NSImage::alloc(), &data)?;
    img.setSize(NSSize::new(14.0, 14.0));
    Some(img)
}

// Overlay palette (F9-AC6): the light values of app/src/styles/tokens.css, in both system
// appearances. `overlay_colours_match_tokens` checks each against that file.
/// Chip fill: `--color-paper` (canvas).
const CANVAS: u32 = 0xFBEBDA;
/// Chip hairline: `--color-brown` (non-text only).
const BROWN: u32 = 0x92745B;
/// Chip word and badge count: `--color-ink` (dark brown; 11.2:1 on the canvas).
const INK: u32 = 0x3B2E24;
/// Pal badge fill: `--color-pop` (pink).
const PINK: u32 = 0xF8BED7;
/// Better-word underline: `--color-mauve-strong` (3.7:1 on the canvas).
const MAUVE_STRONG: u32 = 0x9A6A8C;

fn srgb(hex: u32) -> Retained<NSColor> {
    let c = |s: u32| ((hex >> s) & 0xff) as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(c(16), c(8), c(0), 1.0)
}

/// Suggestions (a clearer sentence, a better word) are not mistakes: they never enter memory.
fn remembered(category: &str) -> bool {
    !matches!(category, "clarity" | "word")
}

/// A better word the user dismissed is not offered again until the agent restarts (F1-AC12).
fn keep_word(dismissed: &HashSet<String>, s: &Span) -> bool {
    s.category != "word" || !dismissed.contains(&mypal_core::ignore_key(&s.original, &s.correction))
}

/// The suggestion chip's text: the fix, "tab" when Tab would take it, and its place in reading order.
fn chip_text(span: &Span, is_tab: bool, place: usize, total: usize) -> String {
    let mut word = match span.category.as_str() {
        "clarity" => {
            let preview: String = span.correction.chars().take(36).collect();
            let more = if span.correction.chars().count() > 36 { "…" } else { "" };
            format!("Clearer: {preview}{more}")
        }
        "word" => format!("Better: {}", span.correction),
        _ if span.correction.is_empty() => "delete".to_string(),
        _ => span.correction.clone(),
    };
    if is_tab {
        word.push_str("   tab");
    }
    if total > 1 {
        word.push_str(&format!("   {place}/{total}"));
    }
    word
}

/// Where the pal badge goes (F1-AC13), top-left coordinates: inside the top-right corner of the
/// field, kept within `bounds` (the screen, cut to the field's scroll view when it has one).
fn badge_rect(field: CGRect, bounds: CGRect, (w, h): (f64, f64)) -> CGRect {
    let inset = if field.size.width >= w + 8.0 && field.size.height >= h + 8.0 { 4.0 } else { 0.0 };
    let right = (field.origin.x + field.size.width).min(bounds.origin.x + bounds.size.width) - inset;
    let top = field.origin.y.max(bounds.origin.y) + inset;
    let x = (right - w).max(bounds.origin.x);
    let y = top.min(bounds.origin.y + bounds.size.height - h);
    CGRect::new(&CGPoint::new(x, y), &CGSize::new(w, h))
}

/// `read` of the value behind `lock`, kept in `last`; `last` itself while a writer holds the lock.
/// The main thread never waits for the lock.
/// How long the user must stop typing before an unfinished last sentence is checked.
const TAIL_IDLE: Duration = Duration::from_secs(2);

fn read_or_last<L, T: Clone>(lock: &tokio::sync::RwLock<L>, read: impl FnOnce(&L) -> T, last: &mut T) -> T {
    if let Ok(v) = lock.try_read() {
        *last = read(&v);
    }
    last.clone()
}

/// The menu-bar status, with the last failed check appended (a busy provider is no longer retried,
/// so the user needs to see why no underline came).
fn with_check_error(line: String, err: Option<&str>) -> String {
    match err {
        Some(e) => format!("{line} · Last check failed: {}", e.chars().take(60).collect::<String>()),
        None => line,
    }
}

/// A check result still applies: its sentence is still in the field (selection results carry their
/// own offset). A later result for an edited sentence would mark stale offsets.
fn current(value: &str, r: &CheckResult) -> bool {
    r.base.is_some() || value.contains(&r.sentence)
}

/// The badge for a field (AX top-left coordinates) cut to `clip`, in Cocoa coordinates (bottom-left
/// origin on the primary screen, `primary_h` high); None when the field is scrolled out of view.
fn badge_place(field: CGRect, clip: Option<CGRect>, screens: &[NSRect], primary_h: f64, count: usize) -> Option<NSRect> {
    // The same flip both ways: y' = primary height - y - height.
    let flip = |x: f64, y: f64, w: f64, h: f64| (x, primary_h - y - h, w, h);
    let screens: Vec<CGRect> = screens
        .iter()
        .map(|f| flip(f.origin.x, f.origin.y, f.size.width, f.size.height))
        .map(|(x, y, w, h)| CGRect::new(&CGPoint::new(x, y), &CGSize::new(w, h)))
        .collect();
    let screen = *screens.iter().find(|s| s.is_intersects(&field)).or(screens.first())?;
    let bounds = match clip {
        Some(c) => intersect(screen, c)?,
        None => screen,
    };
    if !field.is_intersects(&bounds) {
        return None;
    }
    let b = badge_rect(field, bounds, badge_size(count));
    let (x, y, w, h) = flip(b.origin.x, b.origin.y, b.size.width, b.size.height);
    Some(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)))
}

/// Forget checked sentences that are no longer in the field, so one deleted and typed again is
/// checked again. Text that was in the field when it gained focus stays checked while it is there.
fn forget_gone(checked: &mut HashSet<String>, value: &str) {
    checked.retain(|s| value.contains(s.as_str()));
}

/// The overlap of two rects, if they overlap.
fn intersect(a: CGRect, b: CGRect) -> Option<CGRect> {
    let (x, y) = (a.origin.x.max(b.origin.x), a.origin.y.max(b.origin.y));
    let (r, btm) = ((a.origin.x + a.size.width).min(b.origin.x + b.size.width), (a.origin.y + a.size.height).min(b.origin.y + b.size.height));
    (r > x && btm > y).then(|| CGRect::new(&CGPoint::new(x, y), &CGSize::new(r - x, btm - y)))
}

/// The badge pill: logo and count.
fn badge_size(count: usize) -> (f64, f64) {
    (34.0 + 8.0 * count.to_string().len() as f64, 20.0)
}

/// Marks still in the field's text, in reading order: the chip's place, the badge's count and the
/// card's list. Selection-hotkey marks have no place in the field.
fn reading_order(marks: &[Mark], value: &str) -> Vec<u64> {
    let mut order: Vec<(isize, u64)> =
        marks.iter().filter(|m| m.base.is_none()).filter_map(|m| Agent::range_of(m, value).map(|r| (r.location, m.id))).collect();
    order.sort();
    order.into_iter().map(|(_, id)| id).collect()
}

/// Chromium browsers by bundle id prefix (beta and dev channels included). See `ax::wake`.
const BROWSERS: [&str; 8] = [
    "com.google.Chrome", "com.brave.Browser", "com.microsoft.edgemac", "company.thebrowser.", "com.vivaldi.", "com.operasoftware.",
    "org.chromium.", "ai.perplexity.comet",
];

fn bundle_of(pid: i32) -> String {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|a| a.bundleIdentifier())
        .map(|b| b.to_string())
        .unwrap_or_default()
}

fn front_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier())
}

fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map(|s| s.frame().size.height).unwrap_or(0.0)
}

pub fn run(shared: Arc<Shared>, rt: Handle) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    // MYPAL_DOCK=1 shows a Dock icon (regular app); used to let screen-capture tools see the overlay.
    app.setActivationPolicy(if std::env::var("MYPAL_DOCK").is_ok_and(|v| v == "1") {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    });
    let handler = Handler::new(mtm);

    let overlays = make_overlays(mtm);

    // Card: a HUD panel that never takes focus from the app being typed in (F1-AC5).
    let card = {
        NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 120.0)),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::UtilityWindow
                | NSWindowStyleMask::HUDWindow
                | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    card.setTitle(&ns("myPal"));
    card.setFloatingPanel(true);
    card.setBecomesKeyOnlyIfNeeded(true);
    card.setHidesOnDeactivate(false);
    card.setLevel(NSStatusWindowLevel + 1);
    unsafe { card.setReleasedWhenClosed(false) };

    // Menu-bar item (F1-AC8, F8-AC2).
    let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
    if let Some(b) = status_item.button(mtm) {
        b.setTitle(&ns("✎"));
    }
    let menu = NSMenu::new(mtm);
    let item = |title: &str, action: Option<objc2::runtime::Sel>, key: &str| {
        let it = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &ns(title), action, &ns(key)) };
        unsafe { it.setTarget(Some(&handler)) };
        menu.addItem(&it);
        it
    };
    let status_title = item("Starting…", None, "");
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    let pause_item = item("Pause checking  (⌃⌥⌘P)", Some(sel!(togglePause:)), "");
    item("Open myPal", Some(sel!(openApp:)), "");
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    item("Quit myPal", Some(sel!(quit:)), "");
    status_item.setMenu(Some(&menu));

    // Global monitors: clicks on underlines, and hotkeys ⌃⌥⌘P (pause) / ⌃⌥⌘K (check selection).
    let mut monitors = vec![];
    let click = RcBlock::new(|_ev: NonNull<NSEvent>| {
        let p = NSEvent::mouseLocation();
        with(|a| a.on_click(p));
    });
    monitors.extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown, &click));
    let keys = RcBlock::new(|ev: NonNull<NSEvent>| {
        let ev = unsafe { ev.as_ref() };
        let want = NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Command;
        if !ev.modifierFlags().contains(want) {
            return;
        }
        match ev.charactersIgnoringModifiers().map(|c| c.to_string().to_lowercase()).as_deref() {
            Some("p") => {
                with(|a| a.toggle_pause());
            }
            Some("k") => {
                with(|a| a.check_selection());
            }
            _ => {}
        }
    });
    monitors.extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys));

    AGENT.with(|a| {
        *a.borrow_mut() = Some(Agent {
            mtm,
            shared,
            rt,
            handler,
            overlays,
            card,
            status_title,
            pause_item,
            _status_item: status_item,
            _monitors: monitors,
            element: None,
            bundle: String::new(),
            gen: 0,
            last_value: String::new(),
        woken: HashSet::new(),
            last_change: Instant::now(),
            checked: HashSet::new(),
            marks: vec![],
            next_id: 1,
            drawn: Default::default(),
            tab_id: None,
            chip: None,
            tap: make_tap(),
            chips: vec![],
            logo: logo(),
            card_mark: None,
            rewrites: vec![],
            asked_trust: false,
            pinned: false,
            misses: 0,
            dismissed_words: HashSet::new(),
            badge: None,
            clip: None,
            card_list: vec![],
            last_settings: (false, vec![], 800),
        })
    });

    let tick = RcBlock::new(|_t: NonNull<NSTimer>| {
        with(|a| a.tick());
    });
    let _timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.3, true, &tick) };
    app.run();
}

/// Transparent, click-through overlays above normal windows, one per screen.
fn make_overlays(mtm: MainThreadMarker) -> Vec<Retained<NSWindow>> {
    NSScreen::screens(mtm)
        .iter()
        .map(|screen| {
            let w = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    mtm.alloc(),
                    screen.frame(),
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            w.setOpaque(false);
            w.setBackgroundColor(Some(&NSColor::clearColor()));
            w.setIgnoresMouseEvents(true);
            w.setHasShadow(false);
            w.setLevel(NSStatusWindowLevel);
            w.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            unsafe { w.setReleasedWhenClosed(false) };
            w.setFrame_display(screen.frame(), false);
            w.orderFrontRegardless();
            w
        })
        .collect()
}

fn contains(r: NSRect, x: f64, y: f64) -> bool {
    x >= r.origin.x && x < r.origin.x + r.size.width && y >= r.origin.y && y < r.origin.y + r.size.height
}

fn utf16_slice(s: &str, start: usize, len: usize) -> Option<String> {
    let u: Vec<u16> = s.encode_utf16().collect();
    u.get(start..start.checked_add(len)?).map(String::from_utf16_lossy)
}

impl Agent {
    /// Paused, denylist, debounce. While a writer holds the settings, the last ones read.
    fn settings(&mut self) -> (bool, Vec<String>, u64) {
        read_or_last(&self.shared.pal, |p| (p.cfg.paused, p.cfg.denylist.clone(), p.cfg.debounce_ms), &mut self.last_settings)
    }

    fn tab_accepts(&self) -> bool {
        self.shared.pal.try_read().map(|p| p.cfg.tab_accepts).unwrap_or(true)
    }

    /// The mark nearest the caret within `reach` UTF-16 units (Tab: about a line of text).
    fn nearest(&self, value: &str, caret: Option<ax::CFRange>, reach: isize) -> Option<u64> {
        let c = caret.filter(|c| c.length == 0)?.location;
        self.marks
            .iter()
            .filter(|m| m.base.is_none())
            // A whole-sentence suggestion covers the caret's sentence (distance 0 or 1), so it wins
            // there: the rewrite already carries the word fixes.
            .filter_map(|m| Self::range_of(m, value).map(|r| (m.id, distance(c, &r))))
            .filter(|&(_, d)| d <= reach)
            .min_by_key(|&(_, d)| d)
            .map(|(id, _)| id)
    }

    /// Tab: accept the suggestion nearest the caret in the field being watched. False lets the Tab through.
    fn tab_fix(&mut self) -> bool {
        if !self.tab_accepts() {
            return false;
        }
        let Some(el) = self.element.clone() else { return false };
        // The Tab must be for the watched field, not for an app the user has just switched to.
        if ax::Element::focused(front_pid()).as_ref() != Some(&el) {
            if std::env::var("MYPAL_DEBUG").is_ok() {
                eprintln!("tab: focus is not the watched field");
            }
            return false;
        }
        let value = el.text();
        let target = self.nearest(&value, el.caret(&value), TAB_REACH);
        if std::env::var("MYPAL_DEBUG").is_ok() {
            eprintln!("tab: caret {:?}, target {target:?}", el.caret(&value).map(|r| (r.location, r.length)));
        }
        let Some(id) = target else { return false };
        self.card_mark = Some(id);
        self.accept();
        true
    }

    fn tick(&mut self) {
        // Results and status from async tasks.
        let (results, rewrites, status, actions) = {
            let mut u = self.shared.ui.lock().unwrap();
            let status = with_check_error(u.status_line.clone(), u.check_error.as_deref());
            (std::mem::take(&mut u.results), u.rewrites.take(), status, std::mem::take(&mut u.actions))
        };
        let (paused, denylist, debounce) = self.settings();
        let trusted = ax::trusted(false);
        let line = if !trusted { "Grant Accessibility access in System Settings".to_string() } else { status };
        self.status_title.setTitle(&ns(&line));
        self.pause_item.setTitle(&ns(if paused { "Resume checking  (⌃⌥⌘P)" } else { "Pause checking  (⌃⌥⌘P)" }));
        for r in results {
            self.add_marks(r);
        }
        for (action, i) in actions {
            match action.as_str() {
                "open" => {
                    if let Some(id) = self.marks.get(i).map(|m| m.id) {
                        self.pinned = true;
                        self.card_mark = Some(id);
                        self.rewrites.clear();
                        self.show_card();
                    }
                }
                "accept" => self.accept(),
                "tab" => {
                    self.tab_fix();
                }
                "dismiss" => self.dismiss(),
                "improve" => self.improve(),
                "pick" => self.pick(i as isize),
                "badge" => {
                    self.show_list();
                    self.pinned = !self.card_list.is_empty();
                }
                _ => self.hide_card(),
            }
        }
        if let Some((id, rw)) = rewrites {
            if self.card_mark == Some(id) {
                self.rewrites = rw;
                self.show_card();
            }
        }
        if !trusted && !self.asked_trust {
            self.asked_trust = true;
            ax::trusted(true); // system prompt, once per run (F7-AC5)
        }
        if paused || !trusted {
            self.leave_element();
            self.shared.ui.lock().unwrap().agent = serde_json::json!({"trusted": trusted, "paused": paused, "watching": false});
            return;
        }
        if let Some(pid) = ax::watch_pid().or_else(front_pid) {
            if self.woken.insert(pid) {
                let id = bundle_of(pid);
                ax::wake(pid, BROWSERS.iter().any(|b| id.starts_with(b)));
            }
        }
        let Some(el) = ax::Element::focused(front_pid()).filter(|e| e.is_text_input()) else {
            self.misses += 1;
            if self.misses >= 3 && self.card_mark.is_none() {
                self.leave_element();
            }
            return;
        };
        self.misses = 0;
        if el.pid() == std::process::id() as i32 {
            return;
        }
        let bundle = bundle_of(el.pid());
        if denylist.contains(&bundle) {
            self.leave_element();
            return;
        }
        let value = el.text();
        if self.element.as_ref() != Some(&el) {
            self.leave_element();
            // Text already in the field is not sent: only what the user writes now (privacy rules).
            self.checked = text::sentences(&value).into_iter().map(|(_, s)| s.to_string()).collect();
            self.element = Some(el.clone());
            self.clip = el.clip();
            self.bundle = bundle;
            self.gen += 1;
            self.last_value = value.clone();
        }
        if value != self.last_value {
            self.last_value = value.clone();
            self.last_change = Instant::now();
            forget_gone(&mut self.checked, &value);
        }
        self.locate_marks(&el, &value);
        if self.tap.is_none() {
            self.tap = make_tap(); // granted Accessibility after start
        }
        if let Some(t) = &self.tap {
            t.enable(); // macOS disables a tap that once ran slow; switching it back on is cheap
        }
        let caret = el.caret(&value);
        self.tab_id = if self.tab_accepts() { self.nearest(&value, caret, TAB_REACH) } else { None };
        // One chip only, on the mark nearest the caret, numbered in reading order.
        let order = reading_order(&self.marks, &value);
        self.chip = self
            .nearest(&value, caret, isize::MAX)
            .map(|id| (id, order.iter().position(|&i| i == id).map_or(1, |p| p + 1), order.len()));
        self.badge = if order.is_empty() { None } else { self.badge_at(&el, order.len()) };
        // An open list follows the marks: one accepted, typed over or newly found.
        if !self.card_list.is_empty() && self.card_list != order {
            self.show_list();
        }
        let idle = self.last_change.elapsed() >= Duration::from_millis(debounce);
        if idle && self.shared.inflight.load(Ordering::SeqCst) == 0 {
            // Finished sentences after the debounce; an unfinished one (no final punctuation, as in a
            // chat box) only after a longer pause, so half-typed text is not sent.
            let tail = self.last_change.elapsed() >= TAIL_IDLE.max(Duration::from_millis(debounce));
            let fresh: Vec<String> = text::finished_sentences(&value, tail)
                .into_iter()
                .map(str::to_string)
                .filter(|s| s.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !self.checked.contains(s))
                .collect();
            for s in fresh {
                self.checked.insert(s.clone());
                self.spawn_check(s, None);
            }
        }
        self.draw();
        self.publish(true);
    }

    fn publish(&self, watching: bool) {
        let marks: Vec<serde_json::Value> = self
            .marks
            .iter()
            .map(|m| serde_json::json!({
                "original": m.span.original, "correction": m.span.correction, "category": m.span.category,
                "tab": self.tab_id == Some(m.id),
                "sentence": m.sentence,
                "rect": m.rect.map(|r| [r.origin.x, r.origin.y, r.size.width, r.size.height]),
                "chip": self.chips.iter().find(|(id, _)| *id == m.id).map(|(_, r)| [r.origin.x, r.origin.y, r.size.width, r.size.height]),
            }))
            .collect();
        self.shared.ui.lock().unwrap().agent = serde_json::json!({
            "trusted": true, "watching": watching, "app": self.bundle,
            "checked_sentences": self.checked.len(), "marks": marks,
            "card_open": self.card_mark.is_some() || !self.card_list.is_empty(), "rewrites": self.rewrites,
            "badge": self.badge.map(|(count, r)| serde_json::json!({"count": count, "rect": [r.origin.x, r.origin.y, r.size.width, r.size.height]})),
            "card_list": self.card_list.iter().filter_map(|id| self.marks.iter().find(|m| m.id == *id)).map(|m| chip_text(&m.span, false, 0, 1)).collect::<Vec<_>>(),
        });
    }

    fn spawn_check(&self, sentence: String, base: Option<usize>) {
        let shared = self.shared.clone();
        let gen = self.gen;
        shared.inflight.fetch_add(1, Ordering::SeqCst);
        self.rt.spawn(async move {
            let (suggest, words) = {
                let p = shared.pal.read().await;
                (p.cfg.suggest_sentences, p.cfg.suggest_words)
            };
            // One request per sentence: mistakes, better words and a clearer sentence come in one
            // reply. The selection hotkey (`base`) needs only the mistakes.
            let res = if base.is_some() {
                shared.pal.read().await.check(&sentence).await.map(|mistakes| mypal_core::writing::Review { mistakes, more: vec![] })
            } else {
                shared.pal.read().await.review(&sentence, words, suggest).await
            };
            if std::env::var("MYPAL_DEBUG").is_ok() {
                eprintln!("check {sentence:?} (gen {gen}): {:?}", res.as_ref().map(|r| r.mistakes.iter().chain(&r.more).map(|s| &s.original).collect::<Vec<_>>()));
            }
            shared.ui.lock().unwrap().check_error = res.as_ref().err().map(|e| format!("{e:#}"));
            let r = res.unwrap_or_default();
            // Mistakes show at once; suggestions follow as a second result (a sentence edited
            // meanwhile drops them, see `add_marks`).
            shared.ui.lock().unwrap().results.push(CheckResult { gen, sentence: sentence.clone(), spans: r.mistakes, base });
            shared.inflight.fetch_sub(1, Ordering::SeqCst);
            if !r.more.is_empty() {
                // shortcut: a sentence fixed before this arrives gets no suggestions (it is not re-checked).
                shared.ui.lock().unwrap().results.push(CheckResult { gen, sentence, spans: r.more, base });
            }
        });
    }

    fn record(&self, span: &Span, outcome: &str) {
        if !remembered(&span.category) {
            return;
        }
        let shared = self.shared.clone();
        let (span, app, outcome) = (span.clone(), self.bundle.clone(), outcome.to_string());
        self.rt.spawn(async move {
            let _ = shared.pal.read().await.record_or_queue(&span, &app, &outcome).await;
        });
    }

    fn add_marks(&mut self, r: CheckResult) {
        if r.gen != self.gen {
            if std::env::var("MYPAL_DEBUG").is_ok() {
                eprintln!("stale result for {:?} (gen {} != {})", r.sentence, r.gen, self.gen);
            }
            return;
        }
        // Suggestions for a sentence edited meanwhile are dropped. Mistakes still go through
        // locate_marks, which remembers one the user already fixed exactly as suggested (F1-AC6).
        if r.spans.iter().all(|s| !remembered(&s.category)) && !current(&self.last_value, &r) {
            return;
        }
        for span in r.spans.into_iter().filter(|s| keep_word(&self.dismissed_words, s)) {
            let id = self.next_id;
            self.next_id += 1;
            self.marks.push(Mark { id, sentence: r.sentence.clone(), span, base: r.base, rect: None });
        }
        // Selection hotkey: no underline to click, open the card right away (F1-AC7).
        if let Some(m) = self.marks.iter().rev().find(|m| m.base.is_some()) {
            if self.card_mark.is_none() {
                self.card_mark = Some(m.id);
                self.rewrites.clear();
                self.show_card();
            }
        }
    }

    /// Absolute UTF-16 range of a mark in `value`, or None when its text changed (F1-AC4).
    fn range_of(m: &Mark, value: &str) -> Option<ax::CFRange> {
        let start = match m.base {
            Some(b) => b.checked_add(m.span.offset)?,
            None => text::utf16_at(value, value.find(&m.sentence)?).checked_add(m.span.offset)?,
        };
        (utf16_slice(value, start, m.span.length)? == m.span.original)
            .then_some(ax::CFRange { location: start as isize, length: m.span.length as isize })
    }

    fn locate_marks(&mut self, el: &ax::Element, value: &str) {
        let h = primary_height(self.mtm);
        let mut gone = vec![];
        // Looked up at most once a tick, and only when the field itself gives no position.
        let mut parts: Option<Vec<ax::Part>> = None;
        let frame = if self.marks.is_empty() { None } else { el.frame() };
        for m in &mut self.marks {
            match Self::range_of(m, value) {
                Some(r) => {
                    m.rect = if m.base.is_some() {
                        None
                    } else {
                        let b = el.bounds(r).or_else(|| {
                            let b = ax::bounds_in(parts.get_or_insert_with(|| el.parts(value)), r)?;
                            frame.map_or(true, |f| f.is_intersects(&b)).then_some(b) // scrolled out of view: no line
                        });
                        b.map(|b| {
                            NSRect::new(NSPoint::new(b.origin.x, h - b.origin.y - b.size.height), NSSize::new(b.size.width, b.size.height))
                        })
                    }
                }
                None => gone.push(m.id),
            }
        }
        // Text under a mark changed. Only when the user typed exactly the suggested fix is it a real
        // mistake they fixed themselves (remembered as shown); any other edit drops the mark quietly,
        // so a false alarm the user just typed over never enters memory.
        for id in gone {
            if let Some(i) = self.marks.iter().position(|m| m.id == id) {
                let m = self.marks.remove(i);
                if value.contains(&mypal_core::fix_one(&m.sentence, &m.span)) {
                    self.record(&m.span, "shown");
                }
                if self.card_mark == Some(id) {
                    self.hide_card();
                }
            }
        }
    }

    fn leave_element(&mut self) {
        let left = self.element.is_some();
        if std::env::var("MYPAL_DEBUG").is_ok() && left {
            eprintln!("leave element");
        }
        // Marks left unanswered are not remembered: ignoring an underline is not confirming a mistake.
        self.marks.clear();
        self.element = None;
        self.clip = None;
        self.badge = None;
        self.hide_card();
        self.draw();
        // GET /api/agent must not keep the last field's marks and badge (callers return early);
        // once per leave, not on every tick without a field.
        if left {
            self.publish(false);
        }
    }

    fn draw(&mut self) {
        let chip = self.chip;
        let lines: Vec<Line> = self
            .marks
            .iter()
            .filter_map(|m| {
                let place = chip.filter(|c| c.0 == m.id).map_or(0, |c| c.1);
                m.rect.map(|r| (m.id, r.origin.x as i64, r.origin.y as i64, r.size.width as i64, self.tab_id == Some(m.id), place))
            })
            .collect();
        // Screens plugged in, removed or rearranged: rebuild the overlays and draw again.
        let screens: Vec<NSRect> = NSScreen::screens(self.mtm).iter().map(|s| s.frame()).collect();
        let current: Vec<NSRect> = self.overlays.iter().map(|w| w.frame()).collect();
        if screens != current {
            for w in &self.overlays {
                w.orderOut(None);
            }
            self.overlays = make_overlays(self.mtm);
            self.drawn = Default::default();
        }
        let badge = self.badge.map(|(n, r)| (n, r.origin.x as i64, r.origin.y as i64));
        if (&lines, badge) == (&self.drawn.0, self.drawn.1) {
            return;
        }
        for w in &self.overlays {
            if let Some(v) = w.contentView() {
                v.setSubviews(&NSArray::new());
            }
        }
        let red = NSColor::systemRedColor().colorWithAlphaComponent(0.85);
        let blue = NSColor::systemBlueColor().colorWithAlphaComponent(0.85);
        let mauve = srgb(MAUVE_STRONG);
        // Chip: canvas pill, brown hairline, dark brown word (F9-AC6).
        let (canvas, brown, ink) = (srgb(CANVAS), srgb(BROWN), srgb(INK));
        let pink = srgb(PINK);
        self.chips.clear();
        // The pal badge: logo and count at the field's top-right corner (F1-AC13).
        if let Some((count, r)) = self.badge {
            if let Some(ov) = self.overlays.iter().find(|o| contains(o.frame(), r.origin.x, r.origin.y)).or(self.overlays.first()) {
                let win = ov.frame().origin;
                if let Some(view) = ov.contentView() {
                    let (pad, icon) = (6.0, 14.0);
                    let pill = NSBox::initWithFrame(self.mtm.alloc(), NSRect::new(NSPoint::new(r.origin.x - win.x, r.origin.y - win.y), r.size));
                    pill.setBoxType(NSBoxType::Custom);
                    pill.setTitlePosition(NSTitlePosition::NoTitle);
                    pill.setCornerRadius(r.size.height / 2.0);
                    pill.setBorderWidth(0.0);
                    pill.setFillColor(&pink);
                    view.addSubview(&pill);
                    if let Some(logo) = &self.logo {
                        let iv = NSImageView::imageViewWithImage(logo, self.mtm);
                        iv.setFrame(NSRect::new(NSPoint::new(r.origin.x + pad - win.x, r.origin.y + (r.size.height - icon) / 2.0 - win.y), NSSize::new(icon, icon)));
                        view.addSubview(&iv);
                    }
                    let label = NSTextField::labelWithString(&ns(&count.to_string()), self.mtm);
                    label.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
                    label.setTextColor(Some(&ink));
                    let ls = label.fittingSize();
                    let lx = r.origin.x + pad + icon + (r.size.width - pad - icon - ls.width) / 2.0;
                    label.setFrame(NSRect::new(NSPoint::new(lx - win.x, r.origin.y + (r.size.height - ls.height) / 2.0 - win.y), ls));
                    view.addSubview(&label);
                }
            }
        }
        for &(id, x, y, w, is_tab, place) in &lines {
            // A clearer sentence covers the words inside it: its line sits 3 px lower so their red
            // and mauve lines stay visible above it.
            let (color, drop) = match self.marks.iter().find(|m| m.id == id).map(|m| m.span.category.as_str()) {
                Some("clarity") => (&blue, 3.0),
                Some("word") => (&mauve, 0.0),
                _ => (&red, 0.0),
            };
            // The overlay of the screen this mark is on.
            let Some(ov) = self.overlays.iter().find(|o| contains(o.frame(), x as f64, y as f64)).or(self.overlays.first()) else { continue };
            let win = ov.frame().origin;
            let Some(view) = ov.contentView() else { continue };
            let frame = NSRect::new(NSPoint::new(x as f64 - win.x, y as f64 - win.y - 1.0 - drop), NSSize::new(w as f64, 2.0));
            let line = NSBox::initWithFrame(self.mtm.alloc(), frame);
            line.setBoxType(NSBoxType::Custom);
            line.setTitlePosition(NSTitlePosition::NoTitle);
            line.setBorderWidth(0.0);
            line.setFillColor(color);
            view.addSubview(&line);

            // The paw: one chip, under the mark nearest the caret; a click on it accepts.
            if place == 0 {
                continue;
            }
            let Some(m) = self.marks.iter().find(|m| m.id == id) else { continue };
            let word = chip_text(&m.span, is_tab, place, chip.map_or(1, |c| c.2));
            let label = NSTextField::labelWithString(&ns(&word), self.mtm);
            label.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
            label.setTextColor(Some(&ink));
            let ls = label.fittingSize();
            let (pad, icon, gap, h) = (6.0, 14.0, 4.0, 20.0);
            let cw = pad + icon + gap + ls.width + pad;
            let (cx, cy) = (x as f64, y as f64 - 4.0 - h);
            let pill = NSBox::initWithFrame(self.mtm.alloc(), NSRect::new(NSPoint::new(cx - win.x, cy - win.y), NSSize::new(cw, h)));
            pill.setBoxType(NSBoxType::Custom);
            pill.setTitlePosition(NSTitlePosition::NoTitle);
            pill.setCornerRadius(h / 2.0);
            pill.setBorderWidth(1.0);
            pill.setBorderColor(&brown);
            pill.setFillColor(&canvas);
            view.addSubview(&pill);
            if let Some(logo) = &self.logo {
                let iv = NSImageView::imageViewWithImage(logo, self.mtm);
                iv.setFrame(NSRect::new(NSPoint::new(cx + pad - win.x, cy + (h - icon) / 2.0 - win.y), NSSize::new(icon, icon)));
                view.addSubview(&iv);
            }
            label.setFrame(NSRect::new(NSPoint::new(cx + pad + icon + gap - win.x, cy + (h - ls.height) / 2.0 - win.y), ls));
            view.addSubview(&label);
            self.chips.push((id, NSRect::new(NSPoint::new(cx, cy), NSSize::new(cw, h))));
        }
        self.drawn = (lines, badge);
    }

    fn on_click(&mut self, p: NSPoint) {
        if std::env::var("MYPAL_DEBUG").is_ok() {
            eprintln!("click at {:?}", (p.x, p.y));
        }
        // A click on a suggestion chip takes the suggestion at once.
        let inside = |r: &NSRect| p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y && p.y <= r.origin.y + r.size.height;
        // The badge lists every suggestion in the card; the click itself still reaches the field.
        if self.badge.is_some_and(|(_, r)| inside(&r)) {
            self.show_list();
            return;
        }
        if let Some(&(id, _)) = self.chips.iter().find(|(_, r)| inside(r)) {
            self.card_mark = Some(id);
            self.accept();
            return;
        }
        let hit = self.marks.iter().find(|m| {
            m.rect.is_some_and(|r| {
                p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y - 3.0 && p.y <= r.origin.y + r.size.height
            })
        });
        match hit.map(|m| m.id) {
            Some(id) => {
                self.card_mark = Some(id);
                self.rewrites.clear();
                self.show_card();
            }
            None if self.pinned => {}
            None => self.hide_card(),
        }
    }

    fn card_target(&self) -> Option<&Mark> {
        self.card_mark.and_then(|id| self.marks.iter().find(|m| m.id == id))
    }

    fn show_card(&mut self) {
        let Some(m) = self.card_target() else { return self.hide_card() };
        let mtm = self.mtm;
        let label = |s: &str, bold: bool| {
            let l = NSTextField::wrappingLabelWithString(&ns(s), mtm);
            l.setPreferredMaxLayoutWidth(300.0);
            if bold {
                l.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
            }
            Retained::into_super(Retained::into_super(l))
        };
        let mut rows: Vec<Retained<NSView>> = vec![];
        let mut buttons: Vec<Retained<NSView>> = vec![];
        if self.rewrites.is_empty() && m.span.category == "clarity" {
            rows.push(label("A clearer sentence", true));
            rows.push(label(&m.span.correction, false));
            if !m.span.explanation.is_empty() {
                rows.push(label(&m.span.explanation, false));
            }
            buttons.push(self.button("Use it  (tab)", sel!(accept:), 0));
            buttons.push(self.button("Keep mine", sel!(dismiss:), 0));
        } else if self.rewrites.is_empty() && m.span.category == "word" {
            rows.push(label("A stronger word", true));
            rows.push(label(&format!("{}  →  {}", m.span.original, m.span.correction), false));
            if !m.span.explanation.is_empty() {
                rows.push(label(&m.span.explanation, false));
            }
            buttons.push(self.button("Use it  (tab)", sel!(accept:), 0));
            buttons.push(self.button("Keep mine", sel!(dismiss:), 0));
        } else if self.rewrites.is_empty() {
            rows.push(label(&format!("{}  →  {}", m.span.original, m.span.correction), true));
            if !m.span.explanation.is_empty() {
                rows.push(label(&m.span.explanation, false));
            }
            rows.push(label(&format!("{} · {}", m.span.category.replace('_', " "), m.span.language), false));
            buttons.push(self.button("Accept  (tab)", sel!(accept:), 0));
            buttons.push(self.button("Dismiss", sel!(dismiss:), 0));
            if m.base.is_none() {
                buttons.push(self.button("Improve…", sel!(improve:), 0));
            }
        } else {
            rows.push(label("Rewrite the sentence:", true));
            for (i, r) in self.rewrites.iter().enumerate() {
                buttons.push(self.button(r, sel!(pick:), i as isize));
            }
            buttons.push(self.button("Cancel", sel!(closeCard:), 0));
        }
        let anchor = match m.rect {
            Some(r) => NSPoint::new(r.origin.x, r.origin.y - 6.0),
            None => {
                let p = NSEvent::mouseLocation();
                NSPoint::new(p.x, p.y - 12.0)
            }
        };
        self.card_list.clear();
        self.present(rows, buttons, !self.rewrites.is_empty(), anchor);
    }

    /// Lay out the card (text rows, then a row or column of buttons) and show it at `anchor` (its
    /// top-left corner), without taking focus.
    fn present(&self, mut rows: Vec<Retained<NSView>>, buttons: Vec<Retained<NSView>>, column: bool, anchor: NSPoint) {
        let mtm = self.mtm;
        let brow = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(&buttons), mtm);
        brow.setOrientation(if column { NSUserInterfaceLayoutOrientation::Vertical } else { NSUserInterfaceLayoutOrientation::Horizontal });
        brow.setAlignment(NSLayoutAttribute::Leading);
        rows.push(Retained::into_super(brow));
        let stack = NSStackView::stackViewWithViews(&NSArray::from_retained_slice(&rows), mtm);
        stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        stack.setAlignment(NSLayoutAttribute::Leading);
        stack.setSpacing(8.0);
        stack.setEdgeInsets(NSEdgeInsets { top: 12.0, left: 14.0, bottom: 12.0, right: 14.0 });
        let size = stack.fittingSize();
        self.card.setContentView(Some(&stack));
        self.card.setContentSize(size);
        self.card.setFrameTopLeftPoint(anchor);
        self.card.orderFrontRegardless();
    }

    /// The card in list mode (F1-AC13): every suggestion of the field in reading order, each a
    /// button with its chip text; picking one accepts it. Closes when none is left.
    fn show_list(&mut self) {
        let (Some(el), Some((_, badge))) = (self.element.clone(), self.badge) else { return self.hide_card() };
        let order = reading_order(&self.marks, &el.text());
        if order.is_empty() {
            return self.hide_card();
        }
        let mtm = self.mtm;
        let title = NSTextField::labelWithString(&ns(&format!("myPal  ·  {} suggestion{}", order.len(), if order.len() == 1 { "" } else { "s" })), mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        let mut buttons: Vec<Retained<NSView>> = order
            .iter()
            .enumerate()
            .filter_map(|(i, id)| self.marks.iter().find(|m| m.id == *id).map(|m| self.button(&chip_text(&m.span, false, 0, 1), sel!(pick:), i as isize)))
            .collect();
        buttons.push(self.button("Close", sel!(closeCard:), 0));
        self.card_mark = None;
        self.rewrites.clear();
        self.card_list = order;
        // Under the badge, right edges aligned, so the list stays next to the field.
        self.present(vec![Retained::into_super(Retained::into_super(title))], buttons, true, NSPoint::new(badge.origin.x, badge.origin.y - 6.0));
        let w = self.card.frame().size.width;
        self.card.setFrameTopLeftPoint(NSPoint::new(badge.origin.x + badge.size.width - w, badge.origin.y - 6.0));
    }

    /// Badge position for the focused field, in Cocoa screen coordinates.
    fn badge_at(&self, el: &ax::Element, count: usize) -> Option<(usize, NSRect)> {
        let field = el.rect().or_else(|| el.frame())?;
        let screens: Vec<NSRect> = NSScreen::screens(self.mtm).iter().map(|s| s.frame()).collect();
        badge_place(field, self.clip.as_ref().and_then(|c| c.rect()), &screens, primary_height(self.mtm), count).map(|r| (count, r))
    }

    /// A card button calling `action` on the handler, with `tag` (the list or rewrite index).
    fn button(&self, title: &str, action: objc2::runtime::Sel, tag: isize) -> Retained<NSView> {
        let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(title), Some(&self.handler), Some(action), self.mtm) };
        b.setTag(tag);
        Retained::into_super(Retained::into_super(b))
    }

    fn hide_card(&mut self) {
        self.pinned = false;
        self.card_mark = None;
        self.card_list.clear();
        self.rewrites.clear();
        self.card.orderOut(None);
    }

    fn take_card_mark(&mut self) -> Option<Mark> {
        let id = self.card_mark?;
        let i = self.marks.iter().position(|m| m.id == id)?;
        Some(self.marks.remove(i))
    }

    /// Replace exactly the mark's range in the source field (F1-AC6).
    fn accept(&mut self) {
        let Some(m) = self.take_card_mark() else { return self.hide_card() };
        if let Some(el) = self.element.clone() {
            let value = el.text();
            if let Some(r) = Self::range_of(&m, &value) {
                if el.replace(r, &m.span.correction) {
                    // Siblings in the same sentence now live in the corrected sentence.
                    let new_sentence = mypal_core::fix_one(&m.sentence, &m.span);
                    let delta = text::utf16_len(&m.span.correction) as isize - m.span.length as isize;
                    let (a, b) = (m.span.offset, m.span.offset + m.span.length);
                    // Marks inside the replaced range are gone with it (a whole-sentence rewrite
                    // covers the word fixes of that sentence); later ones move by the length change.
                    self.marks.retain(|o| !(o.sentence == m.sentence && o.base == m.base && o.span.offset < b && a < o.span.offset + o.span.length));
                    for o in self.marks.iter_mut().filter(|o| o.sentence == m.sentence && o.base == m.base) {
                        o.sentence = new_sentence.clone();
                        o.span.sentence = new_sentence.clone();
                        if o.span.offset >= b {
                            o.span.offset = o.span.offset.saturating_add_signed(delta);
                            o.span.at = o.span.at.saturating_add_signed(delta);
                        }
                    }
                    self.checked.insert(new_sentence);
                    self.last_value = el.text();
                    self.last_change = Instant::now();
                } else {
                    // App refused the edit (no settable range): put the fix on the clipboard.
                    let pb = NSPasteboard::generalPasteboard();
                    pb.clearContents();
                    pb.setString_forType(&ns(&m.span.correction), unsafe { NSPasteboardTypeString });
                }
            }
        }
        self.record(&m.span, "accepted");
        self.hide_card();
        self.draw();
    }

    fn dismiss(&mut self) {
        if let Some(m) = self.take_card_mark() {
            if m.span.category == "word" {
                // Not stored (F1-AC12), so remembered here for the session: the re-check of an
                // edited sentence must not offer the same pair again.
                self.dismissed_words.insert(mypal_core::ignore_key(&m.span.original, &m.span.correction));
            }
            self.record(&m.span, "dismissed");
        }
        self.hide_card();
        self.draw();
    }

    /// Rewrites for the mark's sentence (F4-AC1 from the card).
    fn improve(&mut self) {
        let Some(m) = self.card_target() else { return };
        let (id, sentence) = (m.id, m.sentence.clone());
        let shared = self.shared.clone();
        self.rt.spawn(async move {
            let rw = shared.pal.read().await.improve(&sentence, "neutral").await.unwrap_or_default();
            shared.ui.lock().unwrap().rewrites = Some((id, rw));
        });
    }

    /// Replace the whole sentence with the chosen rewrite (F4-AC3).
    fn pick(&mut self, i: isize) {
        if !self.card_list.is_empty() {
            // List mode: accept that suggestion exactly as Accept would, then list what is left.
            let Some(&id) = self.card_list.get(i as usize) else { return };
            let pinned = self.pinned;
            self.card_mark = Some(id);
            self.accept();
            self.show_list();
            self.pinned = pinned && !self.card_list.is_empty();
            return;
        }
        let Some(rw) = self.rewrites.get(i as usize).cloned() else { return };
        let Some(m) = self.take_card_mark() else { return };
        if let Some(el) = self.element.clone() {
            let value = el.text();
            if let Some(pos) = value.find(&m.sentence) {
                let r = ax::CFRange { location: text::utf16_at(&value, pos) as isize, length: text::utf16_len(&m.sentence) as isize };
                if el.replace(r, &rw) {
                    self.checked.insert(rw);
                    self.marks.retain(|o| o.sentence != m.sentence);
                    self.last_value = el.text();
                }
            }
        }
        self.record(&m.span, "accepted");
        self.hide_card();
        self.draw();
    }

    fn toggle_pause(&mut self) {
        let shared = self.shared.clone();
        self.rt.spawn(async move {
            let mut p = shared.pal.write().await;
            p.cfg.paused = !p.cfg.paused;
            let _ = p.cfg.save();
        });
    }

    /// ⌃⌥⌘K: check the selection in apps without text ranges (F1-AC7).
    fn check_selection(&mut self) {
        let Some(el) = ax::Element::focused(front_pid()) else { return };
        let Some(sel) = el.string("AXSelectedText").filter(|s| !s.trim().is_empty()) else { return };
        let base = el.selected_range().map(|r| r.location as usize).unwrap_or(0);
        if self.element.as_ref() != Some(&el) {
            self.leave_element();
            self.element = Some(el);
            self.gen += 1;
        }
        self.spawn_check(sel, Some(base));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(original: &str, correction: &str, category: &str) -> Span {
        Span {
            offset: 0,
            length: original.encode_utf16().count(),
            original: original.into(),
            correction: correction.into(),
            category: category.into(),
            explanation: String::new(),
            language: "en".into(),
            sentence: String::new(),
            at: 0,
        }
    }

    #[test]
    fn only_mistakes_are_remembered() {
        assert!(!remembered("word"));
        assert!(!remembered("clarity"));
        assert!(remembered("grammar"));
    }

    #[test]
    fn chip_texts() {
        assert_eq!(chip_text(&span("very big", "huge", "word"), true, 1, 2), "Better: huge   tab   1/2");
        assert_eq!(chip_text(&span("go", "goes", "grammar"), false, 1, 1), "goes");
        assert_eq!(chip_text(&span("the", "", "grammar"), true, 1, 1), "delete   tab");
        let long = "a".repeat(40);
        assert_eq!(chip_text(&span("x", &long, "clarity"), false, 2, 3), format!("Clearer: {}…   2/3", "a".repeat(36)));
    }

    #[test]
    fn dismissed_word_pair_stays_hidden() {
        let mut dismissed = HashSet::new();
        let w = span("very big", "huge", "word");
        assert!(keep_word(&dismissed, &w));
        dismissed.insert(mypal_core::ignore_key("Very big", "Huge"));
        assert!(!keep_word(&dismissed, &w));
        assert!(keep_word(&dismissed, &span("very big", "huge", "grammar")), "only better words are filtered here");
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect::new(&CGPoint::new(x, y), &CGSize::new(w, h))
    }
    const SCREEN: (f64, f64, f64, f64) = (0.0, 0.0, 1440.0, 900.0);
    fn screen() -> CGRect {
        rect(SCREEN.0, SCREEN.1, SCREEN.2, SCREEN.3)
    }
    fn inside(a: CGRect, b: CGRect) -> bool {
        a.origin.x >= b.origin.x && a.origin.y >= b.origin.y
            && a.origin.x + a.size.width <= b.origin.x + b.size.width
            && a.origin.y + a.size.height <= b.origin.y + b.size.height
    }

    #[test]
    fn badge_sits_inside_the_top_right_corner() {
        let b = badge_rect(rect(100.0, 100.0, 400.0, 200.0), screen(), (40.0, 20.0));
        assert_eq!((b.origin.x + b.size.width, b.origin.y), (496.0, 104.0));
        assert_eq!((b.size.width, b.size.height), (40.0, 20.0));
    }

    #[test]
    fn badge_on_a_narrow_field_keeps_its_right_edge() {
        let b = badge_rect(rect(100.0, 100.0, 30.0, 18.0), screen(), (40.0, 20.0));
        assert_eq!(b.origin.x + b.size.width, 130.0);
        assert!(inside(b, screen()));
    }

    #[test]
    fn badge_stays_on_screen_and_in_the_visible_part() {
        // Partly off the right of the screen.
        let b = badge_rect(rect(1300.0, 100.0, 400.0, 200.0), screen(), (40.0, 20.0));
        assert!(inside(b, screen()), "{b:?}");
        // Scrolled half above its scroll view (the bounds passed in): the badge stays in view.
        let view = rect(0.0, 200.0, 1440.0, 600.0);
        let b = badge_rect(rect(100.0, 100.0, 400.0, 300.0), view, (40.0, 20.0));
        assert!(inside(b, view) && b.origin.y == 204.0, "{b:?}");
        // The visible part is the screen cut to the scroll view; none when they do not meet.
        let v = intersect(screen(), rect(-100.0, 200.0, 600.0, 2000.0)).unwrap();
        assert_eq!((v.origin.x, v.origin.y, v.size.width, v.size.height), (0.0, 200.0, 500.0, 700.0));
        assert!(intersect(screen(), rect(2000.0, 0.0, 100.0, 100.0)).is_none());
        // At the bottom right corner of the screen.
        let b = badge_rect(rect(1420.0, 890.0, 400.0, 200.0), screen(), (40.0, 20.0));
        assert!(inside(b, screen()), "{b:?}");
    }

    #[test]
    fn count_is_every_mark_still_in_the_text_in_reading_order() {
        let sentence = "The new office is very big and really nice for all of us here.";
        let value = format!("Hi. {sentence}");
        let at = |mut s: Span, w: &str| {
            s.offset = text::utf16_at(sentence, sentence.find(w).unwrap());
            s
        };
        let mark = |id, mut s: Span| {
            s.sentence = sentence.into();
            Mark { id, sentence: sentence.into(), span: s, base: None, rect: None }
        };
        let mut clearer = span(sentence, "The office is huge and lovely.", "clarity");
        clearer.offset = 0;
        let marks = vec![
            mark(1, at(span("very big", "huge", "word"), "very big")),
            mark(2, at(span("new", "news", "grammar"), "new")),
            mark(3, clearer),
            mark(4, at(span("gone", "went", "grammar"), "nice")), // its text changed
        ];
        assert_eq!(reading_order(&marks, &value), [3, 2, 1]);
    }

    #[test]
    fn overlay_colours_match_tokens() {
        // The light `:root` block: the overlay looks the same in both system appearances (F9-AC6).
        let css = include_str!("../../../app/src/styles/tokens.css");
        let light = &css[..css.find("@media").unwrap_or(css.len())];
        let token = |name: &str| {
            let at = light.find(&format!("{name}:")).unwrap_or_else(|| panic!("{name} missing from tokens.css"));
            let hex = light[at..].split('#').nth(1).unwrap();
            u32::from_str_radix(&hex[..6], 16).unwrap()
        };
        for (name, value) in [
            ("--color-paper", CANVAS),
            ("--color-brown", BROWN),
            ("--color-ink", INK),
            ("--color-pop", PINK),
            ("--color-mauve-strong", MAUVE_STRONG),
        ] {
            assert_eq!(token(name), value, "{name}: overlay #{value:06X}, tokens.css #{:06X}", token(name));
        }
    }

    #[test]
    fn badge_lands_on_the_right_screen_in_cocoa_coordinates() {
        let ns = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        // Primary 1440x900; a second display above and to the left (Cocoa origin -1920, 900).
        let screens = [ns(0.0, 0.0, 1440.0, 900.0), ns(-1920.0, 900.0, 1920.0, 1080.0)];
        let (w, h) = badge_size(2);
        let b = badge_place(rect(100.0, 100.0, 400.0, 200.0), None, &screens, 900.0, 2).unwrap();
        assert_eq!((b.origin.x, b.origin.y, b.size.width, b.size.height), (496.0 - w, 900.0 - 104.0 - h, w, h));
        // On the second display (top-left y -1080..0 there).
        let b = badge_place(rect(-1000.0, -800.0, 400.0, 200.0), None, &screens, 900.0, 2).unwrap();
        assert_eq!((b.origin.x, b.origin.y), (-604.0 - w, 900.0 + 796.0 - h));
        assert!(contains(screens[1], b.origin.x, b.origin.y) && contains(screens[1], b.origin.x + w - 1.0, b.origin.y + h - 1.0));
        // Scrolled out of its scroll view: no badge.
        assert!(badge_place(rect(100.0, 100.0, 400.0, 200.0), Some(rect(0.0, 400.0, 800.0, 300.0)), &screens, 900.0, 2).is_none());
    }

    #[test]
    fn a_failed_check_shows_in_the_menu_bar_status() {
        assert_eq!(with_check_error("Stack OK".into(), None), "Stack OK");
        let l = with_check_error("Stack OK".into(), Some("Google Gemini /chat/completions: HTTP 503 Service Unavailable: {long body}"));
        assert!(l.starts_with("Stack OK · Last check failed: Google Gemini"), "{l}");
        assert!(l.chars().count() < 120, "{l}");
    }

    #[test]
    fn a_result_for_a_sentence_no_longer_in_the_field_is_stale() {
        let r = |sentence: &str, base| CheckResult { gen: 1, sentence: sentence.into(), spans: vec![], base };
        assert!(current("Hi. She go home.", &r("She go home.", None)));
        assert!(!current("Hi. She goes home.", &r("She go home.", None)), "fixed in the meantime");
        assert!(current("", &r("She go home.", Some(4))), "selection hotkey: no sentence to find");
    }

    #[test]
    fn settings_fall_back_to_the_last_read() {
        let lock = tokio::sync::RwLock::new(5u64);
        let mut last = 1u64;
        assert_eq!(read_or_last(&lock, |v| *v, &mut last), 5);
        let held = lock.try_write().unwrap();
        assert_eq!(read_or_last(&lock, |v| *v, &mut last), 5, "busy lock: the last read, not a default");
        drop(held);
        *lock.try_write().unwrap() = 7;
        assert_eq!(read_or_last(&lock, |v| *v, &mut last), 7);
    }

    #[test]
    fn a_sentence_deleted_and_typed_again_is_checked_again() {
        let mut checked: HashSet<String> = ["She go home.".to_string(), "Hi there.".to_string()].into();
        forget_gone(&mut checked, "Hi there. She go");
        assert!(!checked.contains("She go home.") && checked.contains("Hi there."));
    }
}
