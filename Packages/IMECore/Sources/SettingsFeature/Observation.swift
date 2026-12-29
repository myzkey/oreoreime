#if !canImport(Combine)
/// Where Combine does not exist, the models work the same, and their host asks
/// them for their values instead of being told about changes.
public protocol ObservableObject: AnyObject {}
@propertyWrapper public struct Published<Value> {
    public var wrappedValue: Value
    public init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
}
#endif
