import CZMark

// The tier-3 host-extension surface for Swift: extensions whose behavior
// is supplied as Swift closures, registered through the C ABI's
// `zmark_host_vtable`. The C ABI is a function-pointer table, so each hook
// is bridged by a static trampoline: the extension's context is a box
// holding the closures, and every trampoline unpacks it, calls the
// closure, and marshals the answer across the ABI.
//
// Buffer ownership follows the ABI's contract: every byte buffer the
// engine passes a hook is borrowed for the call only, and every buffer a
// hook hands back is read before the next hook runs. The trampolines keep
// the buffers they hand back in a pending arena that is cleared when the
// next hook of the same extension runs and when the box is released, so
// no buffer is freed while the engine can still read it.

/// One declared attribute value, tagged the way the ABI's `zmark_attr`
/// carries it: a string, an integer, or a boolean.
public struct ZMarkAttribute: Equatable {
    public enum Value: Equatable {
        case text(String)
        case integer(Int)
        case boolean(Bool)
    }

    public let name: String
    public let value: Value

    public init(name: String, value: Value) {
        self.name = name
        self.value = value
    }
}

/// One declared extension kind: a name with its shape flags and the
/// attribute names the extension may set on nodes of that kind.
public struct ZMarkKindSpec {
    public let name: String
    /// The kind opens a block that holds blocks.
    public let container: Bool
    /// The kind may hold inline text.
    public let inlineText: Bool
    public let attributes: [String]

    public init(name: String, container: Bool = false,
                inlineText: Bool = false, attributes: [String] = []) {
        self.name = name
        self.container = container
        self.inlineText = inlineText
        self.attributes = attributes
    }
}

/// A `block-start` decision: which consume applies to the line, the kind
/// to open (ignored for the claim action), and the attributes to set on
/// the opened or claimed node.
public struct ZMarkStart {
    public enum Action: Equatable {
        /// Consume the whole line, open the block.
        case wholeLine
        /// Seek past `columns` columns, open, keep the rest of the line
        /// as the block's first paragraph.
        case columns(Int)
        /// Seek to the content, open, keep the whole rest of the line.
        case rest
        /// The task-list pattern: consume `bytes` bytes and claim the
        /// deepest plain container; nothing opens.
        case claim(Int)
    }

    public let kind: String
    public let action: Action
    public let attributes: [ZMarkAttribute]

    public init(kind: String, action: Action, attributes: [ZMarkAttribute] = []) {
        self.kind = kind
        self.action = action
        self.attributes = attributes
    }

    /// Claims `bytes` UTF-8 bytes of the line and marks the deepest plain
    /// container without naming an extension kind.
    public static func claim(_ bytes: Int, attributes: [ZMarkAttribute] = []) -> ZMarkStart {
        ZMarkStart(kind: "", action: .claim(bytes), attributes: attributes)
    }
}

/// A `block-continue` decision: keep the block open, or close it and
/// consume the line whole.
public enum ZMarkContinue: Equatable {
    /// Consume `columns` more columns and keep going; `.max` is the
    /// whole line.
    case keep(columns: UInt32)
    /// Close the block and consume the line whole.
    case closeLine
}

/// An inline decision: leave the bytes as text, tag the scanned run with
/// a kind, claim a node — from `inlineBracket`, the bracket group's
/// content; from `inlineTrigger`, a whole span from the cursor — or,
/// from `inlineTrigger`, open a bracket whose content becomes a node's
/// children.
public enum ZMarkInline: Equatable {
    /// Leave the bytes as text.
    case literal
    /// Tag the scanned run with the kind; a later run of the same byte
    /// with the same kind closes against it.
    case delimiter(kind: String)
    /// From `inlineBracket`: claim the bracket group's content as a node
    /// of the kind, keeping `end` bytes of the content as its children;
    /// `.max` is the whole group. From `inlineTrigger`: claim the `end`
    /// bytes from the cursor (at least the trigger byte, at most the
    /// rest of the line) as one node with no children, its attributes
    /// carrying what the span holds.
    case node(kind: String, end: UInt32, attributes: [ZMarkAttribute])
    /// From `inlineTrigger` only: take the `open` bytes from the cursor,
    /// which must end with `[`, as a bracket's marker (such as `^[`);
    /// the content up to the matching `]`, across line breaks, becomes
    /// the children of one node of the kind. A marker never closed stays
    /// text (decision 0082).
    case bracket(kind: String, open: UInt32, attributes: [ZMarkAttribute])
}

