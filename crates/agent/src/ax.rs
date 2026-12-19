//! macOS Accessibility (AX) API: the focused text field, its value, ranges and screen bounds.
use core_foundation::array::CFArray;
use core_foundation::base::{CFEqual, CFGetTypeID, CFRelease, CFRetain, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{CGEvent, CGEventFlags};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use mypal_core::text;
use objc2_app_kit::NSRunningApplication;
use std::ffi::c_void;

type AXUIElementRef = *const c_void;
type AXValueRef = *const c_void;
const AX_VALUE_CGPOINT: u32 = 1;
const AX_VALUE_CGSIZE: u32 = 2;
const AX_VALUE_CGRECT: u32 = 3;
const AX_VALUE_CFRANGE: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(e: AXUIElementRef, attr: CFStringRef, out: *mut CFTypeRef) -> i32;
    fn AXUIElementSetAttributeValue(e: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(e: AXUIElementRef, attr: CFStringRef, param: CFTypeRef, out: *mut CFTypeRef) -> i32;
    fn AXTextMarkerRangeCopyStartMarker(range: CFTypeRef) -> CFTypeRef;
    fn AXTextMarkerRangeCreate(alloc: CFTypeRef, start: CFTypeRef, end: CFTypeRef) -> CFTypeRef;
    fn AXUIElementGetPid(e: AXUIElementRef, pid: *mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(e: AXUIElementRef, seconds: f32) -> i32;
    fn AXValueCreate(kind: u32, value: *const c_void) -> AXValueRef;
    fn AXValueGetValue(v: AXValueRef, kind: u32, out: *mut c_void) -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
}

/// Whether this process may use AX. `prompt` shows the system's grant dialog once.
pub fn trusted(prompt: bool) -> bool {
    let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
    let opts = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::from(prompt))]);
    unsafe { AXIsProcessTrustedWithOptions(opts.as_concrete_TypeRef() as *const c_void) }
}

/// Chromium keeps the Accessibility tree of its pages off until an assistive tool shows up: browsers
/// when asked for the app's role, Electron apps (Obsidian, Slack, VS Code) when this attribute is
/// set. Both are harmless in other apps.
/// Browsers also need `enhanced`, or they give no position for single words. Not set elsewhere: in
/// native apps it changes how windows animate.
pub fn wake(pid: i32, enhanced: bool) {
    let app = Element(unsafe { AXUIElementCreateApplication(pid) });
    unsafe {
        AXUIElementSetMessagingTimeout(app.0, 0.25);
        app.copy("AXRole");
        AXUIElementSetAttributeValue(app.0, cfstr("AXManualAccessibility").as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef());
        if enhanced {
            // Chromium answers "not implemented" and does it anyway.
            AXUIElementSetAttributeValue(app.0, cfstr("AXEnhancedUserInterface").as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef());
        }
    }
}

pub fn watch_pid() -> Option<i32> {
    std::env::var("MYPAL_WATCH_PID").ok()?.parse().ok()
}

/// An owned AX element.
pub struct Element(AXUIElementRef);

/// A run of text inside a rich-text field. See `Element::parts`.
pub struct Part {
    start: isize,
    len: isize,
    element: Element,
}

/// Where `piece` sits in `value` at or after byte `cursor`: UTF-16 start and length, next cursor.
fn next_part(value: &str, cursor: usize, piece: &str) -> Option<(isize, isize, usize)> {
    if piece.is_empty() {
        return None;
    }
    let at = cursor + value[cursor..].find(piece)?;
    let start = mypal_core::text::utf16_at(value, at) as isize;
    Some((start, piece.encode_utf16().count() as isize, at + piece.len()))
}

/// Where the caret goes when `range` is replaced by `new_len` units.
fn caret_after(c: CFRange, range: CFRange, new_len: isize) -> CFRange {
    let end = range.location + range.length;
    let location = if c.location >= end {
        c.location + new_len - range.length
    } else if c.location > range.location {
        range.location + new_len
    } else {
        c.location
    };
    CFRange { location, length: 0 }
}

