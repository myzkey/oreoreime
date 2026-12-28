import AppKit
import ObjectiveC

/// IMK creates controllers through an Objective-C initializer. Swift actor-bound
/// defaults must not leave that entry point inherited without initializing state.
@MainActor func validateControllerRegistration() -> Bool {
    guard let name = Bundle.main.object(forInfoDictionaryKey: "InputMethodServerControllerClass") as? String,
          let registered = Bundle.main.classNamed(name),
          ObjectIdentifier(registered) == ObjectIdentifier(OreoreInputController.self) else { return false }
    var count: UInt32 = 0
    guard let methods = class_copyMethodList(registered, &count) else { return false }
    defer { free(methods) }
    return (0..<Int(count)).contains {
        NSStringFromSelector(method_getName(methods[$0])) == "initWithServer:delegate:client:"
    }
}
