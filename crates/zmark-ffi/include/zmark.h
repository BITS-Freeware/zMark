/* Generated with cbindgen:0.29.0 */

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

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
enum zmark_status {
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
typedef int32_t zmark_status;

/**
 * A parsed document, owning the source it was parsed from.
 *
 * The document borrows its text from the input, so the handle keeps
 * a private copy of the input alive (decision 0028). Release with
 * `zmark_document_free`; every pointer borrowed from the handle —
 * the problem messages — is invalid afterwards.
 */
typedef struct zmark_document zmark_document;

/**
 * The parse options: which built-in extensions are registered.
 *
 * Created with `zmark_options_create`, configured with
 * `zmark_options_enable_builtin`, released with `zmark_options_free`.
 * Passing null where one is expected parses plain `CommonMark`.
 */
typedef struct zmark_options zmark_options;

/**
 * A borrowed byte span. The engine fills spans it passes to a hook;
 * the host fills spans it hands back, and the engine reads them
 * before the call returns.
 */
typedef struct ZMarkSpan {
  /**
   * The bytes, borrowed for the call. Null with `len == 0` is an
   * empty span.
   */
  const uint8_t *data;
  /**
   * The span's length in bytes.
   */
  size_t len;
} ZMarkSpan;

/**
 * One declared kind: a name, its two shape flags and the attribute
 * names the kind carries.
 */
typedef struct ZMarkKindDecl {
  /**
   * The kind's name.
   */
  struct ZMarkSpan kind;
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
  const struct ZMarkSpan *attrs;
  /**
   * The number of attribute names.
   */
  size_t attrs_len;
} ZMarkKindDecl;

/**
 * One extension option: a name and a typed value. A host extension's
 * vtable declares its options with these (the value is the default),
 * `zmark_options_set_option` sets one, and the `init` hook receives
 * every declared option's value for the parse.
 */
typedef struct ZMarkOptionValue {
  /**
   * The option's name.
   */
  struct ZMarkSpan name;
  /**
   * `ZMARK_OPTION_STRING`, `ZMARK_OPTION_BOOL` or
   * `ZMARK_OPTION_NUMBER`.
   */
  int32_t tag;
  /**
   * The value of a string option.
   */
  struct ZMarkSpan string;
  /**
   * The value of a boolean option: zero or non-zero.
   */
  int32_t boolean;
  /**
   * The value of a number option.
   */
  double number;
} ZMarkOptionValue;

/**
 * One attribute: a name and a typed value. The value's shape follows
 * `tag`: [`ZMARK_ATTR_STR`] reads `text`, [`ZMARK_ATTR_INT`] reads
 * `number`, [`ZMARK_ATTR_BOOL`] reads `number` as zero or non-zero.
 * Unused fields stay zero/null.
 */
typedef struct ZMarkAttr {
  /**
   * The attribute's name.
   */
  struct ZMarkSpan name;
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
  struct ZMarkSpan text;
} ZMarkAttr;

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
typedef struct ZMarkStartDecision {
  /**
   * Which consume the decision names.
   */
  int32_t tag;
  /**
   * The extension kind to open; ignored for the claim tag.
   */
  struct ZMarkSpan kind;
  /**
   * The attributes to set on the opened or claimed node.
   */
  const struct ZMarkAttr *attrs;
  /**
   * The number of attributes.
   */
  size_t attrs_len;
  /**
   * The columns to seek for [`ZMARK_START_COLUMNS`], or the bytes
   * to consume for [`ZMARK_START_CLAIM`].
   */
  uint32_t columns;
} ZMarkStartDecision;

/**
 * A `block-continue` decision: [`ZMARK_CONTINUE_KEEP`] consumes the
 * line's remaining columns as `columns` names (`u32::MAX` for every
 * remaining column, `0` for none) and keeps the block open;
 * [`ZMARK_CONTINUE_CLOSE_LINE`] closes the block and consumes the
 * line whole.
 */
typedef struct ZMarkContinueDecision {
  /**
   * Which continue the decision names.
   */
  int32_t tag;
  /**
   * The columns to consume for the keep tag.
   */
  uint32_t columns;
} ZMarkContinueDecision;

/**
 * A rendering a hook supplies: [`ZMARK_OUT_HTML`] with `html` set,
 * or [`ZMARK_OUT_NONE`] to decline.
 */
typedef struct ZMarkRendered {
  /**
   * Which outcome the hook chose.
   */
  int32_t tag;
  /**
   * The HTML, for the [`ZMARK_OUT_HTML`] tag.
   */
  struct ZMarkSpan html;
} ZMarkRendered;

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
 */
typedef struct ZMarkInlineDecision {
  /**
   * Which action the decision names.
   */
  int32_t tag;
  /**
   * The extension kind for the delimiter and node tags.
   */
  struct ZMarkSpan kind;
  /**
   * For the node tag: the content length to keep from a bracket
   * group (the whole group when it reaches past the content), or the
   * span length to claim from a trigger.
   */
  uint32_t end;
  /**
   * The typed attributes for the node tag, read as
   * [`ZMarkAttr`] describes; null with zero length for none. Ignored
   * for the other tags.
   */
  const struct ZMarkAttr *attrs;
  /**
   * The attribute count; zero when `attrs` is null.
   */
  size_t attrs_len;
} ZMarkInlineDecision;

/**
 * The engine-provided fetch a render-override hook pulls children
 * with. `index` counts from zero up to the child count the hook was
 * handed; the engine writes the child's HTML into `out`. Returns `0`
 * when the child was delivered, negative when `index` is past the
 * last child, which is how the host stops.
 */
typedef int32_t (*ZMarkChildFetch)(void *ctx, uint32_t index, struct ZMarkSpan *out);

/**
 * One child a `render-kind` hook sees: the child's kind (a core kind
 * name such as `paragraph` or `text`, or an extension's kind) and its
 * HTML as the engine renders it. Both spans are borrowed for the call.
 */
typedef struct ZMarkChild {
  /**
   * The child's kind.
   */
  struct ZMarkSpan kind;
  /**
   * The child's rendered HTML.
   */
  struct ZMarkSpan html;
} ZMarkChild;

/**
 * The tier-3 vtable: the declared data plus one function pointer per
 * hook, every hook optional. A `None` hook declines.
 *
 * The declared data is read and copied during
 * [`HostExtension::from_vtable`]; the host may free it afterwards.
 * The context pointer and the function pointers must stay valid for
 * as long as the extension does.
 */
typedef struct ZMarkHostVTable {
  /**
   * The host's context, the first argument of every hook.
   */
  void *ctx;
  /**
   * Called with the context when the last engine-side reference to
   * the extension drops. Optional.
   */
  void (*free_ctx)(void *ctx);
  /**
   * The extension's name.
   */
  struct ZMarkSpan name;
  /**
   * The declared kinds.
   */
  const struct ZMarkKindDecl *kinds;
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
  const struct ZMarkOptionValue *options;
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
   * The `init` hook, or null. See [`ZMarkHookInit`] for the
   * contract.
   */
  int32_t (*init)(void *ctx, const struct ZMarkOptionValue *options, size_t options_len);
  /**
   * The `block-start-look` hook, or null. See [`ZMarkHookLook`]
   * for the contract.
   */
  int32_t (*block_start_look)(void *ctx,
                              const uint8_t *line,
                              size_t line_len,
                              int32_t indented,
                              uint32_t column);
  /**
   * The `block-start` hook, or null. See [`ZMarkHookStart`] for
   * the contract.
   */
  int32_t (*block_start)(void *ctx,
                         const uint8_t *line,
                         size_t line_len,
                         int32_t indented,
                         uint32_t column,
                         const uint8_t *container_kind,
                         size_t container_kind_len,
                         struct ZMarkStartDecision *out);
  /**
   * The `block-continue` hook, or null. See [`ZMarkHookContinue`]
   * for the contract.
   */
  int32_t (*block_continue)(void *ctx,
                            const uint8_t *line,
                            size_t line_len,
                            int32_t indented,
                            uint32_t column,
                            int32_t blank,
                            struct ZMarkContinueDecision *out);
  /**
   * The `block-close` hook, or null. See [`ZMarkHookClose`] for
   * the contract.
   */
  int32_t (*block_close)(void *ctx, struct ZMarkRendered *out);
  /**
   * The `inline-trigger` hook, or null. See [`ZMarkHookTrigger`]
   * for the contract.
   */
  int32_t (*inline_trigger)(void *ctx,
                            const uint8_t *line,
                            size_t line_len,
                            uint32_t pos,
                            struct ZMarkInlineDecision *out);
  /**
   * The `inline-bracket` hook, or null. See [`ZMarkHookBracket`]
   * for the contract.
   */
  int32_t (*inline_bracket)(void *ctx,
                            const uint8_t *content,
                            size_t content_len,
                            struct ZMarkInlineDecision *out);
  /**
   * The `post-process` hook, or null. See [`ZMarkHookPostProcess`]
   * for the contract.
   */
  int32_t (*post_process)(void *ctx, const uint8_t *text, size_t text_len, struct ZMarkSpan *out);
  /**
   * The `render` hook, or null. See [`ZMarkHookRender`] for the
   * contract.
   */
  int32_t (*render)(void *ctx,
                    const uint8_t *kind,
                    size_t kind_len,
                    const struct ZMarkAttr *attrs,
                    size_t attrs_len,
                    const uint8_t *children_html,
                    size_t children_html_len,
                    struct ZMarkRendered *out);
  /**
   * The `render_override` hook, or null. See
   * [`ZMarkHookRenderOverride`] for the contract.
   */
  int32_t (*render_override)(void *ctx,
                             const uint8_t *kind,
                             size_t kind_len,
                             const struct ZMarkAttr *attrs,
                             size_t attrs_len,
                             uint32_t n_children,
                             ZMarkChildFetch fetch,
                             void *fetch_ctx,
                             struct ZMarkRendered *out);
  /**
   * The front matter delimiter the extension claims, such as `---`
   * or `+++`; an empty span claims none. Validated as the built-in
   * front matter extension's delimiter is: 1-16 printable ASCII
   * bytes.
   */
  struct ZMarkSpan front_matter_delimiter;
  /**
   * The node kinds the `render_kind` hook renders: core kind names
   * or other extensions' kinds.
   */
  const struct ZMarkSpan *render_kinds;
  /**
   * The number of render kinds.
   */
  size_t render_kinds_len;
  /**
   * The `render_kind` hook, or null. See [`ZMarkHookRenderKind`]
   * for the contract.
   */
  int32_t (*render_kind)(void *ctx,
                         const uint8_t *kind,
                         size_t kind_len,
                         const struct ZMarkAttr *attrs,
                         size_t attrs_len,
                         const struct ZMarkChild *children,
                         size_t children_len,
                         struct ZMarkRendered *out);
  /**
   * The `begin_render` hook, or null. See [`ZMarkHookBeginRender`].
   */
  int32_t (*begin_render)(void *ctx);
  /**
   * The `document_suffix` hook, or null. See
   * [`ZMarkHookDocumentSuffix`].
   */
  int32_t (*document_suffix)(void *ctx, struct ZMarkRendered *out);
} ZMarkHostVTable;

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
 * valid until that handle is freed.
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
 * `zmark_document`; it stays valid until that handle is freed.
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
 * `zmark_document`; it stays valid until that handle is freed. An
 * update whose sources were identical reports an empty list.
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
 * A code highlighter the host supplies through the C ABI.
 *
 * `highlight` is required. `free_ctx`, when set, runs once with `ctx`
 * when the engine drops its last reference to the highlighter: when
 * the options and every document parsed with them are freed, or when
 * another highlighter replaces it on those options.
 */
typedef struct ZMarkHighlighter {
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
  int32_t (*highlight)(void *ctx,
                       const uint8_t *code,
                       size_t code_len,
                       const uint8_t *language,
                       size_t language_len,
                       struct ZMarkSpan *out);
  /**
   * Releases `ctx`; may be null.
   */
  void (*free_ctx)(void *ctx);
} ZMarkHighlighter;

/**
 * The version of the engine, as a static NUL-terminated string the
 * caller never frees.
 *
 * # Safety
 * The caller must not free or mutate the returned pointer.
 */
const char *zmark_version(void);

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
 * with `ZMARK_ERR_INVALID` and the reason in the error buffer; nothing
 * is registered and `free_ctx` has not run, so the host still owns
 * the context. Once registered, `free_ctx` runs once, when the last
 * options value or document holding the extension is freed.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `vtable` must be a valid read for the duration of the call, and its
 * spans must be valid reads; `err` must be null or writable for
 * `err_cap` bytes.
 */
zmark_status zmark_options_enable_host(struct zmark_options *options,
                                       const struct ZMarkHostVTable *vtable,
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
 * Sets an option of a registered extension (a loaded package or a
 * host extension), replacing any value set before. The value must
 * have the type of the option's declared default. Every parse with
 * these options hands the value to the extension.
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
                                      const struct ZMarkOptionValue *value,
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
 * full-parse fallback reports the whole source and identical sources
 * report nothing.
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
 * The update replaces what the handle held, so every list read from it
 * before the call (problems, changed spans) is invalid afterwards; read
 * them again. Strings it returned are the caller's and stay valid.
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
 * valid until `zmark_document_free`, even after a later call returns
 * a longer list. An empty list means no problems, not a null pointer.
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
 * `zmark_document_free`. An empty list means the update found the
 * sources identical — not a null pointer. A document from
 * `zmark_parse` reports an empty list.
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
 * host's, under the contract `ZMarkHighlighter` states. Documents
 * parsed with these options keep the highlighter alive after the
 * options are freed. A failed callback renders its block as plain
 * code, and the document's problems report the failure. On failure
 * nothing is registered and `free_ctx` has not run.
 *
 * # Safety
 * `options` must be a live handle from `zmark_options_create`;
 * `highlighter` must be readable; its callbacks and `ctx` must stay
 * valid as `ZMarkHighlighter` describes; `err` must be null or
 * writable for `err_cap` bytes.
 */
zmark_status zmark_options_set_highlighter(struct zmark_options *options,
                                           const struct ZMarkHighlighter *highlighter,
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