/// The extension's hooks. Each is optional; a `nil` hook declines
/// everything that hook would have decided. A hook that throws reports
/// failure to the engine, which latches a message and declines for that
/// parse — the C ABI carries no message channel, so the thrown error's
/// text stays Swift-side.
public struct ZMarkHostHooks {
    /// Called once per parse before any other hook, with the value of
    /// every option the extension declares. A thrown error rejects the
    /// parse — the extension latches and declines.
    public var initHook: ((_ options: [String: ZMarkExtensionValue]) throws -> Void)?
    /// Whether the extension would start a block on this line.
    public var blockStartLook: ((_ line: String, _ indented: Bool,
                                 _ column: Int) throws -> Bool)?
    /// Decides whether this line starts one of the extension's blocks.
    public var blockStart: ((_ line: String, _ indented: Bool,
                             _ column: Int,
                             _ containerKind: String?) throws -> ZMarkStart?)?
    /// Feeds one line to an open block.
    public var blockContinue: ((_ line: String, _ indented: Bool,
                                _ column: Int, _ blank: Bool)
        throws -> ZMarkContinue?)?
    /// Called when the block's last line is consumed; returning HTML
    /// makes the block's output exactly that HTML, children and all.
    public var blockClose: (() throws -> String?)?
    /// The trigger byte was scanned at `pos`, a UTF-8 byte offset, in
    /// `line`: a window that is the whole line when the line is 4 KiB
    /// or shorter, and on a longer line every whole character within
    /// 2 KiB of the trigger byte on each side, and never more than
    /// 4 KiB on either side.
    public var inlineTrigger: ((_ line: String, _ pos: Int)
        throws -> ZMarkInline?)?
    /// A bracket group's content matched no link or footnote.
    public var inlineBracket: ((_ content: String) throws -> ZMarkInline?)?
    /// Rewrites text nodes; code spans and blocks are never offered.
    public var postProcess: ((_ text: String) throws -> String?)?
    /// Renders a node of a declared kind: the kind, its attributes, and
    /// the children's HTML already rendered.
    public var render: ((_ kind: String, _ attributes: [ZMarkAttribute],
                         _ childrenHTML: String) throws -> String?)?
    /// Renders a claimed node: the kind, its attributes, the child
    /// count, and a fetcher for each child's HTML by index; a fetcher
    /// call past the last child returns `nil`. Returning HTML owns the
    /// node's whole output — no built-in fallback.
    public var renderOverride: ((_ kind: String,
                                 _ attributes: [ZMarkAttribute],
                                 _ childCount: Int,
                                 _ child: (Int) -> String?) throws -> String?)?
    /// Renders any node of a kind listed in the extension's
    /// `renderKinds` — a core kind such as `link`, `paragraph` or
    /// `inline_html`, or another extension's kind. The attributes hold
    /// the node's data first (a link's `destination`, raw HTML's
    /// `literal`), each child arrives with its kind and HTML, and
    /// `span` is the node's range in the source in UTF-8 bytes, so
    /// `source.utf8` sliced by it is the node as written. Returning
    /// `nil` lets the node render as it would without the hook. A hook
    /// may leave a slot, `"\u{0}" + key + "\u{0}"` (a key of 1 to 128
    /// ASCII letters, digits, `-`, `_`, `.`, `:` and `/`), which
    /// `fillSlot` fills once the render is over, and may parse and
    /// render another document.
    public var renderKind: ((_ kind: String, _ attributes: [ZMarkAttribute],
                             _ children: [(kind: String, html: String)],
                             _ span: Range<Int>)
        throws -> String?)?
    /// Called at the start of every render. A render on another thread,
    /// or one a hook starts, may run before this one ends: callbacks
    /// that collect during a render keep one collection per render.
    public var beginRender: (() throws -> Void)?
    /// HTML to follow the document's last block, or `nil`.
    public var documentSuffix: (() throws -> String?)?
    /// Once the render is over, the HTML for a slot a render hook
    /// left, or `nil` to let the next extension fill it.
    public var fillSlot: ((_ key: String) throws -> String?)?

    public init() {}
}

/// How editor updates may treat a host extension. A block-local class
/// is a promise: a wrong one makes updates disagree with a full parse.
public enum ZMarkIncremental: Int32 {
    /// Every update takes a full parse. The default, always correct.
    case fullParse = 0
    /// The hooks keep no state from one top-level block to the next and
    /// there is no post-process hook.
    case blockLocal = 1
    /// As `blockLocal`, and post-process rewrites each text node from
    /// that text alone.
    case blockLocalPass = 2
}

