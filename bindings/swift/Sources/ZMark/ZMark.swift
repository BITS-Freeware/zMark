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

/// The output formats every binding renders (decision 0060). The raw
/// values are the C ABI's `ZMARK_FORMAT_*` constants.
public enum ZMarkFormat: Int32, CaseIterable {
    /// The HTML the renderer produces.
    case html = 0
    /// The JSON tree format, `zmark/tree@1`.
    case json = 1
    /// The mdast (unist) export as JSON.
    case mdast = 2
    /// Normalized Markdown from the CommonMark writer, as `zmark format`
    /// prints it.
    case commonMark = 3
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

    /// Limits highlighting to fenced code of at most `bytes` bytes of
    /// UTF-8: a longer block renders as plain code, and the highlighter
    /// is never called for it.
    public func setMaxHighlightBytes(_ bytes: Int) throws {
        try call { err in
            zmark_options_set_max_highlight_bytes(handle, bytes, err, errCapacity)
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

    /// Sets an option of an enabled extension (a built-in, such as
    /// `footnotes` with its `id_prefix`, a loaded package, or a host
    /// extension). The value must have the type the extension declares;
    /// every parse hands it to the extension, and a host extension's
    /// init hook receives it.
    public func setOption(_ name: String, ofExtension extensionName: String,
                          to value: ZMarkExtensionValue) throws {
        let nameBytes = Array(name.utf8)
        var textBytes: [UInt8] = []
        if case .string(let text) = value { textBytes = Array(text.utf8) }
        try call { err in
            nameBytes.withUnsafeBufferPointer { (nameBuffer) -> Int32 in
                textBytes.withUnsafeBufferPointer { (textBuffer) -> Int32 in
                    var option = zmark_option_value(
                        name: zmark_span(data: nameBuffer.baseAddress, len: nameBuffer.count),
                        tag: ZMARK_OPTION_STRING,
                        string: zmark_span(data: textBuffer.baseAddress, len: textBuffer.count),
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

    /// Enables the built-in syntax highlighter for fenced code blocks in
    /// HTML output, replacing any highlighter set before. Off by default.
    /// Throws when the library was built without the engine.
    public func enableHighlighting() throws {
        try call { err in
            zmark_options_enable_highlighting(handle, err, errCapacity)
        }
    }

    /// Sets a code highlighter for fenced blocks in HTML output,
    /// replacing any previous one. `highlight(code, language)` returns
    /// the inner HTML of the block's `<code>` element, escaping its own
    /// text, or `nil` to render the block as plain code. A highlighter
    /// that throws renders that block as plain code, and the document's
    /// problems report the failure. Documents keep the highlighter alive
    /// after the options are released.
    public func setHighlighter(_ highlight: @escaping (String, String) throws -> String?) throws {
        let box = HighlightBox(highlight: highlight)
        // The engine owns one retain of the box from here on and
        // releases it through `free_ctx` when its last reference drops.
        var highlighter = zmark_highlighter(
            struct_size: MemoryLayout<zmark_highlighter>.size,
            ctx: Unmanaged.passRetained(box).toOpaque(),
            highlight: { ctx, code, codeLen, language, languageLen, out in
                highlightTrampoline(ctx, code, codeLen, language, languageLen, out)
            },
            free_ctx: { ctx in Unmanaged<HighlightBox>.fromOpaque(ctx!).release() })
        do {
            try call { err in
                zmark_options_set_highlighter(handle, &highlighter, err, errCapacity)
            }
        } catch {
            // The engine never took the box; free it here.
            Unmanaged.passUnretained(box).release()
            throw error
        }
    }

    deinit { zmark_options_free(handle) }
}

/// A Swift highlighter and the buffer its last answer lives in: the
/// engine copies the answer before the next call, so one buffer at a
/// time is enough.
final class HighlightBox {
    let highlight: (String, String) throws -> String?
    private var pending: UnsafeMutableRawPointer?

    init(highlight: @escaping (String, String) throws -> String?) {
        self.highlight = highlight
    }

    /// Copies `bytes` into the box's buffer, replacing the previous one.
    func hold(_ bytes: [UInt8]) -> UnsafePointer<UInt8>? {
        pending?.deallocate()
        pending = nil
        guard !bytes.isEmpty else { return nil }
        let raw = UnsafeMutableRawPointer.allocate(byteCount: bytes.count, alignment: 1)
        raw.copyMemory(from: bytes, byteCount: bytes.count)
        pending = raw
        return UnsafePointer(raw.assumingMemoryBound(to: UInt8.self))
    }

    deinit { pending?.deallocate() }
}

/// The C callback over a `HighlightBox`: 1 with the HTML in `out`, 0 to
/// decline, -1 when the Swift highlighter threw.
private func highlightTrampoline(
    _ ctx: UnsafeMutableRawPointer?,
    _ code: UnsafePointer<UInt8>?, _ codeLen: Int,
    _ language: UnsafePointer<UInt8>?, _ languageLen: Int,
    _ out: UnsafeMutablePointer<zmark_span>?
) -> Int32 {
    let box = Unmanaged<HighlightBox>.fromOpaque(ctx!).takeUnretainedValue()
    guard let out else { return 0 }
    let decode = { (data: UnsafePointer<UInt8>?, len: Int) -> String in
        guard let data, len > 0 else { return "" }
        return String(decoding: UnsafeRawBufferPointer(start: data, count: len), as: UTF8.self)
    }
    do {
        guard let html = try box.highlight(decode(code, codeLen), decode(language, languageLen))
        else { return 0 }
        let bytes = Array(html.utf8)
        out.pointee = zmark_span(data: box.hold(bytes), len: bytes.count)
        return 1
    } catch {
        return -1
    }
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

    private init(handle: OpaquePointer?) {
        self.handle = handle
    }

    /// The document for `newSource`, reparsing only what the edit
    /// changed, with the options this document was parsed with. The
    /// result renders exactly as a fresh parse of `newSource` would;
    /// `changedSpans()` on it says which byte ranges to repaint.
    public func update(_ newSource: String) throws -> ZMarkDocument {
        let previous = handle
        return ZMarkDocument(handle: try callHandle { err in
            withUTF8Pointer(newSource) { chars, count in
                zmark_update(previous, chars, count, err, errCapacity)
            }
        })
    }

    /// Updates this document to `newSource` in place: the document
    /// `update(_:)` would return, without a second one alongside it.
    /// The unchanged blocks move to the new source instead of being
    /// copied, so an editor that keeps only the newest document saves
    /// a copy on every edit. `changedSpans()` then reports this
    /// update's ranges. A source over the input limit throws and
    /// leaves the document as it was.
    public func updateInPlace(_ newSource: String) throws {
        let document = handle
        try call { err in
            withUTF8Pointer(newSource) { chars, count in
                zmark_update_in_place(document, chars, count, err, errCapacity)
            }
        }
    }

    /// The byte ranges of this document's source that the update that
    /// made it, or its last `updateInPlace(_:)`, reparsed or moved;
    /// empty for a fresh parse. The ranges
    /// extend to block boundaries and cover the whole source when the
    /// update fell back to a full parse.
    public func changedSpans() throws -> [Range<Int>] {
        var list = zmark_change_list(items: nil, len: 0)
        try call { err in
            zmark_document_spans(handle, &list, err, errCapacity)
        }
        guard list.len > 0, let items = list.items else { return [] }
        return (0..<list.len).map { index in items[index].start..<items[index].end }
    }

    /// The document rendered in `format`. `pretty` indents the JSON tree
    /// and mdast output; HTML and CommonMark ignore it. The output is
    /// byte for byte what `zmark render --format` prints, less the line
    /// ending the CLI adds after JSON.
    public func render(_ format: ZMarkFormat, pretty: Bool = false) throws -> String {
        var out = zmark_string(data: nil, len: 0)
        try call { err in
            zmark_document_render(
                handle, format.rawValue, pretty ? UInt32(ZMARK_RENDER_PRETTY) : 0,
                &out, err, errCapacity)
        }
        defer { zmark_string_free(out) }
        return string(from: out)
    }

    /// The document as the JSON tree format, `zmark/tree@1`.
    public func json(pretty: Bool = false) throws -> String {
        try render(.json, pretty: pretty)
    }

    /// The document as mdast (unist) JSON.
    public func mdast(pretty: Bool = false) throws -> String {
        try render(.mdast, pretty: pretty)
    }

    /// The document as normalized Markdown from the CommonMark writer.
    public func commonMark() throws -> String {
        try render(.commonMark)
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

    /// The problems found while parsing, in source order. Errors a host
    /// extension or highlighter raised while rendering follow them, so
    /// read the problems after rendering to see those.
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

/// Parses and renders in one call, in `format`, without holding a
/// document handle. `pretty` indents the JSON tree and mdast output.
public func render(_ markdown: String, as format: ZMarkFormat,
                   options: ZMarkOptions? = nil, pretty: Bool = false) throws -> String {
    var out = zmark_string(data: nil, len: 0)
    try call { err in
        withUTF8Pointer(markdown) { chars, count in
            zmark_render(
                options?.handle, chars, count, format.rawValue,
                pretty ? UInt32(ZMARK_RENDER_PRETTY) : 0,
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
func withUTF8Pointer<T>(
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
func callHandle(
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
func string(from value: zmark_string) -> String {
    string(from: value.data, len: value.len)
}

/// Reads `len` bytes of (possibly non-NUL-terminated) UTF-8 text.
func string(from data: UnsafePointer<CChar>?, len: Int) -> String {
    guard let data, len > 0 else { return "" }
    let bytes = UnsafeRawBufferPointer(start: data, count: len)
        .bindMemory(to: UInt8.self)
    return String(decoding: bytes, as: UTF8.self)
}
