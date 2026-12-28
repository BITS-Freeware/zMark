#ifndef ZMARK_H
#define ZMARK_H

/* Generated with cbindgen:0.29.0 */

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * The major version of the library this header belongs to. The C ABI
 * is stable within a major version (decision 0069): a program built
 * against this header runs against any library with the same major
 * version and the same or a later minor version. Compare it with
 * `zmark_version_major()` at run time to check the library loaded.
 */
#define ZMARK_VERSION_MAJOR 0

/**
 * The minor version of the library this header belongs to. A minor
 * version adds to the ABI and never changes what was there.
 */
#define ZMARK_VERSION_MINOR 3

/**
 * The patch version of the library this header belongs to.
 */
#define ZMARK_VERSION_PATCH 0

/**
 * The raw HTML policy `allow`: raw HTML passes through byte for byte,
 * as the specification requires. The default.
 */
#define ZMARK_RAW_HTML_ALLOW 0

/**
 * The raw HTML policy `escape`: raw HTML renders as visible text.
 */
#define ZMARK_RAW_HTML_ESCAPE 1

/**
 * The raw HTML policy `omit`: raw HTML is replaced by
 * `<!-- raw HTML omitted -->`.
 */
#define ZMARK_RAW_HTML_OMIT 2

/**
 * Output format: the HTML the renderer produces, safety policy and
 * highlighter applied.
 */
#define ZMARK_FORMAT_HTML 0

/**
 * Output format: the JSON tree format, `zmark/tree@1`.
 */
#define ZMARK_FORMAT_JSON 1

/**
 * Output format: the mdast (unist) export as JSON.
 */
#define ZMARK_FORMAT_MDAST 2

/**
 * Output format: normalized Markdown from the `CommonMark` writer, as
 * `zmark format` prints it.
 */
#define ZMARK_FORMAT_COMMONMARK 3

/**
 * Render flag: indent the JSON and mdast output. The HTML and
 * `CommonMark` formats ignore it.
 */
#define ZMARK_RENDER_PRETTY 1

/**
 * `block-start`: open with the whole line consumed.
 */
#define ZMARK_START_WHOLE_LINE 0

/**
 * `block-start`: seek past the content, open, keep the rest of the
 * line after `columns` columns as the block's first paragraph.
 */
#define ZMARK_START_COLUMNS 1

/**
 * `block-start`: seek to the content, open, keep the whole rest of
 * the line as the block's first paragraph.
 */
#define ZMARK_START_REST 2

/**
 * `block-start`: the task-list pattern — consume `columns` bytes,
 * claim the deepest plain container, open nothing.
 */
#define ZMARK_START_CLAIM 3

/**
 * `block-continue`: consume `columns` more columns and keep going.
 */
#define ZMARK_CONTINUE_KEEP 0

/**
 * `block-continue`: close the block and consume the line whole.
 */
#define ZMARK_CONTINUE_CLOSE_LINE 1

/**
 * Inline: leave the bytes as text.
 *
 * A C-surface value only: the Rust side declines by returning `None`.
 */
#define ZMARK_INLINE_LITERAL 0

/**
 * Inline: tag the scanned run with the decision's kind.
 */
#define ZMARK_INLINE_DELIMITER 1

/**
 * Inline: claim the bracket group's content as a node.
 */
#define ZMARK_INLINE_NODE 2

/**
 * Inline (`inline-trigger` only): open a bracket whose content
 * becomes a node's children.
 */
#define ZMARK_INLINE_BRACKET 3

/**
 * A hook outcome: no HTML, no decision, decline.
 *
 * A C-surface value only: the Rust side declines by returning `None`.
 */
#define ZMARK_OUT_NONE 0

/**
 * A hook outcome: the HTML in `html` applies.
 */
#define ZMARK_OUT_HTML 1

/**
 * Attribute tag: `text` carries a string value.
 */
#define ZMARK_ATTR_STR 0

/**
 * Attribute tag: `number` carries an integer value.
 */
#define ZMARK_ATTR_INT 1

/**
 * Attribute tag: `number` carries a boolean value (zero or non-zero).
 */
#define ZMARK_ATTR_BOOL 2

/**
 * Option type tag: `string` carries the value.
 */
#define ZMARK_OPTION_STRING 0

/**
 * Option type tag: `boolean` carries the value (zero or non-zero).
 */
#define ZMARK_OPTION_BOOL 1

/**
 * Option type tag: `number` carries the value.
 */
#define ZMARK_OPTION_NUMBER 2

/**
 * Incremental class: every update takes a full parse. The default.
 */
#define ZMARK_INCREMENTAL_FULL_PARSE 0

/**
 * Incremental class: the hooks keep no state from one top-level
 * block to the next and `post-process` is absent.
 */
#define ZMARK_INCREMENTAL_BLOCK_LOCAL 1

/**
 * Incremental class: as block-local, and `post-process` rewrites each
 * text node from that text alone.
 */
#define ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS 2

/**
 * The outcome of an FFI call.
 *
 * Every fallible entry point returns this; anything but `ZMARK_OK`
 * leaves the output argument untouched and reports one line into the
 * caller's error buffer.
 */
enum zmark_status
#ifdef __cplusplus
  : int32_t
#endif // __cplusplus
 {
  /**
   * The call succeeded.
   */
  ZMARK_OK = 0,
  /**
   * A required pointer argument was null.
   */
  ZMARK_ERR_NULL = 1,
  /**
   * The input bytes are not valid UTF-8; the error buffer names the
   * byte offset.
   */
  ZMARK_ERR_UTF8 = 2,
  /**
   * The extension name is not one the engine knows; the error buffer
   * lists the valid names.
   */
  ZMARK_ERR_UNKNOWN_EXT = 3,
  /**
   * Renderer output would have contained an interior NUL byte, which
   * the engine never produces; this is an internal invariant failure.
   */
  ZMARK_ERR_OUTPUT = 4,
  /**
   * The engine panicked; the panic was caught at the boundary and the
   * error buffer carries the message. This is always an engine bug.
   */
  ZMARK_ERR_PANIC = 5,
  /**
   * A host extension's declared data broke the manifest's rules; the
   * error buffer carries the reason and nothing was registered.
   */
  ZMARK_ERR_INVALID = 6,
  /**
   * The operation exists in the API but this build lacks the engine
   * behind it (the wasm build has no syntax highlighter; decision
   * 0044). Nothing happened.
   */
  ZMARK_ERR_UNSUPPORTED = 7,
  /**
   * The source is longer than the options' input limit
   * (`zmark_options_set_max_input_bytes`); nothing was parsed.
   */
  ZMARK_ERR_TOO_LARGE = 8,
};
#ifndef __cplusplus
typedef int32_t zmark_status;
#endif // __cplusplus

/**
 * A parsed document, owning the source it was parsed from.
 *
 * The document borrows its text from the input, so the handle keeps
 * a private copy of the input alive (decision 0028). Release with
 * `zmark_document_free`; every pointer borrowed from the handle —
 * problem lists, problem messages, and changed spans — is invalid
 * afterwards and after `zmark_update_in_place`.
 */
typedef struct zmark_document zmark_document;

/**
 * A persistent incremental Markdown document handle.
 *
 * Created with `zmark_incremental_create` and released with
 * `zmark_incremental_free`. Unlike `zmark_document`, this handle stores
 * its source partitioned across persistent B-tree pages and supports
 * delta edits, exact HTML splice reports, lazy viewport rendering, and
 * `O(1)` snapshots.
 *
 * Calls on a `zmark_incremental_doc` handle are not reentrant: calling
 * any `zmark_incremental_*` query or mutation on the same handle from a
 * host extension or highlighter callback fails with `ZMARK_ERR_INVALID`
 * (or returns null with an error for `zmark_incremental_snapshot`).
 * Calling `zmark_incremental_free` reentrantly on the same thread defers
 * destruction until the active outer call exits and causes that outer
 * call to fail with `ZMARK_ERR_INVALID` without writing `out`.
 *
 * Borrowed views handed out by `zmark_incremental_apply_edit*` and
 * `zmark_incremental_problems` stay valid until the next mutating call on
 * the handle (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`)
 * or `zmark_incremental_free`.
 */
typedef struct zmark_incremental_doc zmark_incremental_doc;

/**
 * An `O(1)` persistent snapshot of a `zmark_incremental_doc`.
 *
 * Created with `zmark_incremental_snapshot` and released with
 * `zmark_incremental_snapshot_free`. May outlive the document that created
 * it, and can be restored only into that same document lineage.
 */