/// One declared option: its name and default value.
public struct ZMarkOptionDeclaration: Equatable {
    public let name: String
    public let defaultValue: ZMarkExtensionValue

    public init(name: String, defaultValue: ZMarkExtensionValue) {
        self.name = name
        self.defaultValue = defaultValue
    }
}

/// A host extension built from Swift closures, ready to register on an
/// options object with `ZMarkOptions.enableHost(_:)`.
public final class ZMarkHostExtension {
    public let name: String
    public let kinds: [ZMarkKindSpec]
    public let triggers: [String]
    /// The declared options, with their defaults, in declaration order.
    public let options: [ZMarkOptionDeclaration]
    /// How editor updates may treat the extension.
    public let incremental: ZMarkIncremental
    /// The front matter delimiter the extension claims, such as `---`.
    public let frontMatter: String?
    /// The node kinds `hooks.renderKind` renders.
    public let renderKinds: [String]
    /// Var so a caller can fill hooks after construction:
    /// `ext.hooks.blockStart = { ... }`.
    public var hooks: ZMarkHostHooks

    public init(name: String, kinds: [ZMarkKindSpec] = [],
                triggers: [String] = [],
                options: [ZMarkOptionDeclaration] = [],
                incremental: ZMarkIncremental = .fullParse,
                frontMatter: String? = nil,
                renderKinds: [String] = [],
                hooks: ZMarkHostHooks = ZMarkHostHooks()) {
        self.name = name
        self.kinds = kinds
        self.triggers = triggers
        self.options = options
        self.incremental = incremental
        self.frontMatter = frontMatter
        self.renderKinds = renderKinds
        self.hooks = hooks
    }

    /// Registers the extension on the options. Throws when the declared
    /// data breaks the loader's rules (bad names, kinds, attributes or
    /// too many triggers) or when the name is already registered — a
    /// built-in's name is reserved, and hosts may never shadow it.
    public func register(on options: ZMarkOptions) throws {
        try options.enableHost(self)
    }
}

