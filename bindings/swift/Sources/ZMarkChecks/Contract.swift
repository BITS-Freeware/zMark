import Foundation
import ZMark

// The Swift side of the cross-binding contract: the same byte-exact
// expectations the C contract test (crates/zmark-ffi/c-tests/test_ffi.c)
// pins, so every binding agrees on the engine's output.
//
// Two runners share these checks (decision 0062): the `ZMarkContract`
// executable, which needs only the Command Line Tools, and the
// `ZMarkTests` XCTest suite, which runs them on macOS and on the iOS
// simulator.
//
// The C-only cases (null input, invalid UTF-8) are unreachable from
// Swift: a Swift String is always valid UTF-8 and never null.

struct ContractFailure: Error, CustomStringConvertible {
    let description: String
}

func require(_ condition: Bool, _ message: String) throws {
    if !condition {
        throw ContractFailure(description: message)
    }
}

func requireEqual<T: Equatable>(
    _ actual: T, _ expected: T, _ what: String
) throws {
    if actual != expected {
        throw ContractFailure(
            description: "\(what): got \(actual), want \(expected)")
    }
}

private let packageManifest = """
    [extension]
    name = "marks"
    version = "1.0.0"
    format = "1.0"
    description = "d"
    license = "MIT"

    [[kinds]]
    kind = "mark"
    container = false
    inline_text = true
    attrs = []

    [[inline_span]]
    kind = "mark"
    open = "=="
    close = "=="
    html = "<mark>{children}</mark>"

    """