typedef struct zmark_snapshot zmark_snapshot;

/**
 * The parse options: which built-in extensions are registered.
 *
 * Created with `zmark_options_create`, configured with
 * `zmark_options_enable_builtin`, released with `zmark_options_free`.
 * Passing null where one is expected parses plain `CommonMark`.
 */
typedef struct zmark_options zmark_options;

/**
 * Frees a host's context once nothing in the engine refers to it.
 */
typedef void (*zmark_free_ctx)(void *ctx);

/**
 * A borrowed byte span. The engine fills spans it passes to a hook;
 * the host fills spans it hands back, and the engine reads them
 * before the call returns.
 */
typedef struct zmark_span {
  /**
   * The bytes, borrowed for the call. Null with `len == 0` is an
   * empty span.
   */
  const uint8_t *data;
  /**
   * The span's length in bytes.
   */
  size_t len;
} zmark_span;

/**
 * One declared kind: a name, its two shape flags and the attribute
 * names the kind carries.
 */
typedef struct zmark_kind_decl {
  /**
   * The kind's name.
   */
  struct zmark_span kind;
  /**
   * Non-zero when the kind opens a block that holds blocks.
   */
  int32_t container;
  /**
   * Non-zero when the kind may hold inline text.
   */
  int32_t inline_text;
  /**
   * The kind's attribute names.
   */
  const struct zmark_span *attrs;
  /**
   * The number of attribute names.
   */
  size_t attrs_len;
} zmark_kind_decl;

/**
 * One extension option: a name and a typed value. A host extension's
 * vtable declares its options with these (the value is the default),
 * `zmark_options_set_option` sets one, and the `init` hook receives
 * every declared option's value for the parse.
 */
typedef struct zmark_option_value {
  /**
   * The option's name.
   */
  struct zmark_span name;
  /**
   * `ZMARK_OPTION_STRING`, `ZMARK_OPTION_BOOL` or
   * `ZMARK_OPTION_NUMBER`.
   */
  int32_t tag;
  /**
   * The value of a string option.
   */
  struct zmark_span string;
  /**
   * The value of a boolean option: zero or non-zero.
   */
  int32_t boolean;
  /**
   * The value of a number option.
   */
  double number;
} zmark_option_value;

/**
 * `init`: called once per parse before any other hook, with the
 * value of every option the vtable declares, in declaration order
 * (the default, or the value `zmark_options_set_option` set). The
 * values are borrowed for the call. Negative return rejects the
 * parse — the extension latches and declines. Another parse with the
 * same extension may begin before this one ends, on another thread or
 * from inside a hook: state behind `ctx` must keep them apart.
 */
typedef int32_t (*zmark_hook_init)(void *ctx,
                                   const struct zmark_option_value *options,
                                   size_t options_len);

/**
 * `block-start-look`: whether the extension would start a block on
 * this line. Returns `1` for yes, `0` for no, negative for failure.
 */
typedef int32_t (*zmark_hook_look)(void *ctx,
                                   const uint8_t *line,
                                   size_t line_len,
                                   int32_t indented,
                                   uint32_t column);

/**
 * One attribute: a name and a typed value. The value's shape follows
 * `tag`: [`ZMARK_ATTR_STR`] reads `text`, [`ZMARK_ATTR_INT`] reads
 * `number`, [`ZMARK_ATTR_BOOL`] reads `number` as zero or non-zero.
 * Unused fields stay zero/null.
 */
typedef struct zmark_attr {
  /**
   * The attribute's name.
   */
  struct zmark_span name;
  /**
   * Which field carries the value: [`ZMARK_ATTR_STR`],
   * [`ZMARK_ATTR_INT`] or [`ZMARK_ATTR_BOOL`].
   */
  int32_t tag;
  /**
   * The value for the integer and boolean tags.
   */
  int64_t number;
  /**
   * The value for the string tag.
   */
  struct zmark_span text;
} zmark_attr;

/**
 * A `block-start` decision. The `tag` picks both the consume and how
 * the other fields read:
 *
 * * [`ZMARK_START_WHOLE_LINE`] — open with the whole line consumed;
 *   `kind` and the attributes apply.
 * * [`ZMARK_START_COLUMNS`] — seek `columns` columns past the
 *   content and open, leaving the rest of the line as the block's
 *   first paragraph; `kind`, `columns` and the attributes apply.
 * * [`ZMARK_START_REST`] — seek to the content and open, leaving
 *   the whole rest of the line as the block's first paragraph; `kind`
 *   and the attributes apply.
 * * [`ZMARK_START_CLAIM`] — the task-list pattern: consume `columns`
 *   bytes off the line, claim the deepest plain container with the
 *   attributes, and open nothing; `columns` and the attributes apply,
 *   `kind` is ignored.
 */
typedef struct zmark_start_decision {
  /**
   * Which consume the decision names.
   */
  int32_t tag;
  /**
   * The extension kind to open; ignored for the claim tag.
   */
  struct zmark_span kind;
  /**
   * The attributes to set on the opened or claimed node.
   */
  const struct zmark_attr *attrs;
  /**
   * The number of attributes.
   */
  size_t attrs_len;
  /**
   * The columns to seek for [`ZMARK_START_COLUMNS`], or the bytes
   * to consume for [`ZMARK_START_CLAIM`].
   */
  uint32_t columns;
} zmark_start_decision;

/**
 * `block-start`: writes a `zmark_start_decision` into `out` and
 * returns `1`, returns `0` to decline, or returns negative on
 * failure. `container_kind` is `None` for the document and plain
 * containers, `"paragraph"` for an open paragraph, the open block's
 * kind for an extension block — the same values tier 2 passes.
 */
typedef int32_t (*zmark_hook_start)(void *ctx,
                                    const uint8_t *line,
                                    size_t line_len,
                                    int32_t indented,
                                    uint32_t column,
                                    const uint8_t *container_kind,
                                    size_t container_kind_len,
                                    struct zmark_start_decision *out);

/**
 * A `block-continue` decision: [`ZMARK_CONTINUE_KEEP`] consumes the
 * line's remaining columns as `columns` names (`u32::MAX` for every
 * remaining column, `0` for none) and keeps the block open;
 * [`ZMARK_CONTINUE_CLOSE_LINE`] closes the block and consumes the
 * line whole.
 */
typedef struct zmark_continue_decision {
  /**
   * Which continue the decision names.
   */
  int32_t tag;
  /**
   * The columns to consume for the keep tag.
   */
  uint32_t columns;
} zmark_continue_decision;

/**
 * `block-continue`: writes a `zmark_continue_decision` into `out`
 * and returns `1`, returns `0` to close, or returns negative on
 * failure.
 */
typedef int32_t (*zmark_hook_continue)(void *ctx,
                                       const uint8_t *line,
                                       size_t line_len,
                                       int32_t indented,
                                       uint32_t column,
                                       int32_t blank,
                                       struct zmark_continue_decision *out);

/**
 * A rendering a hook supplies: [`ZMARK_OUT_HTML`] with `html` set,
 * or [`ZMARK_OUT_NONE`] to decline.
 */
typedef struct zmark_rendered {
  /**
   * Which outcome the hook chose.
   */
  int32_t tag;
  /**
   * The HTML, for the [`ZMARK_OUT_HTML`] tag.
   */
  struct zmark_span html;
} zmark_rendered;

/**
 * `block-close`: writes a `zmark_rendered` into `out` and returns
 * `1`, returns `0` to keep the node with its children rendered as a
 * plain container renders them, or returns negative on failure.
 */
typedef int32_t (*zmark_hook_close)(void *ctx, struct zmark_rendered *out);

/**
 * An inline decision. The `tag` picks the action:
 *
 * * [`ZMARK_INLINE_LITERAL`] — leave the bytes as text.
 * * [`ZMARK_INLINE_DELIMITER`] — tag the run at the cursor with
 *   `kind` (the `inline-trigger` hook only).
 * * [`ZMARK_INLINE_NODE`] — from the `inline-bracket` hook, claim the
 *   bracket group's content as an inline node of `kind`, keeping up to
 *   `end` bytes of it as the node's children; from the
 *   `inline-trigger` hook, claim the `end` bytes from the cursor (at
 *   least the trigger byte, at most the rest of the line) as one
 *   inline node of `kind` with no children, the attributes carrying
 *   what the span holds (decision 0061).
 * * [`ZMARK_INLINE_BRACKET`] — from the `inline-trigger` hook, take
 *   the `end` bytes from the cursor, which must end with `[`, as the
 *   marker of a bracket: the content up to its matching `]`, across
 *   line breaks, becomes the children of one inline node of `kind`
 *   (decision 0082). A marker never closed stays text.
 */
