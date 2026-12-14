// Test helper: read or type into the focused text field of an app through Accessibility.
//   swift tests/ax.swift read <pid>
//   swift tests/ax.swift type <pid> "text"      (inserts at the caret)
import ApplicationServices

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
case "type":
    let err = AXUIElementSetAttributeValue(field, "AXSelectedText" as CFString, args[3] as CFString)
    exit(err == .success ? 0 : 1)
default:
    exit(2)
}
