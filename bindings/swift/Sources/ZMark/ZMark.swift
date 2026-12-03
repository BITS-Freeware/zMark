import CZMark

/// The status the C ABI reports, with the message from its error buffer.
/// `status` is nil when the C entry point failed by returning a null
/// handle, which carries no status of its own.
public struct ZMarkError: Error, Equatable, CustomStringConvertible {
    /// The `zmark_status` value from the C ABI, when it reported one.
    public let status: Int32?
    /// What went wrong, from the C ABI's error buffer.
    public let message: String

    public var description: String {
        status.map { "\(message) (status \($0))" } ?? message
    }
}

/// One author mistake found while parsing, with its span in the source.
public struct ZMarkProblem: Equatable {
    public let message: String
    /// Byte offset of the first byte of the span.
    public let start: Int
    /// Byte offset one past the last byte of the span.
    public let end: Int
}

/// What the renderer does with raw HTML from the source (decision 0054).
public enum ZMarkRawHTML: Int32 {
    /// Pass raw HTML through byte for byte, as CommonMark requires. The
    /// default.
    case allow = 0
    /// Render raw HTML as visible text.
    case escape = 1
    /// Replace raw HTML with `<!-- raw HTML omitted -->`.
    case omit = 2
}

/// An extension option's value: a string, a boolean or a number, of the
/// type the extension declares.
public enum ZMarkExtensionValue: Equatable {
    case string(String)
    case bool(Bool)
    case number(Double)
}

/// The set of enabled extensions, held as a C options handle and freed
/// when the object is released. A document keeps its own copy of the
/// options, so the document renders after its options object is released.
public final class ZMarkOptions {
    let handle: OpaquePointer?

    public init() throws {
        handle = try callHandle { _ in
            zmark_options_create()
        }
    }

    private init(handle: OpaquePointer?) {
        self.handle = handle
    }

    /// The preset for untrusted Markdown: raw HTML omitted and container
    /// nesting limited to 100, with no extension enabled and no input
    /// size limit.
    public static func safe() throws -> ZMarkOptions {
        ZMarkOptions(handle: try callHandle { _ in
            zmark_options_create_safe()
        })
    }

    /// Sets what the renderer does with raw HTML from the source.
    public func setRawHTML(_ policy: ZMarkRawHTML) throws {
        try call { err in
            zmark_options_set_raw_html(handle, policy.rawValue, err, errCapacity)
        }
    }

    /// Limits container nesting to `depth` block quotes, list items and
    /// block-holding extension blocks; a marker past the limit stays text.
    public func setMaxNesting(_ depth: Int) throws {
        try call { err in
            zmark_options_set_max_nesting(handle, depth, err, errCapacity)
        }
    }

    /// Limits the input to `bytes` bytes of UTF-8: parsing or rendering a
    /// longer source throws.
    public func setMaxInputBytes(_ bytes: Int) throws {
        try call { err in
            zmark_options_set_max_input_bytes(handle, bytes, err, errCapacity)
        }
    }

    /// Enables a built-in extension by name ("gfm" is the bundle of the
    /// CommonMark extras). Unknown names throw with the valid names listed.
    public func enable(builtin name: String) throws {
        try call { err in
            withUTF8Pointer(name) { chars, count in
                zmark_options_enable_builtin(
                    handle, chars, count, err, errCapacity)
            }
        }
    }

    /// Loads a declarative extension package from memory and enables
    /// it: the text of the package's `extension.toml` and `spec.md`. The
    /// package renders as it does in the CLI and every other binding.
    /// Throws when the manifest fails validation, the spec is empty, the
    /// package is not declarative, or its name or a kind is taken.
    public func enable(packageManifest manifest: String, spec: String) throws {
        try call { err in
            withUTF8Pointer(manifest) { manifestChars, manifestCount in
                withUTF8Pointer(spec) { specChars, specCount in
                    zmark_options_enable_package(
                        handle, manifestChars, manifestCount,
                        specChars, specCount, err, errCapacity)
                }
            }
        }
    }

    /// Sets an option of an enabled extension (a loaded package or a host
    /// extension). The value must have the type the extension declares;
    /// the extension's init hook receives it on every parse.
    public func setOption(_ name: String, ofExtension extensionName: String,
                          to value: ZMarkExtensionValue) throws {
        let nameBytes = Array(name.utf8)
        var textBytes: [UInt8] = []
        if case .string(let text) = value { textBytes = Array(text.utf8) }
        try call { err in
            nameBytes.withUnsafeBufferPointer { (nameBuffer) -> Int32 in
                textBytes.withUnsafeBufferPointer { (textBuffer) -> Int32 in
                    var option = ZMarkOptionValue(
                        name: ZMarkSpan(data: nameBuffer.baseAddress, len: nameBuffer.count),
                        tag: ZMARK_OPTION_STRING,
                        string: ZMarkSpan(data: textBuffer.baseAddress, len: textBuffer.count),
                        boolean: 0,
                        number: 0)
                    switch value {
                    case .string:
                        option.tag = ZMARK_OPTION_STRING
                    case .bool(let flag):
                        option.tag = ZMARK_OPTION_BOOL
                        option.boolean = flag ? 1 : 0
                    case .number(let number):
                        option.tag = ZMARK_OPTION_NUMBER
                        option.number = number
                    }
                    return withUTF8Pointer(extensionName) { (extChars, extCount) -> Int32 in
                        zmark_options_set_option(
                            handle, extChars, extCount, &option, err, errCapacity)
                    }
                }
            }
        }
    }