typedef struct zmark_inline_decision {
  /**
   * Which action the decision names.
   */
  int32_t tag;
  /**
   * The extension kind for the delimiter and node tags.
   */
  struct zmark_span kind;
  /**
   * For the node tag: the content length to keep from a bracket
   * group (the whole group when it reaches past the content), or the
   * span length to claim from a trigger. For the bracket tag: the
   * marker's length.
   */
  uint32_t end;
  /**
   * The typed attributes for the node tag, read as
   * `zmark_attr` describes; null with zero length for none. Ignored
   * for the other tags.
   */
  const struct zmark_attr *attrs;
  /**
   * The attribute count; zero when `attrs` is null.
   */
  size_t attrs_len;
} zmark_inline_decision;

/**
 * `inline-trigger`: called for the registered trigger bytes only.
 * Writes a `zmark_inline_decision` into `out` and returns `1`,
 * returns `0` to leave the byte as text, or returns negative on
 * failure. `line` is the active trigger window around the cursor: the
 * whole line when it is 4 KiB or shorter, and on a longer line every
 * whole character within 2 KiB of the trigger byte on each side, and
 * never more than 4 KiB on either side. `pos` is the cursor's byte
 * offset in that window. `line_id` is the same for every call that
 * shares the active window and never repeats for this extension once
 * the window moves, so a host that copies `line` into its own string
 * type can copy it once per window; the `line` pointer itself is valid
 * for the call only.
 */
typedef int32_t (*zmark_hook_trigger)(void *ctx,
                                      const uint8_t *line,
                                      size_t line_len,
                                      uint32_t pos,
                                      uint64_t line_id,
                                      struct zmark_inline_decision *out);

/**
 * `inline-bracket`: called for `[`…`]` groups that matched no link,
 * with the group's content as text. Writes a
 * `zmark_inline_decision` into `out` and returns `1`, returns `0`
 * to leave the group as text, or returns negative on failure.
 */
typedef int32_t (*zmark_hook_bracket)(void *ctx,
                                      const uint8_t *content,
                                      size_t content_len,
                                      struct zmark_inline_decision *out);

/**
 * `post-process`: rewrites one text node's contents. Writes the
 * replacement into `out` and returns `1`, returns `0` to leave the
 * text unchanged, or returns negative on failure.
 */
typedef int32_t (*zmark_hook_post_process)(void *ctx,
                                           const uint8_t *text,
                                           size_t text_len,
                                           struct zmark_span *out);

/**
 * `render`: renders one extension node whole. `attrs` arrive with
 * their typed tags; the children's rendered HTML arrives
 * concatenated. Writes a `zmark_rendered` into `out` and returns
 * `1`, returns `0` for the neutral result — the node renders
 * nothing — or returns negative on failure.
 */
typedef int32_t (*zmark_hook_render)(void *ctx,
                                     const uint8_t *kind,
                                     size_t kind_len,
                                     const struct zmark_attr *attrs,
                                     size_t attrs_len,
                                     const uint8_t *children_html,
                                     size_t children_html_len,
                                     struct zmark_rendered *out);

/**
 * The engine-provided fetch a render-override hook pulls children
 * with. `index` counts from zero up to the child count the hook was
 * handed; the engine writes the child's HTML into `out`. Returns `0`
 * when the child was delivered, negative when `index` is past the
 * last child, which is how the host stops.
 */
typedef int32_t (*zmark_child_fetch)(void *ctx, uint32_t index, struct zmark_span *out);

/**
 * `render_override`: renders one claimed core node. The children
 * were pre-rendered with the built-in conventions before the call;
 * the hook pulls child `i`'s HTML by calling `fetch` with `i` and
 * `fetch_ctx`, in order, as many times as it wants. Writes a
 * `zmark_rendered` into `out` and returns `1`, returns `0` to
 * leave the node's output empty — a claimed node renders only
 * through its override, so a decline renders nothing — or returns
 * negative on failure.
 */
typedef int32_t (*zmark_hook_render_override)(void *ctx,
                                              const uint8_t *kind,
                                              size_t kind_len,
                                              const struct zmark_attr *attrs,
                                              size_t attrs_len,
                                              uint32_t n_children,
                                              zmark_child_fetch fetch,
                                              void *fetch_ctx,
                                              struct zmark_rendered *out);

/**
 * One child a `render-kind` hook sees: the child's kind (a core kind
 * name such as `paragraph` or `text`, or an extension's kind) and its
 * HTML as the engine renders it. Both spans are borrowed for the call.
 */
typedef struct zmark_child {
  /**
   * The child's kind.
   */
  struct zmark_span kind;
  /**
   * The child's rendered HTML.
   */
  struct zmark_span html;
} zmark_child;

/**
 * `render-kind`: renders one node of a kind the extension listed in
 * `render_kinds` (decision 0061). `attrs` arrive typed: the node's own
 * data first (a link's `destination`, a heading's `level`, raw HTML's
 * `literal`), then the attributes a claim or its extension set.
 * `children` holds each child's kind and HTML. `source_start` and
 * `source_end` are the node's span in the parsed source, in bytes
 * (decision 0081): a heading's text as written, `#` run included, is
 * the source between them. Writes a `zmark_rendered` into `out` and
 * returns `1` to render, returns `0` to decline — the node then
 * renders as it would without the hook — or returns negative on
 * failure.
 */
typedef int32_t (*zmark_hook_render_kind)(void *ctx,
                                          const uint8_t *kind,
                                          size_t kind_len,
                                          const struct zmark_attr *attrs,
                                          size_t attrs_len,
                                          const struct zmark_child *children,
                                          size_t children_len,
                                          size_t source_start,
                                          size_t source_end,
                                          struct zmark_rendered *out);

/**
 * `begin-render`: called once at the start of every render, before
 * any node renders, so the host can start what it collects during a
 * render. A render on another thread, or one a hook starts, may run
 * before this one ends: what `ctx` collects is kept per render.
 * Returns `0`, or negative on failure.
 */
typedef int32_t (*zmark_hook_begin_render)(void *ctx);

/**
 * `document-suffix`: called once at the end of every render; HTML it
 * writes into `out` (with `1` returned) follows the document's last
 * block, the way footnote definitions follow the document. Returns
 * `0` to add nothing, or negative on failure.
 */
typedef int32_t (*zmark_hook_document_suffix)(void *ctx, struct zmark_rendered *out);

/**
 * `fill-slot`: fills one slot a render hook left in its output — the
 * byte `0`, the key, the byte `0` — once the render is over and every
 * document suffix is written (decision 0081). Writes the slot's HTML
 * into `out` and returns `1`, returns `0` to let the next extension
 * fill it (a slot no extension fills renders as nothing), or returns
 * negative on failure.
 */
typedef int32_t (*zmark_hook_fill_slot)(void *ctx,
                                        const uint8_t *key,
                                        size_t key_len,
                                        struct zmark_rendered *out);

/**
 * The tier-3 vtable: the declared data plus one function pointer per
 * hook, every hook optional. A `None` hook declines.
 *
 * The declared data is read and copied during
 * [`HostExtension::from_vtable`]; the host may free it afterwards.
 * The context pointer and the function pointers must stay valid for
 * as long as the extension does.
 *
 * A later minor release may append hooks; `struct_size` tells the
 * engine which ones the host's header had (decision 0069). Zero every
 * field before filling it in, as `= {0}` or `memset` does in C, so a
 * hook left out declines.
 */