/// The UTF-16 offset in `value` that has as many characters before it as `before`, not counting
/// line breaks in either.
fn skip_breaks(value: &str, before: &str) -> isize {
    let mut left = before.encode_utf16().filter(|&c| c != 10).count();
    let mut at = 0;
    for c in value.encode_utf16() {
        if c != 10 {
            if left == 0 {
                break;
            }
            left -= 1;
        }
        at += 1;
    }
    at
}

/// Terminals ignore `AXSelectedText`: the line belongs to the shell. Only Terminal.app is verified.
const TERMINALS: [&str; 1] = ["com.apple.Terminal"];
const LEFT: u16 = 123;
const RIGHT: u16 = 124;
const BACKSPACE: u16 = 51;

/// Keys that replace `range` with `text` in a terminal, as the user would: Left to the end of the
/// range, Backspace over it, type the correction, Right back to the caret. Only when the caret sits
/// after the range on the same line (the shell's input line); otherwise `None`.
// shortcut: counts UTF-16 units, so a character outside the BMP between the range and the caret
// moves one key too far; count chars if emoji ever matter in terminal input.
fn terminal_keys(value: &str, caret: isize, range: CFRange, text: &str) -> Option<Vec<(u16, String)>> {
    let end = range.location + range.length;
    let u: Vec<u16> = value.encode_utf16().collect();
    if range.location < 0 || caret < end || u.get(range.location as usize..caret as usize)?.contains(&(b'\n' as u16)) {
        return None;
    }
    let after = (caret - end) as usize;
    let mut keys = vec![(LEFT, String::new()); after];
    keys.extend(std::iter::repeat_n((BACKSPACE, String::new()), range.length as usize));
    keys.extend(text.chars().collect::<Vec<_>>().chunks(10).map(|c| (0, c.iter().collect())));
    keys.extend(std::iter::repeat_n((RIGHT, String::new()), after));
    Some(keys)
}

/// Chromium applies changes a moment after it answers: look again for up to half a second.
fn wait(ok: impl Fn() -> bool) -> bool {
    (0..25).any(|_| {
        ok() || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            false
        }
    })
}

/// Screen rect of a range from the field's parts (one rect around all of it when it wraps).
pub fn bounds_in(parts: &[Part], range: CFRange) -> Option<CGRect> {
    let end = range.location + range.length;
    parts
        .iter()
        .filter_map(|p| {
            let (a, b) = (range.location.max(p.start), end.min(p.start + p.len));
            (a < b).then(|| p.element.bounds(CFRange { location: a - p.start, length: b - a })).flatten()
        })
        .reduce(|a, b| {
            let (x, y) = (a.origin.x.min(b.origin.x), a.origin.y.min(b.origin.y));
            let right = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
            let bottom = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
            CGRect::new(&CGPoint::new(x, y), &CGSize::new(right - x, bottom - y))
        })
}

impl Drop for Element {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl Clone for Element {
    fn clone(&self) -> Self {
        unsafe { Element(CFRetain(self.0)) }
    }
}

impl PartialEq for Element {
    fn eq(&self, o: &Self) -> bool {
        unsafe { CFEqual(self.0, o.0) != 0 }
    }
}

/// An owned CF object returned by an AX copy call.
struct Owned(CFTypeRef);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

fn cfstr(s: &str) -> CFString {
    CFString::new(s)
}

impl Element {
    /// The focused UI element: asked of the system, else of the frontmost app `front`, because the
    /// system-wide question fails (-25204) for Chromium browsers.
    /// `MYPAL_WATCH_PID` pins one app (tests drive an app in the background, so it is not frontmost).
    pub fn focused(front: Option<i32>) -> Option<Element> {
        match watch_pid() {
            Some(pid) => Self::focused_in(unsafe { AXUIElementCreateApplication(pid) }),
            None => Self::focused_in(unsafe { AXUIElementCreateSystemWide() })
                .or_else(|| Self::focused_in(unsafe { AXUIElementCreateApplication(front?) })),
        }
    }

    fn focused_in(root: AXUIElementRef) -> Option<Element> {
        let sys = Element(root);
        // A hung app must not hang the agent.
        unsafe { AXUIElementSetMessagingTimeout(sys.0, 0.25) };
        sys.copy("AXFocusedUIElement").map(|o| {
            let e = Element(unsafe { CFRetain(o.0) });
            unsafe { AXUIElementSetMessagingTimeout(e.0, 0.25) };
            e
        })
    }