extension ZMarkOptions {
    /// Registers a host extension on the options.
    public func enableHost(_ host: ZMarkHostExtension) throws {
        // The box holds the closures and the buffers handed back to the
        // engine; the engine releases it through `free_ctx` when its
        // last reference to the extension drops.
        let box = HostBox(hooks: host.hooks)

        // The declared data is read and copied during the registration
        // call, so the spans and arrays only need to live that long.
        var pinned: [UnsafeMutableRawPointer] = []
        func pin<T>(_ bytes: [UInt8], as type: T.Type) -> UnsafePointer<UInt8> {
            let count = max(bytes.count, 1)
            let raw = UnsafeMutableRawPointer.allocate(
                byteCount: count * MemoryLayout<T>.stride,
                alignment: MemoryLayout<T>.alignment)
            pinned.append(raw)
            raw.copyMemory(from: bytes, byteCount: bytes.count)
            return UnsafePointer(raw.assumingMemoryBound(to: UInt8.self))
        }
        func pinText(_ text: String) -> zmark_span {
            let bytes = Array(text.utf8)
            guard !bytes.isEmpty else { return zmark_span(data: nil, len: 0) }
            return zmark_span(data: pin(bytes, as: UInt8.self), len: bytes.count)
        }

        let nameSpan = pinText(host.name)
        let triggerBytes = host.triggers.flatMap { Array($0.utf8) }
        let triggers: UnsafePointer<UInt8>? = triggerBytes.isEmpty
            ? nil : pin(triggerBytes, as: UInt8.self)

        // Per kind: the declared attribute names as spans, then the
        // declaration itself.
        var attrArrays: [UnsafeMutablePointer<zmark_span>?] = []
        var kindDecls: [zmark_kind_decl] = []
        for kind in host.kinds {
            let spans = kind.attributes.map { pinText($0) }
            if spans.isEmpty {
                attrArrays.append(nil)
            } else {
                let buffer = UnsafeMutablePointer<zmark_span>.allocate(capacity: spans.count)
                pinned.append(UnsafeMutableRawPointer(buffer))
                for (index, span) in spans.enumerated() { buffer[index] = span }
                attrArrays.append(buffer)
            }
            kindDecls.append(zmark_kind_decl(
                kind: pinText(kind.name),
                container: kind.container ? 1 : 0,
                inline_text: kind.inlineText ? 1 : 0,
                attrs: attrArrays.last ?? nil,
                attrs_len: spans.count))
        }
        let kinds: UnsafeMutablePointer<zmark_kind_decl>? = kindDecls.isEmpty
            ? nil
            : UnsafeMutablePointer<zmark_kind_decl>.allocate(capacity: kindDecls.count)
        if let kinds {
            pinned.append(UnsafeMutableRawPointer(kinds))
            for (index, decl) in kindDecls.enumerated() { kinds[index] = decl }
        }

        // The declared options, each with its default value.
        var optionValues: [zmark_option_value] = []
        for declaration in host.options {
            var value = zmark_option_value(
                name: pinText(declaration.name), tag: ZMARK_OPTION_STRING,
                string: zmark_span(data: nil, len: 0), boolean: 0, number: 0)
            switch declaration.defaultValue {
            case .string(let text):
                value.string = pinText(text)
            case .bool(let flag):
                value.tag = ZMARK_OPTION_BOOL
                value.boolean = flag ? 1 : 0
            case .number(let number):
                value.tag = ZMARK_OPTION_NUMBER
                value.number = number
            }
            optionValues.append(value)
        }
        let options: UnsafeMutablePointer<zmark_option_value>? = optionValues.isEmpty
            ? nil
            : UnsafeMutablePointer<zmark_option_value>.allocate(capacity: optionValues.count)
        if let options {
            pinned.append(UnsafeMutableRawPointer(options))
            for (index, value) in optionValues.enumerated() { options[index] = value }
        }

        let frontMatterSpan = pinText(host.frontMatter ?? "")
        let renderKindSpans = host.renderKinds.map { pinText($0) }
        let renderKinds: UnsafeMutablePointer<zmark_span>? = renderKindSpans.isEmpty
            ? nil
            : UnsafeMutablePointer<zmark_span>.allocate(capacity: renderKindSpans.count)
        if let renderKinds {
            pinned.append(UnsafeMutableRawPointer(renderKinds))
            for (index, span) in renderKindSpans.enumerated() { renderKinds[index] = span }
        }

        var vtable = zmark_host_vtable(
            struct_size: MemoryLayout<zmark_host_vtable>.size,
            ctx: Unmanaged.passRetained(box).toOpaque(),
            free_ctx: { ctx in Unmanaged<HostBox>.fromOpaque(ctx!).release() },
            name: nameSpan,
            kinds: kinds, kinds_len: kindDecls.count,
            triggers: triggers, triggers_len: triggerBytes.count,
            options: options, options_len: optionValues.count,
            incremental: host.incremental.rawValue,
            init: box.hooks.initHook == nil ? nil : { ctx, values, count in
                hostInit(ctx, values, count)
            },
            block_start_look:
                box.hooks.blockStartLook == nil ? nil : { ctx, line, len, indented, column in
                    hostBlockStartLook(ctx, line, len, indented, column)
                },
            block_start:
                box.hooks.blockStart == nil
                    ? nil
                    : { ctx, line, len, indented, column, container, containerLen, out in
                        hostBlockStart(ctx, line, len, indented, column,
                                       container, containerLen, out)
                    },
            block_continue:
                box.hooks.blockContinue == nil
                    ? nil
                    : { ctx, line, len, indented, column, blank, out in
                        hostBlockContinue(ctx, line, len, indented, column, blank, out)
                    },
            block_close: box.hooks.blockClose == nil ? nil : { ctx, out in
                hostBlockClose(ctx, out)
            },
            inline_trigger:
                box.hooks.inlineTrigger == nil
                    ? nil
                    : { ctx, line, len, pos, lineID, out in
                        hostInlineTrigger(ctx, line, len, pos, lineID, out)
                    },
            inline_bracket:
                box.hooks.inlineBracket == nil
                    ? nil
                    : { ctx, content, len, out in
                        hostInlineBracket(ctx, content, len, out)
                    },
            post_process:
                box.hooks.postProcess == nil
                    ? nil
                    : { ctx, text, len, out in hostPostProcess(ctx, text, len, out) },
            render:
                box.hooks.render == nil
                    ? nil
                    : { ctx, kind, kindLen, attrs, attrsLen, children, childrenLen, out in
                        hostRender(ctx, kind, kindLen, attrs, attrsLen,
                                   children, childrenLen, out)
                    },
            render_override:
                box.hooks.renderOverride == nil
                    ? nil
                    : { ctx, kind, kindLen, attrs, attrsLen, count, fetch, fetchCtx, out in
                        hostRenderOverride(ctx, kind, kindLen, attrs, attrsLen,
                                           count, fetch, fetchCtx, out)
                    },
            front_matter_delimiter: frontMatterSpan,
            render_kinds: renderKinds, render_kinds_len: renderKindSpans.count,
            render_kind:
                box.hooks.renderKind == nil
                    ? nil
                    : { ctx, kind, kindLen, attrs, attrsLen, children, childrenLen,
                        start, end, out in
                        hostRenderKind(ctx, kind, kindLen, attrs, attrsLen,
                                       children, childrenLen, start, end, out)
                    },
            begin_render: box.hooks.beginRender == nil ? nil : { ctx in
                hostBeginRender(ctx)
            },
            document_suffix: box.hooks.documentSuffix == nil ? nil : { ctx, out in
                hostDocumentSuffix(ctx, out)
            },
            fill_slot: box.hooks.fillSlot == nil ? nil : { ctx, key, keyLen, out in
                hostFillSlot(ctx, key, keyLen, out)
            })

        do {
            try call { err in
                zmark_options_enable_host(handle, &vtable, err, errCapacity)
            }
        } catch {
            // The engine refused the registration and never took the
            // box: give back the retain `passRetained` took above.
            Unmanaged.passUnretained(box).release()
            for raw in pinned { raw.deallocate() }
            throw error
        }
        for raw in pinned { raw.deallocate() }
    }
}