typedef struct zmark_host_vtable {
  /**
   * `sizeof(zmark_host_vtable)` as the host's header declares it.
   * The engine reads the fields that size covers and treats the
   * rest as zero.
   */
  size_t struct_size;
  /**
   * The host's context, the first argument of every hook.
   */
  void *ctx;
  /**
   * Called with the context when the last engine-side reference to
   * the extension drops. Optional.
   */
  zmark_free_ctx free_ctx;
  /**
   * The extension's name.
   */
  struct zmark_span name;
  /**
   * The declared kinds.
   */
  const struct zmark_kind_decl *kinds;
  /**
   * The number of declared kinds.
   */
  size_t kinds_len;
  /**
   * The inline trigger bytes to register.
   */
  const uint8_t *triggers;
  /**
   * The number of trigger bytes.
   */
  size_t triggers_len;
  /**
   * The declared options, each with its default value. At most 32,
   * names matching `[a-z][a-z0-9_-]*`, each declared once.
   */
  const struct zmark_option_value *options;
  /**
   * The number of declared options.
   */
  size_t options_len;
  /**
   * How incremental updates may treat the extension:
   * `ZMARK_INCREMENTAL_FULL_PARSE` (zero, the safe default),
   * `ZMARK_INCREMENTAL_BLOCK_LOCAL` or
   * `ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS`. A block-local class is a
   * promise: a wrong one makes updates disagree with a full parse.
   */
  int32_t incremental;
  /**
   * The `init` hook, or null.
   */
  zmark_hook_init init;
  /**
   * The `block-start-look` hook, or null.
   */
  zmark_hook_look block_start_look;
  /**
   * The `block-start` hook, or null.
   */
  zmark_hook_start block_start;
  /**
   * The `block-continue` hook, or null.
   */
  zmark_hook_continue block_continue;
  /**
   * The `block-close` hook, or null.
   */
  zmark_hook_close block_close;
  /**
   * The `inline-trigger` hook, or null.
   */
  zmark_hook_trigger inline_trigger;
  /**
   * The `inline-bracket` hook, or null.
   */
  zmark_hook_bracket inline_bracket;
  /**
   * The `post-process` hook, or null.
   */
  zmark_hook_post_process post_process;
  /**
   * The `render` hook, or null.
   */
  zmark_hook_render render;
  /**
   * The `render_override` hook, or null.
   */
  zmark_hook_render_override render_override;
  /**
   * The front matter delimiter the extension claims, such as `---`
   * or `+++`; an empty span claims none. Validated as the built-in
   * front matter extension's delimiter is: 1-16 printable ASCII
   * bytes.
   */
  struct zmark_span front_matter_delimiter;
  /**
   * The node kinds the `render_kind` hook renders: core kind names
   * or other extensions' kinds.
   */
  const struct zmark_span *render_kinds;
  /**
   * The number of render kinds.
   */
  size_t render_kinds_len;
  /**
   * The `render_kind` hook, or null.
   */
  zmark_hook_render_kind render_kind;
  /**
   * The `begin_render` hook, or null.
   */
  zmark_hook_begin_render begin_render;
  /**
   * The `document_suffix` hook, or null.
   */
  zmark_hook_document_suffix document_suffix;
  /**
   * The `fill_slot` hook, or null.
   */
  zmark_hook_fill_slot fill_slot;
} zmark_host_vtable;

/**
 * An owned UTF-8 string the engine handed out.
 *
 * `data` is always non-null and NUL-terminated; `len` counts the bytes
 * without the terminator. The caller owns the string and releases it
 * with `zmark_string_free`; mutating the bytes is allowed as long as
 * the NUL terminator stays in place.
 */
typedef struct zmark_string {
  /**
   * The bytes, NUL-terminated. Not null even when `len` is zero.
   */
  char *data;
  /**
   * The number of bytes before the terminator.
   */
  size_t len;
} zmark_string;

/**
 * One problem the parse noticed in its source.
 *
 * `message` points into memory the document handle owns: it stays
 * valid until that handle is updated with `zmark_update_in_place` or
 * freed.
 */
typedef struct zmark_problem {
  /**
   * What the problem is, as one line, UTF-8, not NUL-terminated.
   */
  const char *message;
  /**
   * The length of `message` in bytes.
   */
  size_t message_len;
  /**
   * The span's start, as a byte offset into the source.
   */
  size_t start;
  /**
   * The span's end, exclusive, as a byte offset into the source.
   */
  size_t end;
} zmark_problem;

/**
 * A list of problems, borrowed from the document that produced it.
 *
 * `items` is null only when `len` is zero. The memory belongs to the
 * `zmark_document`; it stays valid until that handle is updated with
 * `zmark_update_in_place` or freed.
 */
typedef struct zmark_problem_list {
  /**
   * The problems, in document order.
   */
  const struct zmark_problem *items;
  /**
   * How many problems the list holds.
   */
  size_t len;
} zmark_problem_list;

/**
 * One changed span a `zmark_update` reported, in new-source
 * coordinates.
 */
typedef struct zmark_change {
  /**
   * The span's start, as a byte offset into the new source.
   */
  size_t start;
  /**
   * The span's end, exclusive, as a byte offset into the new source.
   */
  size_t end;
} zmark_change;

/**
 * A list of changed spans, borrowed from the document the update
 * produced.
 *
 * `items` is null only when `len` is zero. The memory belongs to the
 * `zmark_document`; it stays valid until that handle is updated with
 * `zmark_update_in_place` or freed. An update whose sources were
 * identical reports an empty list unless it fell back to a full parse
 * (for example under `Incremental::FullParse` extensions or an
 * exhausted reference budget).
 */
typedef struct zmark_change_list {
  /**
   * The spans, in source order.
   */
  const struct zmark_change *items;
  /**
   * How many spans the list holds.
   */
  size_t len;
} zmark_change_list;

/**
 * The C highlight callback: highlights `code` as `language`. Writes the
 * inner HTML of the block's `<code>` element into `out` and returns
 * `1`, returns `0` to decline (the block renders as plain code), or
 * returns negative on failure (the block renders as plain code and the
 * document's problems report it). The span the hook writes is read
 * before the call returns, so it may point into a buffer the host
 * reuses.
 */
typedef int32_t (*zmark_highlight)(void *ctx,
                                   const uint8_t *code,
                                   size_t code_len,
                                   const uint8_t *language,
                                   size_t language_len,
                                   struct zmark_span *out);

/**
 * A code highlighter the host supplies through the C ABI.
 *
 * `highlight` is required. `free_ctx`, when set, runs once with `ctx`
 * when the engine drops its last reference to the highlighter: when
 * the options and every document parsed with them are freed, or when
 * another highlighter replaces it on those options.
 *
 * A later minor release may append callbacks; `struct_size` tells the
 * engine which ones the host's header had (decision 0069). Zero every
 * field before filling it in, as `= {0}` or `memset` does in C.
 */
typedef struct zmark_highlighter {
  /**
   * `sizeof(zmark_highlighter)` as the host's header declares it.
   * The engine reads the fields that size covers and treats the
   * rest as zero.
   */
  size_t struct_size;
  /**
   * The host's context pointer, passed to every call.
   */
  void *ctx;
  /**
   * The highlight callback: highlights `code` as `language`. Writes
   * the inner HTML of the block's `<code>` element into `out` and
   * returns `1`, returns `0` to decline (the block renders as plain
   * code), or returns negative on failure (the block renders as
   * plain code and the document's problems report it). The span is
   * read before the call returns.
   */
  zmark_highlight highlight;
  /**
   * Releases `ctx`; may be null.
   */
  zmark_free_ctx free_ctx;
} zmark_highlighter;

/**
 * One exact HTML replacement slice produced by an eager incremental edit.
 *
 * `old_html_start..old_html_end` is a half-open UTF-8 byte range in
 * `base_revision`'s full rendered HTML, matching the UTF-8 byte sequence
 * in `new_html[..new_html_len]`. `source_start..source_end` is a UTF-8
 * byte range in `new_revision`, and `source_utf16_start..source_utf16_end`
 * is the corresponding UTF-16 code-unit range.
 *
 * `new_html` borrows from the `zmark_incremental_doc` handle that produced
 * the report: it is UTF-8, not NUL-terminated, may be null when
 * `new_html_len` is zero, and stays valid until the next mutating call on
 * that handle (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`)
 * or `zmark_incremental_free`.
 */