    fn copy(&self, attr: &str) -> Option<Owned> {
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(self.0, cfstr(attr).as_concrete_TypeRef(), &mut out) };
        (err == 0 && !out.is_null()).then(|| Owned(out))
    }

    pub fn string(&self, attr: &str) -> Option<String> {
        let o = self.copy(attr)?;
        if unsafe { CFGetTypeID(o.0) } != CFString::type_id() {
            return None;
        }
        Some(unsafe { CFString::wrap_under_get_rule(o.0 as CFStringRef) }.to_string())
    }

    /// The field's text. Catalyst apps (WhatsApp, Messages) give no `AXValue`, only the
    /// character count and `AXStringForRange`, so fall back to those.
    pub fn text(&self) -> String {
        if let Some(v) = self.string("AXValue") {
            return v;
        }
        let n = self
            .copy("AXNumberOfCharacters")
            .filter(|o| unsafe { CFGetTypeID(o.0) } == CFNumber::type_id())
            .and_then(|o| unsafe { CFNumber::wrap_under_get_rule(o.0 as _) }.to_i64())
            .unwrap_or(0);
        if n <= 0 {
            return String::new();
        }
        let range = CFRange { location: 0, length: n as isize };
        let param = Owned(unsafe { AXValueCreate(AX_VALUE_CFRANGE, &range as *const _ as *const c_void) });
        let mut out: CFTypeRef = std::ptr::null();
        let attr = cfstr("AXStringForRange");
        let err = unsafe { AXUIElementCopyParameterizedAttributeValue(self.0, attr.as_concrete_TypeRef(), param.0, &mut out) };
        if err != 0 || out.is_null() {
            return String::new();
        }
        let o = Owned(out);
        if unsafe { CFGetTypeID(o.0) } != CFString::type_id() {
            return String::new();
        }
        unsafe { CFString::wrap_under_get_rule(o.0 as CFStringRef) }.to_string()
    }

    pub fn pid(&self) -> i32 {
        let mut pid = 0;
        unsafe { AXUIElementGetPid(self.0, &mut pid) };
        pid
    }

    pub fn selected_range(&self) -> Option<CFRange> {
        let o = self.copy("AXSelectedTextRange")?;
        let mut r = CFRange::default();
        unsafe { AXValueGetValue(o.0, AX_VALUE_CFRANGE, &mut r as *mut _ as *mut c_void) }.then_some(r)
    }

    /// Screen rect (top-left origin) of a UTF-16 range, if the app exposes it.
    pub fn bounds(&self, range: CFRange) -> Option<CGRect> {
        let param = Owned(unsafe { AXValueCreate(AX_VALUE_CFRANGE, &range as *const _ as *const c_void) });
        let mut out: CFTypeRef = std::ptr::null();
        let attr = cfstr("AXBoundsForRange");
        let err = unsafe { AXUIElementCopyParameterizedAttributeValue(self.0, attr.as_concrete_TypeRef(), param.0, &mut out) };
        if err != 0 || out.is_null() {
            return None;
        }
        let o = Owned(out);
        let mut rect = CGRect::default();
        let ok = unsafe { AXValueGetValue(o.0, AX_VALUE_CGRECT, &mut rect as *mut _ as *mut c_void) };
        (ok && rect.size.width > 0.0 && rect.size.height > 0.0).then_some(rect)
    }

    /// The pieces of text inside this field with their UTF-16 start in `value`. Chromium (browsers,
    /// Electron apps such as Obsidian) answers `AXBoundsForRange` on a rich-text field with an empty
    /// rect, but each `AXStaticText` in it answers with the real one.
    pub fn parts(&self, value: &str) -> Vec<Part> {
        // ponytail: at most 2000 nodes; in a longer document mistakes past them get no underline.
        let (mut out, mut cursor, mut budget) = (vec![], 0, 2000);
        let mut stack = self.children();
        stack.reverse();
        while let Some(e) = stack.pop() {
            budget -= 1;
            if budget == 0 {
                break;
            }
            if e.string("AXRole").as_deref() != Some("AXStaticText") {
                let mut c = e.children();
                c.reverse();
                stack.append(&mut c);
                continue;
            }
            let s = e.string("AXValue").unwrap_or_default();
            if let Some((start, len, next)) = next_part(value, cursor, &s) {
                cursor = next;
                out.push(Part { start, len, element: e });
            }
        }
        out
    }

