// Test helper: read or type into the focused text field of an app through Accessibility.
//   swift tests/ax.swift read <pid>
//   swift tests/ax.swift type <pid> "text"      (inserts at the caret)
//   swift tests/ax.swift tab <pid>              (brings the app forward, presses a real Tab key)
import ApplicationServices
import AppKit

let args = CommandLine.arguments
guard args.count >= 3, let pid = pid_t(args[2]) else {
    print("usage: ax.swift read|type <pid> [text]"); exit(2)
}
let app = AXUIElementCreateApplication(pid)
var focused: CFTypeRef?
guard AXUIElementCopyAttributeValue(app, "AXFocusedUIElement" as CFString, &focused) == .success else {
    print("no focused element (Accessibility permission?)"); exit(1)
}
let field = focused as! AXUIElement
switch args[1] {
case "read":
    var v: CFTypeRef?
    AXUIElementCopyAttributeValue(field, "AXValue" as CFString, &v)
    print(v as? String ?? "")
case "tab":
    NSRunningApplication(processIdentifier: pid)?.activate()
    usleep(400_000)
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { print("not frontmost"); exit(3) }
    for down in [true, false] { CGEvent(keyboardEventSource: nil, virtualKey: 48, keyDown: down)?.post(tap: .cgSessionEventTap) }
    exit(0)
case "type":
    let err = AXUIElementSetAttributeValue(field, "AXSelectedText" as CFString, args[3] as CFString)
    exit(err == .success ? 0 : 1)
default:
    exit(2)
}