    deinit { zmark_options_free(handle) }
}

/// A parsed document. The source text is copied in at parse time, so the
/// document keeps its own copy and renders after its options are freed.
public final class ZMarkDocument {
    let handle: OpaquePointer?

    /// Parses `markdown`, optionally with a set of enabled extensions.
    /// Throws when the input is not valid UTF-8; a Swift String always
    /// is, so from Swift this surfaces only through data-based paths.
    public init(_ markdown: String, options: ZMarkOptions? = nil) throws {
        handle = try callHandle { err in
            withUTF8Pointer(markdown) { chars, count in
                zmark_parse(
                    options?.handle, chars, count,
                    err, errCapacity)
            }
        }
    }

    /// The document rendered to HTML.
    public func html() throws -> String {
        var out = zmark_string(data: nil, len: 0)
        try call { err in
            zmark_document_html(handle, &out, err, errCapacity)
        }
        defer { zmark_string_free(out) }
        return string(from: out)
    }

    /// The problems found while parsing, in source order.
    public func problems() throws -> [ZMarkProblem] {
        var list = zmark_problem_list(items: nil, len: 0)
        try call { err in
            zmark_document_problems(handle, &list, err, errCapacity)
        }
        guard list.len > 0, let items = list.items else { return [] }
        var problems: [ZMarkProblem] = []
        problems.reserveCapacity(list.len)
        for index in 0..<list.len {
            let problem = items[index]
            problems.append(ZMarkProblem(
                message: string(from: problem.message, len: problem.message_len),
                start: problem.start,
                end: problem.end))
        }
        return problems
    }

    deinit { zmark_document_free(handle) }
}

/// The engine version, the same string the C ABI's zmark_version reports.
public func zmarkVersion() -> String {
    String(cString: zmark_version())
}

/// Parses and renders in one call, without holding a document handle.
public func renderHTML(_ markdown: String,
                       options: ZMarkOptions? = nil) throws -> String {
    var out = zmark_string(data: nil, len: 0)
    try call { err in
        withUTF8Pointer(markdown) { chars, count in
            zmark_render_html(
                options?.handle, chars, count,
                &out, err, errCapacity)
        }
    }
    defer { zmark_string_free(out) }
    return string(from: out)
}

// MARK: - Internals

let errCapacity: Int = 256

/// Runs `body` with the UTF-8 bytes of `text` as a C char pointer and
/// their count. `withUTF8` is mutating in Swift 6, so the text is copied
/// into a local `var` first; the bit cast from `UInt8` to `CChar` is
/// size-identical and safe.
private func withUTF8Pointer<T>(
    _ text: String,
    _ body: (UnsafePointer<CChar>?, Int) throws -> T
) rethrows -> T {
    var text = text
    return try text.withUTF8 { raw in
        try raw.withMemoryRebound(to: CChar.self) { chars in
            try body(chars.baseAddress, chars.count)
        }
    }
}

/// Runs a C entry point that returns a status; a non-OK status throws
/// with the message the entry point wrote to the error buffer.
func call(
    _ body: (UnsafeMutablePointer<CChar>?) throws -> Int32
) throws {
    var err = [CChar](repeating: 0, count: errCapacity)
    let raw = try err.withUnsafeMutableBufferPointer { buffer in
        try body(buffer.baseAddress)
    }
    if raw != ZMARK_OK.rawValue {
        throw ZMarkError(status: raw, message: string(from: err))
    }
}

/// Runs a C entry point that returns a handle or null; a null handle
/// throws with the message from the error buffer.
private func callHandle(
    _ body: (UnsafeMutablePointer<CChar>?) throws -> OpaquePointer?
) throws -> OpaquePointer? {
    var err = [CChar](repeating: 0, count: errCapacity)
    let handle = try err.withUnsafeMutableBufferPointer { buffer in
        try body(buffer.baseAddress)
    }
    guard let handle else {
        var message = string(from: err)
        if message.isEmpty { message = "the call failed without a message" }
        throw ZMarkError(status: nil, message: message)
    }
    return handle
}

/// Reads a NUL-terminated buffer of at most `errCapacity` bytes.
private func string(from err: [CChar]) -> String {
    err.withUnsafeBufferPointer { buffer in
        guard let base = buffer.baseAddress else { return "" }
        return String(cString: base)
    }
}

/// Reads a `zmark_string`: an owned, NUL-terminated buffer and its length.
private func string(from value: zmark_string) -> String {
    string(from: value.data, len: value.len)
}

/// Reads `len` bytes of (possibly non-NUL-terminated) UTF-8 text.
private func string(from data: UnsafePointer<CChar>?, len: Int) -> String {
    guard let data, len > 0 else { return "" }
    let bytes = UnsafeRawBufferPointer(start: data, count: len)
        .bindMemory(to: UInt8.self)
    return String(decoding: bytes, as: UTF8.self)
}