    fn children(&self) -> Vec<Element> {
        let Some(o) = self.copy("AXChildren") else { return vec![] };
        if unsafe { CFGetTypeID(o.0) } != CFArray::<CFTypeRef>::type_id() {
            return vec![];
        }
        let a = unsafe { CFArray::<CFTypeRef>::wrap_under_get_rule(o.0 as _) };
        a.iter().map(|c| Element(unsafe { CFRetain(*c) })).collect()
    }

    /// The visible part of the field on screen (top-left origin).
    pub fn frame(&self) -> Option<CGRect> {
        let o = self.copy("AXFrame")?;
        let mut rect = CGRect::default();
        unsafe { AXValueGetValue(o.0, AX_VALUE_CGRECT, &mut rect as *mut _ as *mut c_void) }.then_some(rect)
    }

    /// `AXPosition` and `AXSize`, which every element reports (top-left origin). Unlike `AXFrame`
    /// this is the whole element, also the part scrolled out of view: cut it with `clip()`.
    pub fn rect(&self) -> Option<CGRect> {
        let (mut p, mut s) = (CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
        let ok = self.copy("AXPosition").is_some_and(|o| unsafe { AXValueGetValue(o.0, AX_VALUE_CGPOINT, &mut p as *mut _ as *mut c_void) })
            && self.copy("AXSize").is_some_and(|o| unsafe { AXValueGetValue(o.0, AX_VALUE_CGSIZE, &mut s as *mut _ as *mut c_void) });
        (ok && s.width > 0.0 && s.height > 0.0).then(|| CGRect::new(&p, &s))
    }

    /// The nearest ancestor that cuts what is visible of this field: its scroll view (AppKit) or
    /// the page (browsers, Electron apps).
    pub fn clip(&self) -> Option<Element> {
        let mut e = self.clone();
        for _ in 0..12 {
            e = e.copy("AXParent").map(|o| Element(unsafe { CFRetain(o.0) }))?;
            if matches!(e.string("AXRole").as_deref(), Some("AXScrollArea" | "AXWebArea")) {
                return Some(e);
            }
        }
        None
    }

    pub fn set_selected_range(&self, range: CFRange) -> bool {
        let v = Owned(unsafe { AXValueCreate(AX_VALUE_CFRANGE, &range as *const _ as *const c_void) });
        unsafe { AXUIElementSetAttributeValue(self.0, cfstr("AXSelectedTextRange").as_concrete_TypeRef(), v.0) == 0 }
    }

    /// Replace `range` with `text` (select it, set the selected text), then put the user's caret
    /// back where it was, shifted by the length change.
    pub fn replace(&self, range: CFRange, text: &str) -> bool {
        if self.is_chromium() {
            return self.type_over(range, text);
        }
        if self.is_terminal() {
            return self.type_in_terminal(range, text);
        }
        let caret = self.selected_range();
        let ok = self.set_selected_range(range)
            && unsafe { AXUIElementSetAttributeValue(self.0, cfstr("AXSelectedText").as_concrete_TypeRef(), cfstr(text).as_CFTypeRef()) == 0 };
        if let (true, Some(c)) = (ok, caret) {
            self.set_selected_range(caret_after(c, range, text::utf16_len(text) as isize));
        }
        ok
    }

    fn is_terminal(&self) -> bool {
        NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid())
            .and_then(|a| a.bundleIdentifier())
            .is_some_and(|b| TERMINALS.contains(&b.to_string().as_str()))
    }

    fn type_in_terminal(&self, range: CFRange, text: &str) -> bool {
        let value = self.text();
        let Some(keys) = self.selected_range().and_then(|c| terminal_keys(&value, c.location, range, text)) else { return false };
        self.post_keys(&keys) && wait(|| self.text() != value)
    }