// MARK: - Trampolines

/// The engine-side state of one registration: the Swift closures plus
/// the buffers the trampolines handed back on the previous hook call.
final class HostBox {
    let hooks: ZMarkHostHooks
    private var pending: [UnsafeMutableRawPointer] = []
    /// The line the last `inlineTrigger` call decoded, by the engine's
    /// line id: every trigger on one line reuses it, so a long line
    /// full of triggers is decoded once, not once per trigger.
    var triggerLine: (id: UInt64, text: String)?

    init(hooks: ZMarkHostHooks) { self.hooks = hooks }

    /// The previous hook call's buffers are dead: the engine copied
    /// every one of them before any other hook could run. Drop them.
    func clearPending() {
        for raw in pending { raw.deallocate() }
        pending.removeAll()
    }

    deinit { clearPending() }

    /// Copies `bytes` into arena memory and hands the pointer back.
    /// Empty input gives a null pointer; the span keeps its zero length.
    func copy(_ bytes: [UInt8]) -> UnsafePointer<UInt8>? {
        guard !bytes.isEmpty else { return nil }
        let raw = UnsafeMutableRawPointer.allocate(byteCount: bytes.count, alignment: 1)
        pending.append(raw)
        raw.copyMemory(from: bytes, byteCount: bytes.count)
        return UnsafePointer(raw.assumingMemoryBound(to: UInt8.self))
    }

    func copy(_ text: String) -> UnsafePointer<UInt8>? { copy(Array(text.utf8)) }

    /// Builds the ABI's attribute array for a decision, with every byte
    /// payload in the same arena.
    func attributes(_ list: [ZMarkAttribute]) -> (ptr: UnsafePointer<zmark_attr>?, len: Int) {
        guard !list.isEmpty else { return (nil, 0) }
        let raw = UnsafeMutableRawPointer.allocate(
            byteCount: list.count * MemoryLayout<zmark_attr>.stride,
            alignment: MemoryLayout<zmark_attr>.alignment)
        pending.append(raw)
        let buffer = raw.assumingMemoryBound(to: zmark_attr.self)
        for (index, attribute) in list.enumerated() {
            let tag: Int32
            let number: Int64
            let textSpan: zmark_span
            switch attribute.value {
            case .text(let value):
                tag = ZMARK_ATTR_STR
                number = 0
                let bytes = Array(value.utf8)
                textSpan = zmark_span(data: copy(bytes), len: bytes.count)
            case .integer(let value):
                tag = ZMARK_ATTR_INT
                number = Int64(truncatingIfNeeded: value)
                textSpan = zmark_span(data: nil, len: 0)
            case .boolean(let value):
                tag = ZMARK_ATTR_BOOL
                number = value ? 1 : 0
                textSpan = zmark_span(data: nil, len: 0)
            }
            buffer[index] = zmark_attr(
                name: zmark_span(data: copy(attribute.name), len: attribute.name.utf8.count),
                tag: tag, number: number, text: textSpan)
        }
        return (ptr: UnsafePointer(buffer), len: list.count)
    }
}