typedef struct zmark_html_splice {
  /**
   * Start UTF-8 byte offset in `base_revision`'s full rendered HTML.
   */
  size_t old_html_start;
  /**
   * End UTF-8 byte offset (exclusive) in `base_revision`'s full rendered HTML.
   */
  size_t old_html_end;
  /**
   * Replacement HTML bytes (UTF-8, not NUL-terminated; may be null when `new_html_len == 0`).
   */
  const char *new_html;
  /**
   * Byte length of `new_html`.
   */
  size_t new_html_len;
  /**
   * Start top-level block index in `base_revision`.
   */
  size_t old_block_start;
  /**
   * End top-level block index (exclusive) in `base_revision`.
   */
  size_t old_block_end;
  /**
   * Start top-level block index in `new_revision`.
   */
  size_t new_block_start;
  /**
   * End top-level block index (exclusive) in `new_revision`.
   */
  size_t new_block_end;
  /**
   * Source start UTF-8 byte offset in `new_revision`.
   */
  size_t source_start;
  /**
   * Source end UTF-8 byte offset (exclusive) in `new_revision`.
   */
  size_t source_end;
  /**
   * Source start UTF-16 code-unit offset in `new_revision`.
   */
  size_t source_utf16_start;
  /**
   * Source end UTF-16 code-unit offset (exclusive) in `new_revision`.
   */
  size_t source_utf16_end;
} zmark_html_splice;

/**
 * Report returned by `zmark_incremental_apply_edit` and
 * `zmark_incremental_apply_edit_utf16`.
 *
 * `patches`, `changed_spans`, and every `new_html` pointer inside
 * `patches` and `footer_patch` borrow from the `zmark_incremental_doc`
 * handle and stay valid until the next mutating call on that handle
 * (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`) or
 * `zmark_incremental_free`.
 *
 * Apply `footer_patch` first (when `has_footer_patch != 0`), then apply
 * `patches` in reverse order (`patches_len - 1` down to `0`).
 *
 * Zero the struct and set `struct_size` to `sizeof(zmark_eager_edit_report)`
 * before the call. A later minor release may append fields; the
 * engine writes only the `struct_size` bytes the host declared and
 * sets `struct_size` to the bytes it wrote, so a host built against
 * a newer header than the library can tell which fields it filled.
 */
typedef struct zmark_eager_edit_report {
  /**
   * Size of this struct as the host's header declares it, set by
   * the host before the call; the engine sets it to the bytes it
   * wrote.
   */
  size_t struct_size;
  /**
   * Revision whose full HTML `patches` and `footer_patch` index into.
   */
  uint64_t base_revision;
  /**
   * Revision after this edit.
   */
  uint64_t new_revision;
  /**
   * Sorted, non-overlapping body HTML splices (null when `patches_len == 0`).
   */
  const struct zmark_html_splice *patches;
  /**
   * Number of entries in `patches`.
   */
  size_t patches_len;
  /**
   * Non-zero when `footer_patch` carries a footnote footer splice.
   */
  int32_t has_footer_patch;
  /**
   * Non-zero when this edit ran the conservative full-parse / full-render path.
   */
  int32_t fell_back_to_full;
  /**
   * Footer HTML splice; valid only when `has_footer_patch != 0`.
   */
  struct zmark_html_splice footer_patch;
  /**
   * Changed source spans in new-document byte coordinates (null when `changed_spans_len == 0`).
   */
  const struct zmark_change *changed_spans;
  /**
   * Number of entries in `changed_spans`.
   */
  size_t changed_spans_len;
} zmark_eager_edit_report;

/**
 * One half-open top-level block index range `[start, end)`.
 */
typedef struct zmark_block_range {
  /**
   * First top-level block index in the range.
   */
  size_t start;
  /**
   * One past the last top-level block index in the range.
   */
  size_t end;
} zmark_block_range;

/**
 * Report returned by `zmark_incremental_apply_edit_lazy` and
 * `zmark_incremental_apply_edit_utf16_lazy`.
 *
 * `dirty_block_ranges` borrows from the `zmark_incremental_doc` handle and
 * stays valid until the next mutating call on that handle
 * (`zmark_incremental_apply_edit*`, `zmark_incremental_restore`) or
 * `zmark_incremental_free`.
 *
 * Zero the struct and set `struct_size` to `sizeof(zmark_lazy_invalidation)`
 * before the call. A later minor release may append fields; the
 * engine writes only the `struct_size` bytes the host declared and
 * sets `struct_size` to the bytes it wrote, so a host built against
 * a newer header than the library can tell which fields it filled.
 */
typedef struct zmark_lazy_invalidation {
  /**
   * Size of this struct as the host's header declares it, set by
   * the host before the call; the engine sets it to the bytes it
   * wrote.
   */
  size_t struct_size;
  /**
   * Revision before this edit.
   */
  uint64_t base_revision;
  /**
   * Revision after this edit.
   */
  uint64_t new_revision;
  /**
   * Start of the replaced top-level block range in `base_revision`.
   */
  size_t old_block_start;
  /**
   * End (exclusive) of the replaced top-level block range in `base_revision`.
   */
  size_t old_block_end;
  /**
   * Start of the replacement top-level block range in `new_revision`.
   */
  size_t new_block_start;
  /**
   * End (exclusive) of the replacement top-level block range in `new_revision`.
   */
  size_t new_block_end;
  /**
   * Sorted, coalesced dirty block ranges in `new_revision` (null when `dirty_block_ranges_len == 0`).
   */
  const struct zmark_block_range *dirty_block_ranges;
  /**
   * Number of entries in `dirty_block_ranges`.
   */
  size_t dirty_block_ranges_len;
  /**
   * Non-zero when the footnote footer is dirty and must be re-rendered.
   */
  int32_t footer_dirty;
  /**
   * Non-zero when this edit ran the conservative full-parse path.
   */
  int32_t fell_back_to_full;
} zmark_lazy_invalidation;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * The version of the engine, as a static NUL-terminated string the
 * caller never frees.
 *
 * # Safety
 * The caller must not free or mutate the returned pointer.
 */
const char *zmark_version(void);

/**
 * The major version of the library loaded, which a program compares
 * with the `ZMARK_VERSION_MAJOR` it was built against: the ABI is
 * stable only within a major version.
 */
uint32_t zmark_version_major(void);

/**
 * The minor version of the library loaded. A program built against a
 * header with a later minor version may call functions this library
 * lacks.
 */
uint32_t zmark_version_minor(void);

/**
 * Creates an empty options handle: plain `CommonMark` until a built-in
 * is enabled.
 */
struct zmark_options *zmark_options_create(void);

/**
 * Creates the options preset for untrusted Markdown: raw HTML
 * omitted (`ZMARK_RAW_HTML_OMIT`) and container nesting limited to
 * 100, with no extension registered and no input size limit. Release
 * it with `zmark_options_free`; it configures like any other handle.
 */
struct zmark_options *zmark_options_create_safe(void);

/**
 * Sets the raw HTML policy: `ZMARK_RAW_HTML_ALLOW`,
 * `ZMARK_RAW_HTML_ESCAPE` or `ZMARK_RAW_HTML_OMIT`. Any other value
 * is rejected with `ZMARK_ERR_INVALID` and changes nothing.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_raw_html(struct zmark_options *options,
                                        int32_t policy,
                                        char *err,
                                        size_t err_cap);

/**
 * Limits container nesting to `depth` block quotes, list items and
 * block-holding extension blocks: a marker past the limit stays text.
 * Unlimited until set.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_max_nesting(struct zmark_options *options,
                                           size_t depth,
                                           char *err,
                                           size_t err_cap);

/**
 * Limits the input to `bytes` bytes: `zmark_parse`, `zmark_update`
 * and `zmark_render_html` refuse a longer source, the first two by
 * returning null and the third with `ZMARK_ERR_TOO_LARGE`. Unlimited
 * until set.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_max_input_bytes(struct zmark_options *options,
                                               size_t bytes,
                                               char *err,
                                               size_t err_cap);

/**
 * Limits highlighting to fenced code of at most `bytes` bytes: a
 * longer block renders as plain code, and neither the built-in
 * highlighter nor a host one set with `zmark_options_set_highlighter`
 * is called for it. Unlimited until set.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_max_highlight_bytes(struct zmark_options *options,
                                                   size_t bytes,
                                                   char *err,
                                                   size_t err_cap);

/**
 * Frees an options handle. Null is accepted and ignored, matching
 * `free(NULL)`. Documents already parsed with it keep working: they
 * hold their own copy of the registration.
 *
 * # Safety
 * `options` must be null or a handle this library handed out that has
 * not been freed yet.
 */
void zmark_options_free(struct zmark_options *options);

/**
 * Registers a built-in extension by name.
 *
 * Names: `tables`, `strikethrough`, `autolink`, `tasklist`,
 * `tagfilter`, `footnotes`, `front_matter`, `heading_identifiers`,
 * `description_lists`, `math`, `wiki_links`, `highlight`,
 * `smart_typography`, and the bundles `gfm` (the five GitHub Flavored Markdown ones) and `all`
 * (every built-in). Enabling an extension
 * that is already registered does nothing, so bundles and single names
 * compose freely. Registration order is run order; a bundle inserts
 * its members in the engine's canonical order.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `name` must be readable for `name_len` bytes for the duration of the
 * call, or null when `name_len` is zero; `err` must be null or
 * writable for `err_cap` bytes.
 */