    /// Post key events to this element's app; code 0 with a string types that string.
    fn post_keys(&self, keys: &[(u16, String)]) -> bool {
        let Ok(source) = CGEventSource::new(CGEventSourceStateID::Private) else { return false };
        for (code, s) in keys {
            for down in [true, false] {
                let Ok(e) = CGEvent::new_keyboard_event(source.clone(), *code, down) else { return false };
                e.set_flags(CGEventFlags::empty());
                if !s.is_empty() {
                    e.set_string(s);
                }
                e.post_to_pid(self.pid());
            }
        }
        true
    }

    /// Browsers and Electron apps: every element carries Chromium's own node id.
    fn is_chromium(&self) -> bool {
        self.copy("ChromeAXNodeId").is_some()
    }

    /// Chromium reports success for `AXSelectedText` but changes nothing, so select the words and type
    /// over them like the user would (this also keeps the page's own undo). Types only when exactly the
    /// expected words are selected; otherwise puts the caret back and returns false.
    fn type_over(&self, range: CFRange, text: &str) -> bool {
        let value = self.text();
        let slice = |s: &str, from: usize, len: usize| -> Option<String> {
            let u: Vec<u16> = s.encode_utf16().collect();
            u.get(from..from.checked_add(len)?).map(String::from_utf16_lossy)
        };
        let from = range.location as usize;
        let Some(expected) = slice(&value, from, range.length as usize) else { return false };
        let caret = self.selected_range();
        let restore = |r: Option<CFRange>| r.is_some_and(|r| self.set_selected_range(r));
        let selected = self.select(&value, range)
            && wait(|| {
                self.string("AXSelectedText").as_deref() == Some(&expected) && self.caret(&value).map(|c| c.location) == Some(range.location)
            });
        let (true, Some(at)) = (selected, self.selected_range()) else {
            restore(caret);
            return false;
        };
        // A key event carries only a short string; an empty correction is a Backspace.
        let chars: Vec<char> = text.chars().collect();
        let mut keys: Vec<(u16, String)> = chars.chunks(10).map(|c| (0, c.iter().collect())).collect();
        if keys.is_empty() {
            keys.push((BACKSPACE, String::new()));
        }
        if !self.post_keys(&keys) {
            return false;
        }
        let new_len = text::utf16_len(text);
        wait(|| self.text() != value && slice(&self.text(), from, new_len).as_deref() == Some(text));
        if self.text() == value {
            restore(caret); // the keys went nowhere, e.g. the window lost focus meanwhile
            return false;
        }
        restore(caret.map(|c| caret_after(c, at, new_len as isize)));
        true
    }

    /// Select `range` of `value`. In rich text Chromium counts line breaks differently for selections
    /// than in the field's text, so go through the pieces of text, whose own offsets are exact.
    fn select(&self, value: &str, range: CFRange) -> bool {
        let parts = self.parts(value);
        if parts.is_empty() {
            return self.set_selected_range(range);
        }
        let end = range.location + range.length;
        let has = |at: isize| parts.iter().find(|p| p.start <= at && at < p.start + p.len);
        let (Some(a), Some(b)) = (has(range.location), has(end - 1)) else { return false };
        let pick = |p: &Part, from: isize, to: isize| -> Option<CFRange> {
            let before = self.selected_range();
            let ok = p.element.set_selected_range(CFRange { location: from - p.start, length: to - from });
            (ok && wait(|| self.selected_range() != before)).then(|| self.selected_range()).flatten()
        };
        if a.start == b.start {
            return a.element.set_selected_range(CFRange { location: range.location - a.start, length: range.length });
        }
        // Across formatting: find both ends, then select between them.
        let Some(first) = pick(a, range.location, a.start + a.len) else { return false };
        let Some(last) = pick(b, b.start, end) else { return false };
        self.set_selected_range(CFRange { location: first.location, length: last.location + last.length - first.location })
    }