/// Runs every contract check, reporting one `ok - name` or
/// `FAIL - name: why` line per check through `log`.
///
/// - Returns: How many checks ran and how many failed.
public func runContract(log: @escaping (String) -> Void) -> (checks: Int, failures: Int) {
    var checks = 0
    var failures = 0
    func run(_ name: String, _ body: () throws -> Void) {
        checks += 1
        do {
            try body()
            log("ok - \(name)")
        } catch {
            failures += 1
            log("FAIL - \(name): \(error)")
        }
    }

    run("version is nonempty") {
        try require(!zmarkVersion().isEmpty, "zmarkVersion() is empty")
    }

    run("heading renders byte for byte") {
        try requireEqual(try renderHTML("# hi\n"), "<h1>hi</h1>\n", "html")
    }

    run("empty document renders empty") {
        try requireEqual(try renderHTML(""), "", "html")
    }

    run("NUL byte becomes a replacement character") {
        try requireEqual(
            try renderHTML("a\u{0}b\n"), "<p>a\u{FFFD}b</p>\n", "html")
    }

    run("gfm bundle enables strikethrough") {
        let options = try ZMarkOptions()
        try options.enable(builtin: "gfm")
        try requireEqual(
            try renderHTML("~~gone~~\n", options: options),
            "<p><del>gone</del></p>\n", "html")
    }

    run("gfm table renders byte for byte") {
        let options = try ZMarkOptions()
        try options.enable(builtin: "gfm")
        let source = "| a | b |\n| --- | --- |\n| 1 | 2 |\n"
        try require(source.utf8.count == 34, "source is 34 bytes")
        try requireEqual(
            try renderHTML(source, options: options),
            "<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n"
                + "</thead>\n<tbody>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n"
                + "</tbody>\n</table>\n",
            "html")
    }

    run("unknown extension is rejected with valid names") {
        let options = try ZMarkOptions()
        do {
            _ = try options.enable(builtin: "nope")
            throw ContractFailure(description: "no error thrown")
        } catch let error as ZMarkError {
            try require(
                error.message.contains("valid names"),
                "rejection lists the valid names: \(error.message)")
        }
    }

    run("strikethrough enables alone") {
        let options = try ZMarkOptions()
        try options.enable(builtin: "strikethrough")
        try requireEqual(
            try renderHTML("~~gone~~\n", options: options),
            "<p><del>gone</del></p>\n", "html")
    }

    run("document outlives options and renders twice") {
        let source = "~~x~~ [text][missing]\n"
        let document: ZMarkDocument
        do {
            let options = try ZMarkOptions()
            try options.enable(builtin: "strikethrough")
            document = try ZMarkDocument(source, options: options)
        }
        // The options object is released at the end of the do block, before
        // the document renders: the document keeps its own copy of the
        // options.
        let html = try document.html()
        try requireEqual(html, "<p><del>x</del> [text][missing]</p>\n", "html")
        try requireEqual(try document.html(), html, "second render")
    }

    run("problems name the missing reference with a span") {
        let options = try ZMarkOptions()
        try options.enable(builtin: "strikethrough")
        let source = "~~x~~ [text][missing]\n"
        let document = try ZMarkDocument(source, options: options)
        let problems = try document.problems()
        try require(!problems.isEmpty, "at least one problem")
        var sawMissing = false
        for problem in problems {
            let sourceLength = source.utf8.count
            try require(problem.start < problem.end, "span is non-empty")
            try require(problem.end <= sourceLength, "span is inside the source")
            if problem.message.contains("missing") {
                sawMissing = true
            }
        }
        try require(sawMissing, "a problem names the missing reference")
    }

    // ---------------------------------------------------------------------------
    // Host extensions: the tier-3 surface, registered through the C ABI's
    // `zmark_host_vtable` with Swift closures bridged by trampolines.
    // ---------------------------------------------------------------------------

    run("host extension renders a fenced block through the hooks") {
        let ext = ZMarkHostExtension(
            name: "notes",
            kinds: [ZMarkKindSpec(name: "note", container: true, attributes: ["class"])])
        ext.hooks.blockStartLook = { line, _, _ in line.hasPrefix(":::") }
        ext.hooks.blockStart = { line, _, _, _ in
            line.dropFirst(3).trimmingCharacters(in: .whitespaces) == "note"
                ? ZMarkStart(
                    kind: "note", action: .wholeLine,
                    attributes: [ZMarkAttribute(name: "class", value: .text("tip"))])
                : nil
        }
        ext.hooks.blockContinue = { line, _, _, _ in
            line.trimmingCharacters(in: .whitespaces) == ":::"
                ? ZMarkContinue.closeLine
                : ZMarkContinue.keep(columns: 0)
        }
        ext.hooks.render = { kind, attributes, children in
            guard kind == "note", attributes == [ZMarkAttribute(name: "class", value: .text("tip"))]
            else { return nil }
            return "<aside class=\"tip\">\(children)</aside>\n"
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML(":::note\nhello *world*\n:::\n", options: options),
            "<aside class=\"tip\"><p>hello <em>world</em></p>\n</aside>\n",
            "the render hook owns the block's output with its children inside")
    }

    run("host block close owns the whole output") {
        let ext = ZMarkHostExtension(
            name: "signs", kinds: [ZMarkKindSpec(name: "sign", container: true)])
        ext.hooks.blockStart = { line, _, _, _ in
            line.hasPrefix("%%%")
                ? ZMarkStart(kind: "sign", action: .wholeLine)
                : nil
        }
        ext.hooks.blockContinue = { line, _, _, _ in
            line.hasPrefix("%%%")
                ? ZMarkContinue.closeLine
                : ZMarkContinue.keep(columns: 0)
        }
        ext.hooks.blockClose = { "<hr class=\"sign\">\n" }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("%%%\nhidden\n%%%\n", options: options),
            "<hr class=\"sign\">\n",
            "the close hook's HTML is the whole output; the children render nowhere")
    }

    run("host claim renders through the override") {
        let ext = ZMarkHostExtension(name: "todos")
        ext.hooks.blockStartLook = { line, _, _ in line.hasPrefix("TODO: ") }
        ext.hooks.blockStart = { line, _, _, _ in
            line.hasPrefix("TODO: ")
                ? ZMarkStart(
                    kind: "", action: .claim(6),
                    attributes: [ZMarkAttribute(name: "data-todo", value: .boolean(true))])
                : nil
        }
        ext.hooks.renderOverride = { _, _, childCount, child in
            var html = "<div class=\"todo\">"
            for index in 0..<childCount {
                guard let piece = child(index) else { break }
                html += piece
            }
            return html + "</div>"
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("- TODO: buy milk\n", options: options),
            "<ul>\n<div class=\"todo\">buy milk</div></ul>\n",
            "the claimed item renders only through the override")
    }

    run("host claim convenience omits kind and consumes UTF-8 bytes") {
        let ext = ZMarkHostExtension(name: "check-claim")
        ext.hooks.blockStart = { line, _, _, _ in
            line.hasPrefix("✓ ")
                ? ZMarkStart.claim(
                    4,
                    attributes: [ZMarkAttribute(name: "data-checked", value: .boolean(true))])
                : nil
        }
        ext.hooks.renderOverride = { kind, attributes, childCount, child in
            guard kind == "item",
                attributes == [ZMarkAttribute(name: "data-checked", value: .boolean(true))]
            else { return nil }
            var html = "<li class=\"checked\">"
            for index in 0..<childCount {
                guard let piece = child(index) else { break }
                html += piece
            }
            return html + "</li>\n"
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("- ✓ rest\n", options: options),
            "<ul>\n<li class=\"checked\">rest</li>\n</ul>\n",
            "claim(4) consumes the 3-byte checkmark plus space without needing kind")
    }

    run("host inline trigger tags and renders a run") {
        let ext = ZMarkHostExtension(
            name: "marks",
            kinds: [ZMarkKindSpec(name: "mark", inlineText: true)],
            triggers: ["="])
        ext.hooks.inlineTrigger = { _, _ in ZMarkInline.delimiter(kind: "mark") }
        ext.hooks.render = { kind, _, children in
            kind == "mark" ? "<mark>\(children)</mark>" : nil
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("a ==bold== b\n", options: options),
            "<p>a <mark>bold</mark> b</p>\n",
            "the paired runs wrapped their content through the hook")
        try requireEqual(
            try renderHTML("a ==x b\n", options: options),
            "<p>a ==x b</p>\n",
            "an unclosed run stays literal text")
    }

    run("host bracket claims an unmatched group") {
        let ext = ZMarkHostExtension(
            name: "refs",
            kinds: [ZMarkKindSpec(name: "note-ref", inlineText: true)])
        ext.hooks.inlineBracket = { content in
            content == "note"
                ? ZMarkInline.node(kind: "note-ref", end: .max, attributes: [])
                : nil
        }
        ext.hooks.render = { kind, _, children in
            kind == "note-ref" ? "<a class=\"note-ref\">\(children)</a>" : nil
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("see [note] here\n", options: options),
            "<p>see <a class=\"note-ref\">note</a> here</p>\n",
            "the unmatched bracket group rendered through the claim")
    }

    run("host post-process rewrites text but not code") {
        let ext = ZMarkHostExtension(name: "zones")
        ext.hooks.postProcess = { text in
            text.replacingOccurrences(of: "GMT", with: "UTC")
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("Time GMT, see `GMT` code\n\n    GMT in code\n", options: options),
            "<p>Time UTC, see <code>GMT</code> code</p>\n"
                + "<pre><code>GMT in code\n</code></pre>\n",
            "text nodes are offered; code is not")
    }

    run("one host extension uses every generic hook") {
        // Decision 0061: a trigger claims a whole span, renderKind renders
        // core and extension kinds or declines, the begin and suffix hooks
        // bracket every render, and the extension claims a front matter
        // delimiter. Trigger offsets count UTF-8 bytes, as `line.utf8` does.
        var collected: [String] = []
        var spans: [String] = []
        let source = "+++\na = 1\n+++\nHi {{user}} [a](x.md) [b](y.html) {{site}}\n"
        let ext = ZMarkHostExtension(
            name: "site",
            kinds: [ZMarkKindSpec(name: "variable", attributes: ["name"])],
            triggers: ["{"],
            frontMatter: "+++",
            renderKinds: ["variable", "link"])
        ext.hooks.inlineTrigger = { line, pos in
            let rest = Array(line.utf8)[pos...]
            guard rest.starts(with: Array("{{".utf8)) else { return nil }
            var at = rest.startIndex + 2
            while at + 1 < rest.endIndex {
                if rest[at] == UInt8(ascii: "}") && rest[at + 1] == UInt8(ascii: "}") {
                    let name = String(decoding: rest[(rest.startIndex + 2)..<at], as: UTF8.self)
                    return ZMarkInline.node(
                        kind: "variable", end: UInt32(at + 2 - rest.startIndex),
                        attributes: [ZMarkAttribute(name: "name", value: .text(name))])
                }
                at += 1
            }
            return nil
        }
        ext.hooks.renderKind = { kind, attributes, children, span in
            // The span counts UTF-8 bytes into the rendered source.
            let bytes = Array(source.utf8)
            if span.upperBound <= bytes.count {
                spans.append(String(decoding: bytes[span], as: UTF8.self))
            }
            let text = { (name: String) -> String? in
                for attribute in attributes where attribute.name == name {
                    if case .text(let value) = attribute.value { return value }
                }
                return nil
            }
            if kind == "variable", let name = text("name") {
                collected.append(name)
                return "<var>\(name)</var>"
            }
            if kind == "link", let destination = text("destination"),
               destination.hasSuffix(".md") {
                let page = destination.dropLast(3)
                return "<a href=\"/p/\(page)\">" + children.map { $0.html }.joined() + "</a>"
            }
            return nil
        }
        ext.hooks.beginRender = { collected.removeAll() }
        ext.hooks.documentSuffix = {
            collected.isEmpty ? nil : "<!-- \(collected.count) -->\n"
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        let expected = "<p>Hi <var>user</var> <a href=\"/p/x\">a</a> <a href=\"y.html\">b</a> "
            + "<var>site</var></p>\n<!-- 2 -->\n"
        try requireEqual(try renderHTML(source, options: options), expected, "the first render")
        try requireEqual(try renderHTML(source, options: options), expected, "a second render")
        try requireEqual(
            spans,
            ["{{user}}", "[a](x.md)", "[b](y.html)", "{{site}}"]
                + ["{{user}}", "[a](x.md)", "[b](y.html)", "{{site}}"],
            "renderKind gets each node's span in UTF-8 bytes")
        try requireEqual(
            try renderHTML("plain {x}\n", options: options), "<p>plain {x}</p>\n",
            "the suffix declines when nothing was collected")
    }

    run("slots are filled after the render, and a hook renders another document") {
        // Decision 0081: a code span renders as `n/` and a slot the fill
        // hook gives the total, which only the end of the render knows;
        // an `/embed` paragraph renders another document with options
        // of its own from inside the hook.
        var count = 0
        let ext = ZMarkHostExtension(name: "count", renderKinds: ["code_span", "paragraph"])
        ext.hooks.renderKind = { kind, _, children, _ in
            if kind == "code_span" {
                count += 1
                return "\(count)/\u{0}of\u{0}"
            }
            if kind == "paragraph", children.count == 1, children[0].html == "/embed" {
                let inner = try ZMarkOptions()
                try inner.enable(builtin: "strikethrough")
                return "<section>" + (try renderHTML("~~x~~\n", options: inner)) + "</section>\n"
            }
            return nil
        }
        ext.hooks.beginRender = { count = 0 }
        ext.hooks.fillSlot = { key in key == "of" ? String(count) : nil }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        try requireEqual(
            try renderHTML("`a` `b`\n\n/embed\n\n`c`\n", options: options),
            "<p>1/3 2/3</p>\n<section><p><del>x</del></p>\n</section>\n<p>3/3</p>\n",
            "slots and a nested render")
    }

    run("heading and footnote ids take a prefix") {
        let options = try ZMarkOptions()
        try options.enable(builtin: "heading_identifiers")
        try options.enable(builtin: "footnotes")
        try options.setOption("id_prefix", ofExtension: "heading_identifiers",
                              to: .string("user-content-"))
        try options.setOption("id_prefix", ofExtension: "footnotes", to: .string("user-content-"))
        let html = try renderHTML("# Hi\n\nA[^1]\n\n[^1]: n\n", options: options)
        try require(html.contains("<h1 id=\"user-content-hi\">"), html)
        try require(html.contains("href=\"#user-content-fn-1\""), html)
    }

    run("a failing host hook declines and surfaces through problems") {
        let ext = ZMarkHostExtension(name: "boom")
        ext.hooks.postProcess = { _ in
            throw ContractFailure(description: "host callback exploded")
        }
        let options = try ZMarkOptions()
        try ext.register(on: options)
        let document = try ZMarkDocument("hello GMT\n", options: options)
        try requireEqual(try document.html(), "<p>hello GMT</p>\n", "the failed hook declined")
        let problems = try document.problems()
        try requireEqual(problems.count, 1, "one latched problem")
        try requireEqual(
            problems[0].message,
            "extension 'boom': the post-process hook failed with status -1",
            "the latched C-path message surfaces")
    }

    run("host extension validation rejects bad declared data") {
        func rejects(_ make: () -> ZMarkHostExtension, _ within: String) throws {
            do {
                try make().register(on: ZMarkOptions())
                throw ContractFailure(description: "no error thrown for \(within)")
            } catch let error as ZMarkError {
                try require(
                    error.message.contains(within),
                    "'\(error.message)' mentions \(within)")
            }
        }
        try rejects({ ZMarkHostExtension(name: "Bad Name") }, "host extension:")
        try rejects({ ZMarkHostExtension(name: "tables") }, "reserved")
        try rejects(
            { ZMarkHostExtension(name: "ok", kinds: [ZMarkKindSpec(name: "Nope")]) },
            "host extension kind \"Nope\":")
        try rejects(
            {
                ZMarkHostExtension(
                    name: "ok",
                    kinds: [ZMarkKindSpec(name: "fine", attributes: ["bad name"])])
            },
            "attribute \"bad name\":")
        try rejects(
            { ZMarkHostExtension(name: "ok", triggers: [String](repeating: "=", count: 33)) },
            "host extension triggers:")
    }

    run("a duplicate host extension name is rejected") {
        let options = try ZMarkOptions()
        try ZMarkHostExtension(name: "dup").register(on: options)
        do {
            try ZMarkHostExtension(name: "dup").register(on: options)
            throw ContractFailure(description: "no error thrown for the duplicate")
        } catch let error as ZMarkError {
            try require(
                error.message.contains("already registered"),
                "'\(error.message)' names the duplicate")
        }
    }

    run("the raw HTML policy applies") {
        let options = try ZMarkOptions()
        try options.setRawHTML(.escape)
        try requireEqual(
            try renderHTML("<b>x</b>\n", options: options),
            "<p>&lt;b&gt;x&lt;/b&gt;</p>\n", "escape")
        try options.setRawHTML(.omit)
        try requireEqual(
            try renderHTML("<b>x</b>\n", options: options),
            "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n", "omit")
    }

    run("the safe preset omits raw HTML and limits nesting") {
        let options = try ZMarkOptions.safe()
        try requireEqual(
            try renderHTML("<b>x</b>\n", options: options),
            "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n", "safe")
        try options.setMaxNesting(1)
        try requireEqual(
            try renderHTML("> > x\n", options: options),
            "<blockquote>\n<p>&gt; x</p>\n</blockquote>\n", "nesting")
    }

    run("a source over the input limit throws") {
        let options = try ZMarkOptions()
        try options.setMaxInputBytes(4)
        do {
            _ = try renderHTML("hello", options: options)
            throw ContractFailure(description: "no error thrown for the size limit")
        } catch let error as ZMarkError {
            try require(
                error.status == 8,  // ZMARK_ERR_TOO_LARGE in zmark.h
                "status \(String(describing: error.status)) is ZMARK_ERR_TOO_LARGE")
            try require(
                error.message.contains("over the limit of 4 bytes"),
                "'\(error.message)' names the limit")
        }
        do {
            _ = try ZMarkDocument("hello", options: options)
            throw ContractFailure(description: "the parse did not throw")
        } catch let error as ZMarkError {
            try require(error.status == nil, "a refused parse carries no status")
            try require(error.message.contains("over the limit"), "'\(error.message)' names the limit")
        }
    }

    // Portable extensions (decision 0059): a declarative package from
    // memory, extension options reaching a host extension's init hook, and
    // the incremental class a host extension declares.

    run("a package from memory renders") {
        let options = try ZMarkOptions()
        try options.enable(packageManifest: packageManifest, spec: "# marks\n")
        try requireEqual(
            try renderHTML("a ==b==\n", options: options),
            "<p>a <mark>b</mark></p>\n", "html")
        do {
            try options.enable(packageManifest: packageManifest, spec: "# marks\n")
            throw ContractFailure(description: "a second load did not throw")
        } catch let error as ZMarkError {
            try require(
                error.message.contains("already registered"),
                "'\(error.message)' names the duplicate")
        }
    }

    run("extension options reach the init hook") {
        var label = ""
        let ext = ZMarkHostExtension(
            name: "labels",
            options: [ZMarkOptionDeclaration(name: "label", defaultValue: .string("bar"))],
            incremental: .blockLocalPass)
        ext.hooks.initHook = { options in
            if case .string(let text)? = options["label"] { label = text }
        }
        ext.hooks.postProcess = { text in text.replacingOccurrences(of: "foo", with: label) }
        let options = try ZMarkOptions()
        try options.enableHost(ext)
        try requireEqual(try renderHTML("foo\n", options: options), "<p>bar</p>\n", "default")
        try options.setOption("label", ofExtension: "labels", to: .string("qux"))
        try requireEqual(try renderHTML("foo\n", options: options), "<p>qux</p>\n", "value set")
        do {
            try options.setOption("label", ofExtension: "labels", to: .bool(true))
            throw ContractFailure(description: "a value of another type did not throw")
        } catch let error as ZMarkError {
            try require(
                error.message.contains("is a string"), "'\(error.message)' names the type")
        }
    }

    run("every output format renders through a document and in one call") {
        let source = "# Hi\n\n*a*  b\n"
        let document = try ZMarkDocument(source)
        try requireEqual(try document.commonMark(), "# Hi\n\n*a*  b\n", "commonmark")
        let tree = try document.json()
        try require(tree.hasPrefix("{") && !tree.contains("\n"), "compact json: \(tree)")
        try require(try document.json(pretty: true).contains("\n  "), "pretty json is indented")
        try require(try document.mdast().hasPrefix("{\"type\":\"root\""), "mdast root")
        for format in ZMarkFormat.allCases {
            try requireEqual(
                try render(source, as: format), try document.render(format), "\(format)")
        }
        try requireEqual(try document.render(.html), try document.html(), "html")
        try requireEqual(ZMarkFormat.json.rawValue, 1, "format tags match ZMARK_FORMAT_JSON")
    }

    run("an update renders like a fresh parse and reports its spans") {
        let first = try ZMarkDocument("one\n\ntwo\n")
        try requireEqual(try first.changedSpans(), [], "a fresh parse changed nothing")
        let updated = try first.update("one\n\ntwo more\n")
        let fresh = try ZMarkDocument("one\n\ntwo more\n")
        try requireEqual(try updated.html(), try fresh.html(), "html")
        try requireEqual(try updated.json(), try fresh.json(), "json")
        let spans = try updated.changedSpans()
        try require(!spans.isEmpty && spans.allSatisfy { $0.upperBound <= 14 }, "spans \(spans)")
    }

    run("an update in place matches a copying update") {
        let document = try ZMarkDocument("one\n\ntwo\n")
        let updated = try ZMarkDocument("one\n\ntwo\n").update("one\n\ntwo more\n")
        try document.updateInPlace("one\n\ntwo more\n")
        try requireEqual(try document.html(), try updated.html(), "html")
        try requireEqual(try document.changedSpans(), try updated.changedSpans(), "spans")
        let options = try ZMarkOptions()
        try options.setMaxInputBytes(8)
        let limited = try ZMarkDocument("hey\n", options: options)
        var refused = false
        do { try limited.updateInPlace("far too long\n") } catch { refused = true }
        try require(refused, "a source over the limit is refused")
        try requireEqual(try limited.html(), "<p>hey</p>\n", "the refused update changed nothing")
    }

    run("a highlighter highlights fenced code") {
        let options = try ZMarkOptions()
        try options.setHighlighter { code, language in
            if language == "boom" { throw ContractFailure(description: "boom") }
            return language == "swift" ? "<b>\(code)</b>" : nil
        }
        try requireEqual(
            try renderHTML("```swift\nlet a\n```\n\n```text\n<x>\n```\n", options: options),
            "<pre><code class=\"language-swift\"><b>let a\n</b></code></pre>\n"
                + "<pre><code class=\"language-text\">&lt;x&gt;\n</code></pre>\n",
            "highlighted")
        let failing = try ZMarkDocument("```boom\nx\n```\n", options: options)
        try requireEqual(
            try failing.html(), "<pre><code class=\"language-boom\">x\n</code></pre>\n",
            "a throwing highlighter renders plain code")
        try require(
            try failing.problems().contains { $0.message.contains("highlighter") },
            "the failure is a problem")
        // "let a\n" is 6 bytes: a budget of 5 keeps the block plain.
        try options.setMaxHighlightBytes(5)
        try requireEqual(
            try renderHTML("```swift\nlet a\n```\n", options: options),
            "<pre><code class=\"language-swift\">let a\n</code></pre>\n",
            "a block over the highlight budget is plain")
    }

    run("the built-in highlighter highlights fenced code") {
        let options = try ZMarkOptions()
        try options.enableHighlighting()
        let html = try renderHTML("```rust\nfn main() {}\n```\n", options: options)
        try require(html.contains("<span"), "highlighted: \(html)")
    }

    run("a refused host extension leaves the options usable") {
        let options = try ZMarkOptions()
        try options.enableHost(ZMarkHostExtension(name: "twice"))
        do {
            try options.enableHost(ZMarkHostExtension(name: "twice"))
            throw ContractFailure(description: "a duplicate name did not throw")
        } catch let error as ZMarkError {
            try require(error.message.contains("already registered"), error.message)
        }
        try requireEqual(try renderHTML("x\n", options: options), "<p>x</p>\n", "still renders")
    }

    run("IncrementalDoc supports UTF-8/UTF-16 eager edits, splices, lazy viewport, snapshot/restore, and rollback") {
        func applyReport(_ html: String, _ report: ZMarkEagerEditReport) -> String {
            var bytes = Array(html.utf8)
            if let fp = report.footerPatch {
                bytes.replaceSubrange(fp.oldHtmlRange, with: fp.newHtml.utf8)
            }
            for sp in report.patches.reversed() {
                bytes.replaceSubrange(sp.oldHtmlRange, with: sp.newHtml.utf8)
            }
            return String(decoding: bytes, as: UTF8.self)
        }

        let options = try ZMarkOptions()
        try options.enable(builtin: "gfm")
        try options.enable(builtin: "footnotes")
        try options.enable(builtin: "heading_identifiers")

        let initial = "# Intro\n\nHi 😀 [link][r] and note[^1].\n\n[r]: https://example.com/1\n\n[^1]: Footnote one.\n"
        let doc = try ZMarkIncrementalDoc(initial, options: options)
        try requireEqual(try doc.revision(), 0, "initial revision")
        var running = try doc.html()
        try requireEqual(running, try renderHTML(initial, options: options), "initial html")

        let snap0 = try doc.snapshot()
        try requireEqual(try snap0.revision(), 0, "snapshot revision")

        // UTF-16 edit replacing astral emoji 😀 (2 UTF-16 units after "# Intro\n\nHi ", 12 units).
        let rep1 = try doc.applyEditUtf16(start: 12, end: 14, inserted: "🚀!")
        try requireEqual(rep1.baseRevision, 0, "rep1 baseRevision")
        try requireEqual(rep1.newRevision, 1, "rep1 newRevision")
        try requireEqual(try doc.revision(), 1, "revision after edit 1")
        running = applyReport(running, rep1)
        let after1 = initial.replacingOccurrences(of: "😀", with: "🚀!")
        try requireEqual(running, try doc.html(), "splices match full html")
        try requireEqual(running, try renderHTML(after1, options: options), "matches renderHTML")

        // Surrogate split at UTF-16 offset 13 must throw and leave revision unchanged.
        var surrogateRejected = false
        do {
            _ = try doc.applyEditUtf16(start: 13, end: 14, inserted: "x")
        } catch {
            surrogateRejected = true
        }
        try require(surrogateRejected, "surrogate split rejected")
        try requireEqual(try doc.revision(), 1, "revision unchanged after rollback")

        // Byte edit updating footnote body triggers footerPatch.
        let oldFn = "Footnote one."
        let fnStart = after1.utf8.distance(
            from: after1.startIndex, to: after1.range(of: oldFn)!.lowerBound)
        let rep2 = try doc.applyEdit(
            start: fnStart, end: fnStart + oldFn.utf8.count, inserted: "Footnote two.")
        try require(rep2.footerPatch != nil, "footerPatch emitted")
        running = applyReport(running, rep2)
        let after2 = after1.replacingOccurrences(of: oldFn, with: "Footnote two.")
        try requireEqual(running, try doc.html(), "footer patch matches full html")
        try requireEqual(running, try renderHTML(after2, options: options), "after2 matches renderHTML")

        // Lazy edit + renderBlockRange + problems.
        let lazy = try doc.applyEditLazy(start: 0, end: 7, inserted: "# Title [x][missing]")
        try requireEqual(lazy.newRevision, 3, "lazy revision")
        let vp = try doc.renderBlockRange(start: 0, end: 1)
        try require(vp.contains("Title"), "viewport rendered heading: \(vp)")
        let probs = try doc.problems()
        try requireEqual(probs.count, 1, "one missing ref problem")
        try require(probs[0].message.contains("missing"), probs[0].message)

        // Lazy UTF-16 edit clearing the broken ref.
        let lazy2 = try doc.applyEditUtf16Lazy(start: 0, end: 20, inserted: "# Intro")
        try requireEqual(lazy2.newRevision, 4, "lazy2 revision")
        try requireEqual(try doc.problems(), [], "problems cleared")

        // Foreign snapshot rejected without mutating doc.
        let other = try ZMarkIncrementalDoc("other\n", options: options)
        let foreign = try other.snapshot()
        var foreignRejected = false
        do {
            try doc.restore(foreign)
        } catch {
            foreignRejected = true
        }
        try require(foreignRejected, "foreign snapshot rejected")
        try requireEqual(try doc.revision(), 4, "revision unchanged after foreign snapshot")

        // Valid restore advances revision monotonically and restores rev-0 HTML.
        try doc.restore(snap0)
        try requireEqual(try doc.revision(), 5, "restore advances revision")
        try requireEqual(try doc.html(), try renderHTML(initial, options: options), "restored html")
    }

    run("IncrementalDoc drains and isolates highlighter and host extension errors") {
        let hlOptions = try ZMarkOptions()
        try hlOptions.setHighlighter { code, language in
            if language == "boom" { throw ContractFailure(description: "swift-hl-boom") }
            return language == "swift" ? "<b>\(code)</b>" : nil
        }
        let badSrc = "```boom\nx\n```\n"
        let hlBad = try ZMarkIncrementalDoc(badSrc, options: hlOptions)
        try requireEqual(try hlBad.problems(), [], "lazy open before html()")
        try requireEqual(
            try hlBad.html(), "<pre><code class=\"language-boom\">x\n</code></pre>\n",
            "throwing highlighter renders plain code")
        let hlProbs = try hlBad.problems()
        try requireEqual(hlProbs.count, 1, "one highlighter problem")
        try require(hlProbs[0].message.contains("highlighter"), hlProbs[0].message)
        let hlSnap = try hlBad.snapshot()

        // Sibling doc sharing hlOptions stays clean.
        let hlClean = try ZMarkIncrementalDoc("```swift\ny\n```\n", options: hlOptions)
        try requireEqual(
            try hlClean.html(), "<pre><code class=\"language-swift\"><b>y\n</b></code></pre>\n",
            "clean sibling highlighted")
        try requireEqual(try hlClean.problems(), [], "clean sibling has no problems")

        // Eager edit clears the error; restore brings it back.
        _ = try hlBad.applyEdit(start: 0, end: badSrc.utf8.count, inserted: "plain\n")
        try requireEqual(try hlBad.problems(), [], "error cleared on edit")
        try hlBad.restore(hlSnap)
        try requireEqual(try hlBad.problems().count, 1, "error restored on snapshot restore")

        // Failing host extension drains and isolates across sibling docs.
        let hostOptions = try ZMarkOptions()
        let hostExt = ZMarkHostExtension(name: "swift-fail")
        hostExt.hooks.postProcess = { text in
            if text.contains("fail") { throw ContractFailure(description: "swift-ext-boom") }
            return nil
        }
        try hostOptions.enableHost(hostExt)
        let hostBad = try ZMarkIncrementalDoc("ok\n\nfail\n", options: hostOptions)
        let hostProbs = try hostBad.problems()
        try requireEqual(hostProbs.count, 1, "one host extension problem")
        try require(hostProbs[0].message.contains("swift-fail"), hostProbs[0].message)

        let hostClean = try ZMarkIncrementalDoc("ok\n\nfine\n", options: hostOptions)
        try requireEqual(try hostClean.html(), "<p>ok</p>\n<p>fine</p>\n", "clean host sibling html")
        try requireEqual(try hostClean.problems(), [], "clean host sibling has no problems")
    }

    return (checks, failures)
}