/// The name bytes, or `""` when the pointer is null.
private func text(_ span: zmark_span) -> String {
    guard let data = span.data, span.len > 0 else { return "" }
    return String(decoding: UnsafeRawBufferPointer(start: data, count: span.len),
                  as: UTF8.self)
}

/// The bytes as text, or `nil` for a null pointer or zero length.
private func text(_ data: UnsafePointer<UInt8>?, _ len: Int) -> String? {
    guard let data, len > 0 else { return nil }
    return String(decoding: UnsafeRawBufferPointer(start: data, count: len),
                  as: UTF8.self)
}

/// The attributes the ABI points at, translated to their Swift shape.
private func readAttrs(_ attrs: UnsafePointer<zmark_attr>?, _ len: Int)
    -> [ZMarkAttribute] {
    guard let attrs, len > 0 else { return [] }
    return (0..<len).map { index in
        let attribute = attrs[index]
        let name = text(attribute.name)
        switch attribute.tag {
        case ZMARK_ATTR_INT:
            return ZMarkAttribute(name: name,
                                   value: .integer(Int(truncatingIfNeeded: attribute.number)))
        case ZMARK_ATTR_BOOL:
            return ZMarkAttribute(name: name, value: .boolean(attribute.number != 0))
        default:
            return ZMarkAttribute(name: name, value: .text(text(attribute.text)))
        }
    }
}

/// Fails the hook: the thrown error is lost (the C ABI has no message
/// channel), the engine latches its own message and declines.
private func fail(_ error: Error) -> Int32 {
    _ = error
    return -1
}

private func hostInit(
    _ ctx: UnsafeMutableRawPointer?,
    _ values: UnsafePointer<zmark_option_value>?, _ count: Int
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.initHook else { return 0 }
    var options: [String: ZMarkExtensionValue] = [:]
    if let values {
        for index in 0..<count {
            let value = values[index]
            switch value.tag {
            case ZMARK_OPTION_BOOL:
                options[text(value.name)] = .bool(value.boolean != 0)
            case ZMARK_OPTION_NUMBER:
                options[text(value.name)] = .number(value.number)
            default:
                options[text(value.name)] = .string(text(value.string))
            }
        }
    }
    do { try hook(options) } catch { return fail(error) }
    return 0
}

private func hostBlockStartLook(
    _ ctx: UnsafeMutableRawPointer?,
    _ line: UnsafePointer<UInt8>?, _ lineLen: Int,
    _ indented: Int32, _ column: UInt32
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.blockStartLook,
          let text = text(line, lineLen) else { return 0 }
    do {
        return try hook(text, indented != 0, Int(column)) ? 1 : 0
    } catch { return fail(error) }
}

private func hostBlockStart(
    _ ctx: UnsafeMutableRawPointer?,
    _ line: UnsafePointer<UInt8>?, _ lineLen: Int,
    _ indented: Int32, _ column: UInt32,
    _ containerKind: UnsafePointer<UInt8>?, _ containerKindLen: Int,
    _ out: UnsafeMutablePointer<zmark_start_decision>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.blockStart, let out,
          let body = text(line, lineLen) else { return 0 }
    let container = text(containerKind, containerKindLen)
    do {
        guard let decision = try hook(body, indented != 0, Int(column), container)
        else { return 0 }
        out.pointee = startDecision(decision, box)
        return 1
    } catch { return fail(error) }
}

/// Marshals a Swift start decision into the ABI's out parameter.
private func startDecision(
    _ decision: ZMarkStart, _ box: HostBox
) -> zmark_start_decision {
    let kindBytes = Array(decision.kind.utf8)
    let tag: Int32
    let columns: UInt32
    switch decision.action {
    case .wholeLine:
        tag = ZMARK_START_WHOLE_LINE
        columns = 0
    case .columns(let count):
        tag = ZMARK_START_COLUMNS
        columns = UInt32(truncatingIfNeeded: max(0, count))
    case .rest:
        tag = ZMARK_START_REST
        columns = 0
    case .claim(let count):
        tag = ZMARK_START_CLAIM
        columns = UInt32(truncatingIfNeeded: max(0, count))
    }
    let attrs = box.attributes(decision.attributes)
    return zmark_start_decision(
        tag: tag,
        kind: zmark_span(data: box.copy(kindBytes), len: kindBytes.count),
        attrs: attrs.ptr, attrs_len: attrs.len,
        columns: columns)
}