    /// The selection with its start counted in `value`'s own UTF-16 offsets (see `select`).
    pub fn caret(&self, value: &str) -> Option<CFRange> {
        let sel = self.selected_range()?;
        if !self.is_chromium() || !value.contains('\n') {
            return Some(sel);
        }
        let before = || -> Option<String> {
            let all = self.param("AXTextMarkerRangeForUIElement", self.0)?;
            let cur = self.copy("AXSelectedTextMarkerRange")?;
            let (a, b) = unsafe { (Owned(AXTextMarkerRangeCopyStartMarker(all.0)), Owned(AXTextMarkerRangeCopyStartMarker(cur.0))) };
            let range = Owned(unsafe { AXTextMarkerRangeCreate(std::ptr::null(), a.0, b.0) });
            let o = self.param("AXStringForTextMarkerRange", range.0)?;
            (unsafe { CFGetTypeID(o.0) } == CFString::type_id())
                .then(|| unsafe { CFString::wrap_under_get_rule(o.0 as CFStringRef) }.to_string())
        };
        Some(before().map_or(sel, |b| CFRange { location: skip_breaks(value, &b), ..sel }))
    }

    fn param(&self, attr: &str, param: CFTypeRef) -> Option<Owned> {
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyParameterizedAttributeValue(self.0, cfstr(attr).as_concrete_TypeRef(), param, &mut out) };
        (err == 0 && !out.is_null()).then(|| Owned(out))
    }

    /// Editable, non-secure text: the only elements the agent reads (F1-AC1, privacy rules).
    pub fn is_text_input(&self) -> bool {
        let role = self.string("AXRole").unwrap_or_default();
        let sub = self.string("AXSubrole").unwrap_or_default();
        if role.contains("Secure") || sub.contains("Secure") {
            return false;
        }
        matches!(role.as_str(), "AXTextArea" | "AXTextField" | "AXComboBox")
    }
}

#[cfg(test)]
mod tests {
    use super::{caret_after, next_part, skip_breaks, terminal_keys, CFRange, BACKSPACE, LEFT, RIGHT};

    #[test]
    fn terminal_keys_retype_on_the_caret_line() {
        let value = "$ ls\n$ git commit -m \"She have fix it\"\n\n";
        let at = |w: &str| value.find(w).unwrap() as isize;
        let caret = at("\"\n\n") + 1; // after the closing quote, where the user stopped typing
        let keys = terminal_keys(value, caret, CFRange { location: at("have"), length: 4 }, "has").unwrap();
        let after = (caret - at("have") - 4) as usize; // " fix it\""
        assert_eq!(after, 8);
        assert!(keys[..after].iter().all(|k| k.0 == LEFT));
        assert!(keys[after..after + 4].iter().all(|k| k.0 == BACKSPACE));
        assert_eq!(keys[after + 4], (0, "has".to_string()));
        assert!(keys[after + 5..].iter().all(|k| k.0 == RIGHT) && keys.len() == after * 2 + 5);
        // Not on the input line, or past the caret: refuse rather than type in the wrong place.
        assert!(terminal_keys(value, caret, CFRange { location: at("ls"), length: 2 }, "la").is_none());
        assert!(terminal_keys(value, at("have"), CFRange { location: at("fix"), length: 3 }, "fixed").is_none());
    }

    #[test]
    fn caret_offsets() {
        // As measured in Chrome: the field's text has a line break the selection does not count.
        let value = "one alpha\ntwo beta x\ngamma\ndelta eps";
        for (before, word) in [("one ", "alpha"), ("one alphatwo ", "beta"), ("one alphatwo beta x\n", "gamma"), ("one alphatwo beta x\ngammadelta ", "eps")] {
            assert_eq!(skip_breaks(value, before) as usize, value.find(word).unwrap());
        }
        let r = |location, length| CFRange { location, length };
        assert_eq!(caret_after(r(10, 0), r(4, 2), 4), r(12, 0));
        assert_eq!(caret_after(r(5, 0), r(4, 2), 4), r(8, 0));
        assert_eq!(caret_after(r(2, 0), r(4, 2), 4), r(2, 0));
    }

    #[test]
    fn parts_map_to_utf16_offsets_in_order() {
        let value = "go 😀 go\nShe go home";
        let (mut cursor, mut got) = (0, vec![]);
        for piece in ["go ", "😀 ", "go", "", "not there", "She ", "go", " home"] {
            if let Some((start, len, next)) = next_part(value, cursor, piece) {
                cursor = next;
                got.push((start, len));
            }
        }
        assert_eq!(got, [(0, 3), (3, 3), (6, 2), (9, 4), (13, 2), (15, 5)]);
    }
}