zmark_status zmark_options_enable_builtin(struct zmark_options *options,
                                          const char *name,
                                          size_t name_len,
                                          char *err,
                                          size_t err_cap);

/**
 * Enables built-in syntax highlighting for fenced code blocks in HTML
 * output on an options handle. Off by default: without this call,
 * every fenced block renders as plain escaped code.
 *
 * The wasm build (`--no-default-features`) has no highlighting
 * engine: the call there reports `ZMARK_ERR_UNSUPPORTED` and the
 * options value is unchanged (decision 0044).
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_enable_highlighting(struct zmark_options *options,
                                               char *err,
                                               size_t err_cap);

/**
 * Registers a host extension (tier 3) from a vtable the caller owns.
 *
 * The vtable's declared data — the name, the kinds and the trigger
 * bytes — is read and copied during the call, so the host may free
 * that memory when the call returns. The context pointer and the
 * function pointers must stay valid for as long as the options value
 * and every document parsed with it. A vtable that breaks the
 * manifest's rules, or whose name is already registered, is rejected
 * with `ZMARK_ERR_INVALID` and the reason in the error buffer, as is
 * a `struct_size` smaller than the 1.0 vtable or one that sets hooks
 * this library does not know; nothing is registered and `free_ctx`
 * has not run, so the host still owns the context. Once registered, `free_ctx` runs once, when the last
 * options value or document holding the extension is freed.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `vtable` must be valid for reads of the `struct_size` bytes it
 * declares for the duration of the call, and its spans must be valid
 * reads; `err` must be null or writable for
 * `err_cap` bytes.
 */
zmark_status zmark_options_enable_host(struct zmark_options *options,
                                       const struct zmark_host_vtable *vtable,
                                       char *err,
                                       size_t err_cap);

/**
 * Loads an extension package from memory and registers it: the text
 * of the package's `extension.toml` and of its `spec.md`, as a host
 * with no file system holds them (decision 0059). Only declarative
 * (tier-1) packages load this way; a tier-2 package runs a
 * WebAssembly component and loads from a directory in the CLI and the
 * Rust loader, and a tier-3 package registers through
 * `zmark_options_enable_host`.
 *
 * A manifest that fails validation, an empty spec, another tier, a
 * name that is already registered or a package that conflicts with a
 * registered extension is rejected with `ZMARK_ERR_INVALID` and the
 * reason in the error buffer; nothing is registered. Both texts are
 * copied, so the caller may free them when the call returns.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `manifest` and `spec` must be readable for their lengths for the
 * duration of the call, or null when the length is zero; `err` must
 * be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_enable_package(struct zmark_options *options,
                                          const char *manifest,
                                          size_t manifest_len,
                                          const char *spec,
                                          size_t spec_len,
                                          char *err,
                                          size_t err_cap);

/**
 * Sets an option of a registered extension (a built-in, such as
 * `footnotes` with its `id_prefix`, a loaded package, or a host
 * extension), replacing any value set before. The value must have the
 * type of the option's declared default. Every parse with these
 * options hands the value to the extension.
 *
 * An unknown extension, an option the extension does not declare or
 * a value of another type is rejected with `ZMARK_ERR_INVALID` and
 * the reason in the error buffer; nothing changes.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `extension` must be readable for `extension_len` bytes; `value`
 * must be a valid read whose spans are valid reads, for the duration
 * of the call; `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_option(struct zmark_options *options,
                                      const char *extension,
                                      size_t extension_len,
                                      const struct zmark_option_value *value,
                                      char *err,
                                      size_t err_cap);

/**
 * Parses a document.
 *
 * `options` may be null for plain `CommonMark`. The bytes must be
 * valid UTF-8; a NUL byte is ordinary content, as in any Markdown
 * source. `data` may be null only when `len` is zero, which parses an
 * empty document. On success the handle owns a copy of the input, so
 * the caller may free `data` as soon as the call returns. On failure
 * null is returned and the error buffer explains why.
 *
 * # Safety
 * `data` must be readable for `len` bytes for the duration of the
 * call, or null when `len` is zero; `err` must be null or writable for
 * `err_cap` bytes.
 */
struct zmark_document *zmark_parse(const struct zmark_options *options,
                                   const char *data,
                                   size_t len,
                                   char *err,
                                   size_t err_cap);

/**
 * Produces the document for `data` given the previous document
 * `previous`, reusing the unchanged blocks of the previous parse where
 * that is provably safe (the incremental engine) and falling back to a
 * full parse otherwise. The result is value-identical to parsing
 * `data` fresh: the same tree, definitions, and problems.
 *
 * `previous` must be a live document this library handed out. The new
 * document keeps the previous document's options — the update call
 * takes no options handle — and holds its own copy of `data`, the only
 * text it borrows; the caller may free the previous handle as soon as
 * the call returns. `zmark_update_in_place` updates a handle without
 * a second one. The changed spans, read with
 * `zmark_document_spans`, are byte ranges of the new source that were
 * reparsed or whose spans moved, for a renderer patching its output; a
 * full-parse fallback reports the whole source, and identical sources
 * report nothing when no full-parse fallback applies.
 *
 * On failure null is returned, the error buffer explains why, and
 * nothing was consumed: `previous` stays live and may be updated
 * again.
 *
 * # Safety
 * `data` must be readable for `len` bytes for the duration of the
 * call, or null when `len` is zero; `previous` must be null or a live
 * handle from `zmark_parse` or `zmark_update`; `err` must be null or
 * writable for `err_cap` bytes.
 */
struct zmark_document *zmark_update(const struct zmark_document *previous,
                                    const char *data,
                                    size_t len,
                                    char *err,
                                    size_t err_cap);

/**
 * Updates `document` to `data` in place: the same document
 * `zmark_update` would return, without a second handle alongside this
 * one. The unchanged blocks move to the new source instead of being
 * copied, so an editor that keeps only the newest document saves the
 * copy, and the free of the old handle, on every edit. The handle
 * keeps its options; its changed spans, read with
 * `zmark_document_spans`, become this update's.
 *
 * The update replaces what the handle held, so every pointer and list
 * read from it before the call (problem lists, problem messages,
 * changed spans) is invalid afterwards, even if the call fails after
 * validating its input; read them again. Strings it returned are the
 * caller's and stay valid.
 *
 * On failure the error buffer explains why and the document keeps its
 * source: a source over the limit is refused before anything changes,
 * and after an engine panic the document is parsed again from its
 * source and its changed spans cover all of it, as after a full-parse
 * fallback.
 *
 * # Safety
 * `data` must be readable for `len` bytes for the duration of the
 * call, or null when `len` is zero; `document` must be null or a live
 * handle from `zmark_parse` or `zmark_update` that no other call uses
 * during this one; `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_update_in_place(struct zmark_document *document,
                                   const char *data,
                                   size_t len,
                                   char *err,
                                   size_t err_cap);

/**
 * Renders a parsed document's HTML into an owned string.
 *
 * The extensions registered on the options the document was parsed
 * with render the node kinds they declared, exactly as in the Rust
 * API. On failure `out` is untouched.
 *
 * # Safety
 * `document` must be a live handle from `zmark_parse`; `out` must be
 * writable; `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_document_html(const struct zmark_document *document,
                                 struct zmark_string *out,
                                 char *err,
                                 size_t err_cap);

/**
 * The document's problems: broken references and similar issues the
 * tree absorbed without changing the output.
 *
 * Errors a host extension hook or a host highlighter latched while
 * rendering follow the parse problems, so read the list after the
 * render to see them. The list borrows from the document; it stays
 * valid until `zmark_update_in_place` or `zmark_document_free`, even
 * after a later `zmark_document_problems` call returns a longer list.
 * An empty list means no problems, not a null pointer.
 *
 * # Safety
 * `document` must be a live handle from `zmark_parse`; `out` must be
 * writable; `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_document_problems(const struct zmark_document *document,
                                     struct zmark_problem_list *out,
                                     char *err,
                                     size_t err_cap);

/**
 * The changed spans a `zmark_update` reported, in new-source
 * coordinates, in source order.
 *
 * The list borrows from the document; it stays valid until
 * `zmark_update_in_place` or `zmark_document_free`. An empty list
 * means the update found the sources identical without falling back
 * to a full parse — not a null pointer. A document from `zmark_parse`
 * reports an empty list.
 *
 * # Safety
 * `document` must be a live handle from `zmark_parse` or
 * `zmark_update`; `out` must be writable; `err` must be null or
 * writable for `err_cap` bytes.
 */