private func hostBlockContinue(
    _ ctx: UnsafeMutableRawPointer?,
    _ line: UnsafePointer<UInt8>?, _ lineLen: Int,
    _ indented: Int32, _ column: UInt32, _ blank: Int32,
    _ out: UnsafeMutablePointer<zmark_continue_decision>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.blockContinue, let out,
          let text = text(line, lineLen) else { return 0 }
    do {
        guard let decision = try hook(text, indented != 0, Int(column), blank != 0)
        else { return 0 }
        switch decision {
        case .keep(let columns):
            out.pointee = zmark_continue_decision(
                tag: ZMARK_CONTINUE_KEEP, columns: columns)
        case .closeLine:
            out.pointee = zmark_continue_decision(
                tag: ZMARK_CONTINUE_CLOSE_LINE, columns: 0)
        }
        return 1
    } catch { return fail(error) }
}

/// Marshals a rendering outcome into the ABI's out parameter: `nil`
/// means no HTML, a string means the HTML applies.
private func rendered(_ html: String?, _ box: HostBox) -> zmark_rendered {
    guard let html else { return zmark_rendered(tag: ZMARK_OUT_NONE, html: zmark_span(data: nil, len: 0)) }
    let bytes = Array(html.utf8)
    return zmark_rendered(tag: ZMARK_OUT_HTML,
                          html: zmark_span(data: box.copy(bytes), len: bytes.count))
}

private func hostBlockClose(
    _ ctx: UnsafeMutableRawPointer?, _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.blockClose, let out else { return 0 }
    do {
        out.pointee = rendered(try hook(), box)
        return 1
    } catch { return fail(error) }
}

/// Marshals an inline decision into the ABI's out parameter.
private func inlineDecision(_ decision: ZMarkInline, _ box: HostBox)
    -> zmark_inline_decision {
    switch decision {
    case .literal:
        return zmark_inline_decision(
            tag: ZMARK_INLINE_LITERAL, kind: zmark_span(data: nil, len: 0),
            end: 0, attrs: nil, attrs_len: 0)
    case .delimiter(let kind):
        let bytes = Array(kind.utf8)
        return zmark_inline_decision(
            tag: ZMARK_INLINE_DELIMITER,
            kind: zmark_span(data: box.copy(bytes), len: bytes.count),
            end: 0, attrs: nil, attrs_len: 0)
    case .node(let kind, let end, let attributes):
        let bytes = Array(kind.utf8)
        let attrs = box.attributes(attributes)
        return zmark_inline_decision(
            tag: ZMARK_INLINE_NODE,
            kind: zmark_span(data: box.copy(bytes), len: bytes.count),
            end: end, attrs: attrs.ptr, attrs_len: attrs.len)
    case .bracket(let kind, let open, let attributes):
        let bytes = Array(kind.utf8)
        let attrs = box.attributes(attributes)
        return zmark_inline_decision(
            tag: ZMARK_INLINE_BRACKET,
            kind: zmark_span(data: box.copy(bytes), len: bytes.count),
            end: open, attrs: attrs.ptr, attrs_len: attrs.len)
    }
}

private func hostInlineTrigger(
    _ ctx: UnsafeMutableRawPointer?,
    _ line: UnsafePointer<UInt8>?, _ lineLen: Int, _ pos: UInt32,
    _ lineID: UInt64,
    _ out: UnsafeMutablePointer<zmark_inline_decision>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.inlineTrigger, let out else { return 0 }
    let lineText: String
    if let cached = box.triggerLine, cached.id == lineID {
        lineText = cached.text
    } else {
        guard let decoded = text(line, lineLen) else { return 0 }
        box.triggerLine = (lineID, decoded)
        lineText = decoded
    }
    do {
        guard let decision = try hook(lineText, Int(pos)) else { return 0 }
        out.pointee = inlineDecision(decision, box)
        return 1
    } catch { return fail(error) }
}

