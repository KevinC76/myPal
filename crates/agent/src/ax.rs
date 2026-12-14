//! macOS Accessibility (AX) API: the focused text field, its value, ranges and screen bounds.
use core_foundation::base::{CFEqual, CFGetTypeID, CFRelease, CFRetain, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::CGRect;
use std::ffi::c_void;

type AXUIElementRef = *const c_void;
type AXValueRef = *const c_void;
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

/// An owned AX element.
pub struct Element(AXUIElementRef);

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
    /// The focused UI element of the frontmost app.
    /// `MYPAL_WATCH_PID` pins one app (tests drive an app in the background, so it is not frontmost).
    pub fn focused() -> Option<Element> {
        let root = match std::env::var("MYPAL_WATCH_PID").ok().and_then(|p| p.parse::<i32>().ok()) {
            Some(pid) => unsafe { AXUIElementCreateApplication(pid) },
            None => unsafe { AXUIElementCreateSystemWide() },
        };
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

    pub fn set_selected_range(&self, range: CFRange) -> bool {
        let v = Owned(unsafe { AXValueCreate(AX_VALUE_CFRANGE, &range as *const _ as *const c_void) });
        unsafe { AXUIElementSetAttributeValue(self.0, cfstr("AXSelectedTextRange").as_concrete_TypeRef(), v.0) == 0 }
    }

    /// Replace `range` with `text` (select it, set the selected text), then put the user's caret
    /// back where it was, shifted by the length change.
    pub fn replace(&self, range: CFRange, text: &str) -> bool {
        let caret = self.selected_range();
        let ok = self.set_selected_range(range)
            && unsafe { AXUIElementSetAttributeValue(self.0, cfstr("AXSelectedText").as_concrete_TypeRef(), cfstr(text).as_CFTypeRef()) == 0 };
        if let (true, Some(c)) = (ok, caret) {
            let new_len = text.encode_utf16().count() as isize;
            let end = range.location + range.length;
            let location = if c.location >= end {
                c.location + new_len - range.length
            } else if c.location > range.location {
                range.location + new_len
            } else {
                c.location
            };
            self.set_selected_range(CFRange { location, length: 0 });
        }
        ok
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