zmark_status zmark_document_spans(const struct zmark_document *document,
                                  struct zmark_change_list *out,
                                  char *err,
                                  size_t err_cap);

/**
 * Frees a document handle and everything it owns: the document, its
 * private copy of the input, and the problem messages. Null is
 * accepted and ignored. Every pointer borrowed from the handle — the
 * problem messages — is invalid afterwards.
 *
 * # Safety
 * `document` must be null or a handle this library handed out that has
 * not been freed yet.
 */
void zmark_document_free(struct zmark_document *document);

/**
 * Parses and renders in one call, without a document handle.
 *
 * The convenient path for callers who only want HTML: on success `out`
 * holds the rendered document and the intermediate tree never leaves
 * this function. Semantics match `zmark_parse` followed by
 * `zmark_document_html`.
 *
 * Sources up to 64 KiB convert in working storage the options handle
 * keeps between calls, so a stream of short documents allocates little
 * after the first. The handle holds the storage the largest of them
 * needed until `zmark_options_free`. Calls on one handle from several
 * threads at once stay safe: a call that finds the storage in use
 * converts without it.
 *
 * # Safety
 * `data` must be readable for `len` bytes for the duration of the
 * call, or null when `len` is zero; `out` must be writable; `err` must
 * be null or writable for `err_cap` bytes.
 */
zmark_status zmark_render_html(const struct zmark_options *options,
                               const char *data,
                               size_t len,
                               struct zmark_string *out,
                               char *err,
                               size_t err_cap);

/**
 * Renders a parsed document in one of the output formats
 * (`ZMARK_FORMAT_*`) into an owned string.
 *
 * `flags` is zero or `ZMARK_RENDER_PRETTY`. The JSON tree and mdast
 * formats return JSON text without a trailing line ending; the
 * `CommonMark` writer's output ends with its own. On failure `out` is
 * untouched.
 *
 * # Safety
 * `document` must be a live handle from `zmark_parse` or
 * `zmark_update`; `out` must be writable; `err` must be null or
 * writable for `err_cap` bytes.
 */
zmark_status zmark_document_render(const struct zmark_document *document,
                                   int32_t format,
                                   uint32_t flags,
                                   struct zmark_string *out,
                                   char *err,
                                   size_t err_cap);

/**
 * Parses and renders in one call, in one of the output formats
 * (`ZMARK_FORMAT_*`), without a document handle. Semantics match
 * `zmark_parse` followed by `zmark_document_render`.
 *
 * # Safety
 * `data` must be readable for `len` bytes for the duration of the
 * call, or null when `len` is zero; `options` must be null or a live
 * handle; `out` must be writable; `err` must be null or writable for
 * `err_cap` bytes.
 */
zmark_status zmark_render(const struct zmark_options *options,
                          const char *data,
                          size_t len,
                          int32_t format,
                          uint32_t flags,
                          struct zmark_string *out,
                          char *err,
                          size_t err_cap);

/**
 * Sets the code highlighter fenced blocks render through, replacing
 * any previous one (`zmark_options_enable_highlighting` included).
 *
 * The engine copies the struct; the callbacks and `ctx` stay the
 * host's, under the contract `zmark_highlighter` states. Documents
 * parsed with these options keep the highlighter alive after the
 * options are freed. A failed callback renders its block as plain
 * code, and the document's problems report the failure. A null
 * `highlight` callback, a `struct_size` smaller than the 1.0 struct,
 * or one that sets callbacks this library does not know is refused
 * with `ZMARK_ERR_INVALID`; on failure nothing is registered and
 * `free_ctx` has not run.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `highlighter` must be valid for reads of the `struct_size` bytes it
 * declares; its callbacks and `ctx` must stay
 * valid as `zmark_highlighter` describes; `err` must be null or
 * writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_highlighter(struct zmark_options *options,
                                           const struct zmark_highlighter *highlighter,
                                           char *err,
                                           size_t err_cap);

/**
 * Frees a string the engine handed out. Null data is accepted and
 * ignored. After the call the string's bytes are invalid.
 *
 * # Safety
 * `value.data` must be null or a pointer one of this library's output
 * entry points handed out, freed exactly once; the allocation must not
 * have been grown or replaced by the caller.
 */
void zmark_string_free(struct zmark_string value);

/**
 * Creates a persistent incremental document from `data[..len]` with
 * strictly lazy HTML (no eager HTML render on open).
 *
 * `options` may be null for plain `CommonMark`. `data` may be null only
 * when `len` is zero. On failure null is returned and `err` explains why.
 * Release the returned handle with `zmark_incremental_free`.
 *
 * # Safety
 * `options` must be null or a live handle from `zmark_options_create`;
 * `data` must be readable for `len` bytes for the duration of the call,
 * or null when `len` is zero; `err` must be null or writable for `err_cap`
 * bytes.
 */
struct zmark_incremental_doc *zmark_incremental_create(const struct zmark_options *options,
                                                       const char *data,
                                                       size_t len,
                                                       char *err,
                                                       size_t err_cap);

/**
 * Frees an incremental document handle and all borrowed views obtained
 * from it. Null is accepted and ignored.
 *
 * Same-thread reentrant `zmark_incremental_free` from a host extension or
 * highlighter callback consumes handle ownership immediately, invalidates
 * the handle, causes the active outer call to fail with
 * `ZMARK_ERR_INVALID` without writing `out` (an explicit exception to the
 * ordinary rollback guarantee), and frees the handle when that outer call
 * exits.
 *
 * # Safety
 * `document` must be null or a live handle from `zmark_incremental_create`
 * that has not been freed yet. Destroying `document` concurrently with
 * another thread's active call (including shared readers such as
 * `zmark_incremental_revision`, `zmark_incremental_problems`, or
 * `zmark_incremental_snapshot`) is undefined behavior and requires
 * external synchronization.
 */
void zmark_incremental_free(struct zmark_incremental_doc *document);

/**
 * Reads the document's current monotonic revision number into `out`.
 *
 * Fails with `ZMARK_ERR_INVALID` and leaves `out` untouched if called
 * reentrantly during an active exclusive operation on `document`.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * is not concurrently freed on another thread; `out` must be writable;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_incremental_revision(const struct zmark_incremental_doc *document,
                                        uint64_t *out,
                                        char *err,
                                        size_t err_cap);

/**
 * Applies a UTF-8 byte-range delta edit `[start, end)` eagerly, replacing
 * that range with `inserted[..inserted_len]`, and writes exact revisioned
 * HTML splices into `out`.
 *
 * On error (`ZMARK_ERR_INVALID`, `ZMARK_ERR_UTF8`, `ZMARK_ERR_TOO_LARGE`,
 * `ZMARK_ERR_OUTPUT`, `ZMARK_ERR_NULL`, or `ZMARK_ERR_PANIC`), the document
 * is rolled back atomically and `out` is untouched — except when a host
 * callback frees `document` reentrantly via `zmark_incremental_free`, in
 * which case handle ownership is consumed immediately, this call returns
 * `ZMARK_ERR_INVALID` without writing `out`, and the handle is freed on
 * exit. Reentrant calls on `document` from a host callback fail with
 * `ZMARK_ERR_INVALID`.
 *
 * On `ZMARK_OK`, all borrowed pointers inside `*out` stay valid until the
 * next mutating call on `document` or `zmark_incremental_free(document)`.
 *
 * Set `out->struct_size` to `sizeof(zmark_eager_edit_report)` first: a
 * `struct_size` smaller than the 1.0 report fails with
 * `ZMARK_ERR_INVALID` before the edit, leaving `document` and `out`
 * unchanged.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * no other call uses during this one (and is not concurrently freed on
 * another thread); `inserted` must be readable for `inserted_len` bytes
 * or null when `inserted_len == 0`; `out` must be readable for its
 * `struct_size` field and writable for the `struct_size` bytes it
 * declares; `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_incremental_apply_edit(struct zmark_incremental_doc *document,
                                          size_t start,
                                          size_t end,
                                          const char *inserted,
                                          size_t inserted_len,
                                          struct zmark_eager_edit_report *out,
                                          char *err,
                                          size_t err_cap);

/**
 * Applies a UTF-16 code-unit delta edit `[start, end)` eagerly, replacing
 * that range with `inserted[..inserted_len]` (UTF-8), and writes exact
 * revisioned HTML splices into `out`.
 *
 * Rejects surrogate-pair splits and out-of-bounds ranges with
 * `ZMARK_ERR_INVALID` and leaves `document` and `out` unchanged. Not
 * reentrant: reentrant calls on `document` from a host callback fail with
 * `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
 * causes this call to fail with `ZMARK_ERR_INVALID` without writing `out`
 * and frees the handle on exit.
 *
 * On `ZMARK_OK`, all borrowed pointers inside `*out` stay valid until the
 * next mutating call on `document` or `zmark_incremental_free(document)`.
 * Set `out->struct_size` as `zmark_incremental_apply_edit` describes.
 *
 * # Safety
 * Same safety contract as `zmark_incremental_apply_edit`.
 */