private func hostInlineBracket(
    _ ctx: UnsafeMutableRawPointer?,
    _ content: UnsafePointer<UInt8>?, _ contentLen: Int,
    _ out: UnsafeMutablePointer<zmark_inline_decision>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.inlineBracket, let out,
          let text = text(content, contentLen) else { return 0 }
    do {
        guard let decision = try hook(text) else { return 0 }
        out.pointee = inlineDecision(decision, box)
        return 1
    } catch { return fail(error) }
}

private func hostPostProcess(
    _ ctx: UnsafeMutableRawPointer?,
    _ original: UnsafePointer<UInt8>?, _ originalLen: Int,
    _ out: UnsafeMutablePointer<zmark_span>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.postProcess, let out,
          let text = text(original, originalLen) else { return 0 }
    do {
        guard let replacement = try hook(text) else { return 0 }
        let bytes = Array(replacement.utf8)
        out.pointee = zmark_span(data: box.copy(bytes), len: bytes.count)
        return 1
    } catch { return fail(error) }
}

private func hostRender(
    _ ctx: UnsafeMutableRawPointer?,
    _ kind: UnsafePointer<UInt8>?, _ kindLen: Int,
    _ attrs: UnsafePointer<zmark_attr>?, _ attrsLen: Int,
    _ children: UnsafePointer<UInt8>?, _ childrenLen: Int,
    _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.render, let out,
          let kind = text(kind, kindLen),
          let children = text(children, childrenLen) else { return 0 }
    do {
        out.pointee = rendered(
            try hook(kind, readAttrs(attrs, attrsLen), children), box)
        return 1
    } catch { return fail(error) }
}

private func hostRenderOverride(
    _ ctx: UnsafeMutableRawPointer?,
    _ kind: UnsafePointer<UInt8>?, _ kindLen: Int,
    _ attrs: UnsafePointer<zmark_attr>?, _ attrsLen: Int,
    _ childCount: UInt32, _ fetch: zmark_child_fetch?, _ fetchCtx: UnsafeMutableRawPointer?,
    _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.renderOverride, let out,
          let kind = text(kind, kindLen) else { return 0 }
    let child: (Int) -> String? = { index in
        guard let fetch, index >= 0, index < Int(childCount) else { return nil }
        var span = zmark_span(data: nil, len: 0)
        guard fetch(fetchCtx, UInt32(truncatingIfNeeded: index), &span) >= 0 else {
            return nil
        }
        return text(span)
    }
    do {
        out.pointee = rendered(
            try hook(kind, readAttrs(attrs, attrsLen), Int(childCount), child), box)
        return 1
    } catch { return fail(error) }
}

private func hostRenderKind(
    _ ctx: UnsafeMutableRawPointer?,
    _ kind: UnsafePointer<UInt8>?, _ kindLen: Int,
    _ attrs: UnsafePointer<zmark_attr>?, _ attrsLen: Int,
    _ children: UnsafePointer<zmark_child>?, _ childrenLen: Int,
    _ start: Int, _ end: Int,
    _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.renderKind, let out, start <= end,
          let kind = text(kind, kindLen) else { return 0 }
    var list: [(kind: String, html: String)] = []
    if let children {
        for index in 0..<childrenLen {
            list.append((kind: text(children[index].kind), html: text(children[index].html)))
        }
    }
    do {
        guard let html = try hook(kind, readAttrs(attrs, attrsLen), list, start..<end)
        else { return 0 }
        out.pointee = rendered(html, box)
        return 1
    } catch { return fail(error) }
}

private func hostBeginRender(_ ctx: UnsafeMutableRawPointer?) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.beginRender else { return 0 }
    do { try hook() } catch { return fail(error) }
    return 0
}

private func hostFillSlot(
    _ ctx: UnsafeMutableRawPointer?,
    _ key: UnsafePointer<UInt8>?, _ keyLen: Int,
    _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.fillSlot, let out, let key = text(key, keyLen) else { return 0 }
    do {
        guard let html = try hook(key) else { return 0 }
        out.pointee = rendered(html, box)
        return 1
    } catch { return fail(error) }
}

private func hostDocumentSuffix(
    _ ctx: UnsafeMutableRawPointer?, _ out: UnsafeMutablePointer<zmark_rendered>?
) -> Int32 {
    let box = Unmanaged<HostBox>.fromOpaque(ctx!).takeUnretainedValue()
    box.clearPending()
    guard let hook = box.hooks.documentSuffix, let out else { return 0 }
    do {
        guard let html = try hook() else { return 0 }
        out.pointee = rendered(html, box)
        return 1
    } catch { return fail(error) }
}