zmark_status zmark_incremental_apply_edit_utf16(struct zmark_incremental_doc *document,
                                                size_t start,
                                                size_t end,
                                                const char *inserted,
                                                size_t inserted_len,
                                                struct zmark_eager_edit_report *out,
                                                char *err,
                                                size_t err_cap);

/**
 * Applies a UTF-8 byte-range delta edit `[start, end)` lazily (no HTML
 * rendering) and writes the dirty block ranges into `out`.
 *
 * Render visible viewports via `zmark_incremental_render_block_range` or
 * full HTML via `zmark_incremental_html`. On error, `document` and `out`
 * are unchanged, except when a host callback frees `document` reentrantly
 * via `zmark_incremental_free` (which fails with `ZMARK_ERR_INVALID`
 * without writing `out` and frees the handle on exit). Reentrant calls on
 * `document` from a host callback fail with `ZMARK_ERR_INVALID`. On
 * `ZMARK_OK`, `out->dirty_block_ranges` stays valid until the next
 * mutating call on `document` or `zmark_incremental_free`.
 *
 * Set `out->struct_size` to `sizeof(zmark_lazy_invalidation)` first: a
 * `struct_size` smaller than the 1.0 report fails with
 * `ZMARK_ERR_INVALID` before the edit, leaving `document` and `out`
 * unchanged.
 *
 * # Safety
 * Same safety contract as `zmark_incremental_apply_edit`.
 */
zmark_status zmark_incremental_apply_edit_lazy(struct zmark_incremental_doc *document,
                                               size_t start,
                                               size_t end,
                                               const char *inserted,
                                               size_t inserted_len,
                                               struct zmark_lazy_invalidation *out,
                                               char *err,
                                               size_t err_cap);

/**
 * Applies a UTF-16 code-unit delta edit `[start, end)` lazily (no HTML
 * rendering) and writes the dirty block ranges into `out`.
 *
 * Rejects surrogate-pair splits and out-of-bounds ranges with
 * `ZMARK_ERR_INVALID` and leaves `document` and `out` unchanged. Not
 * reentrant: reentrant calls on `document` from a host callback fail with
 * `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
 * fails with `ZMARK_ERR_INVALID` without writing `out` and frees the
 * handle on exit. Set `out->struct_size` as
 * `zmark_incremental_apply_edit_lazy` describes.
 *
 * # Safety
 * Same safety contract as `zmark_incremental_apply_edit`.
 */
zmark_status zmark_incremental_apply_edit_utf16_lazy(struct zmark_incremental_doc *document,
                                                     size_t start,
                                                     size_t end,
                                                     const char *inserted,
                                                     size_t inserted_len,
                                                     struct zmark_lazy_invalidation *out,
                                                     char *err,
                                                     size_t err_cap);

/**
 * Renders only the pages intersecting top-level block range
 * `[block_start, block_end)` on demand into an owned `zmark_string`.
 *
 * Release `out` with `zmark_string_free`. On failure `out` is untouched.
 * Not reentrant: reentrant calls on `document` from a host callback fail
 * with `ZMARK_ERR_INVALID`, and same-thread reentrant
 * `zmark_incremental_free` fails with `ZMARK_ERR_INVALID` without writing
 * `out` and frees the handle on exit.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * no other call uses during this one (and is not concurrently freed on
 * another thread); `out` must be writable; `err` must be null or writable
 * for `err_cap` bytes.
 */
zmark_status zmark_incremental_render_block_range(struct zmark_incremental_doc *document,
                                                  size_t block_start,
                                                  size_t block_end,
                                                  struct zmark_string *out,
                                                  char *err,
                                                  size_t err_cap);

/**
 * Materializes and returns the document's full HTML into an owned
 * `zmark_string`.
 *
 * Release `out` with `zmark_string_free`. On failure `out` is untouched.
 * Not reentrant: reentrant calls on `document` from a host callback fail
 * with `ZMARK_ERR_INVALID`, and same-thread reentrant
 * `zmark_incremental_free` fails with `ZMARK_ERR_INVALID` without writing
 * `out` and frees the handle on exit.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * no other call uses during this one (and is not concurrently freed on
 * another thread); `out` must be writable; `err` must be null or writable
 * for `err_cap` bytes.
 */
zmark_status zmark_incremental_html(struct zmark_incremental_doc *document,
                                    struct zmark_string *out,
                                    char *err,
                                    size_t err_cap);

/**
 * Reads the document's problems in document order.
 *
 * The returned list borrows from `document` and stays valid until the next
 * mutating call on `document` (`zmark_incremental_apply_edit*`,
 * `zmark_incremental_restore`) or `zmark_incremental_free`. Fails with
 * `ZMARK_ERR_INVALID` and leaves `out` untouched if called reentrantly
 * during an active exclusive operation on `document`.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * is not concurrently freed on another thread; `out` must be writable;
 * `err` must be null or writable for `err_cap` bytes.
 */
zmark_status zmark_incremental_problems(const struct zmark_incremental_doc *document,
                                        struct zmark_problem_list *out,
                                        char *err,
                                        size_t err_cap);

/**
 * Takes an `O(1)` persistent snapshot of `document`.
 *
 * Release the returned handle with `zmark_incremental_snapshot_free`.
 * Returns null and writes an explanation to `err` if `document` is null
 * or if called reentrantly during an active exclusive operation on
 * `document`.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * is not concurrently freed on another thread; `err` must be null or
 * writable for `err_cap` bytes.
 */
struct zmark_snapshot *zmark_incremental_snapshot(const struct zmark_incremental_doc *document,
                                                  char *err,
                                                  size_t err_cap);

/**
 * Reads the revision number at which `snapshot` was taken into `out`.
 *
 * # Safety
 * `snapshot` must be a live handle from `zmark_incremental_snapshot`;
 * `out` must be writable; `err` must be null or writable for `err_cap`
 * bytes.
 */
zmark_status zmark_incremental_snapshot_revision(const struct zmark_snapshot *snapshot,
                                                 uint64_t *out,
                                                 char *err,
                                                 size_t err_cap);

/**
 * Frees an incremental snapshot handle. Null is accepted and ignored.
 *
 * # Safety
 * `snapshot` must be null or a live handle from `zmark_incremental_snapshot`
 * that has not been freed yet.
 */
void zmark_incremental_snapshot_free(struct zmark_snapshot *snapshot);

/**
 * Restores `document` to `snapshot`, resyncing global indexes and advancing
 * `document`'s revision monotonically.
 *
 * Rejects snapshots from a different document lineage with
 * `ZMARK_ERR_INVALID` without mutating `document`. Not reentrant:
 * reentrant calls on `document` from a host callback fail with
 * `ZMARK_ERR_INVALID`, and same-thread reentrant `zmark_incremental_free`
 * fails with `ZMARK_ERR_INVALID` and frees the handle on exit. On
 * `ZMARK_OK`, all previously borrowed views from `document` are
 * invalidated.
 *
 * # Safety
 * `document` must be a live handle from `zmark_incremental_create` that
 * no other call uses during this one (and is not concurrently freed on
 * another thread); `snapshot` must be a live handle from
 * `zmark_incremental_snapshot`; `err` must be null or writable for
 * `err_cap` bytes.
 */
zmark_status zmark_incremental_restore(struct zmark_incremental_doc *document,
                                       const struct zmark_snapshot *snapshot,
                                       char *err,
                                       size_t err_cap);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* ZMARK_H */
