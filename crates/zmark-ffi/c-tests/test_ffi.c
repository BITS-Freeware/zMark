/*
 * The C ABI's contract, pinned from C against the generated header:
 * the same checks tests/ffi.rs makes, run against the shared library
 * the way a native binding would link it. Each CHECK prints one line;
 * the program's exit status is the number of failures.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "zmark.h"

static int failures = 0;

#define CHECK(cond, ...)                                                    \
    do {                                                                    \
        if (cond) {                                                         \
            printf("ok - " __VA_ARGS__);                                    \
            printf("\n");                                                   \
        } else {                                                            \
            printf("FAIL - " __VA_ARGS__);                                  \
            printf("\n");                                                   \
            failures++;                                                     \
        }                                                                   \
    } while (0)

/* Whether the len-byte message contains needle (NUL-terminated). */
static int contains(const char *message, size_t len, const char *needle) {
    size_t needle_len = strlen(needle);
    if (needle_len == 0 || len < needle_len) {
        return needle_len == 0;
    }
    for (size_t at = 0; at + needle_len <= len; at++) {
        if (memcmp(message + at, needle, needle_len) == 0) {
            return 1;
        }
    }
    return 0;
}

/* The one-shot render of `data`, read into a static buffer (the tests
 * read and free immediately, so nothing is held across calls). Returns
 * NULL, with the error buffer filled, on failure. */
static const char *render_with(zmark_options *options, const char *data,
                               size_t len, char *err, size_t err_cap,
                               size_t *out_len) {
    static char buffer[4096];
    zmark_string out = {NULL, 0};
    zmark_status status = zmark_render_html(options, data, len, &out, err, err_cap);
    if (status != ZMARK_OK) {
        *out_len = 0;
        return NULL;
    }
    if (out.len >= sizeof(buffer) || strlen(out.data) != out.len) {
        printf("FAIL - output exceeds the test buffer or mismatches len\n");
        failures++;
        zmark_string_free(out);
        *out_len = 0;
        return NULL;
    }
    memcpy(buffer, out.data, out.len);
    buffer[out.len] = '\0';
    *out_len = out.len;
    zmark_string_free(out);
    return buffer;
}

/* A host extension's state: the label its init hook last received. */
static char host_label[64];

static int host_init(void *ctx, const ZMarkOptionValue *options, size_t options_len) {
    (void)ctx;
    host_label[0] = '\0';
    for (size_t i = 0; i < options_len; i++) {
        if (options[i].name.len == 5 && memcmp(options[i].name.data, "label", 5) == 0 &&
            options[i].tag == ZMARK_OPTION_STRING && options[i].string.len < sizeof(host_label)) {
            memcpy(host_label, options[i].string.data, options[i].string.len);
            host_label[options[i].string.len] = '\0';
        }
    }
    return 0;
}

/* Replaces "foo" with the label: one text node at a time. */
static int host_post_process(void *ctx, const uint8_t *text, size_t text_len, ZMarkSpan *out) {
    (void)ctx;
    if (text_len != 3 || memcmp(text, "foo", 3) != 0) {
        return 0;
    }
    out->data = (const uint8_t *)host_label;
    out->len = strlen(host_label);
    return 1;
}

/* A host highlighter: wraps rust code in <b>, declines everything else,
 * fails on "boom", and counts how often the engine freed its context. */
static int highlighter_frees = 0;
static char highlighted[256];

static int host_highlight(void *ctx, const uint8_t *code, size_t code_len,
                          const uint8_t *language, size_t language_len, ZMarkSpan *out) {
    (void)ctx;
    if (language_len == 4 && memcmp(language, "boom", 4) == 0) {
        return -1;
    }
    if (language_len != 4 || memcmp(language, "rust", 4) != 0) {
        return 0;
    }
    int written = snprintf(highlighted, sizeof(highlighted), "<b>%.*s</b>", (int)code_len,
                           (const char *)code);
    out->data = (const uint8_t *)highlighted;
    out->len = (size_t)written;
    return 1;
}

/* How often the engine freed a host extension's context. */
static int host_frees = 0;

static void host_free(void *ctx) {
    (void)ctx;
    host_frees++;
}

static void host_highlighter_free(void *ctx) {
    (void)ctx;
    highlighter_frees++;
}

/* Renders `data` in `format` through a document handle and through the
 * one-shot call, checks the two agree, and returns the text in a static
 * buffer, or NULL on failure. */
static const char *render_format(zmark_options *options, const char *data, int32_t format,
                                 uint32_t flags) {
    static char buffer[8192];
    char err[256] = {0};
    zmark_document *document = zmark_parse(options, data, strlen(data), err, sizeof(err));
    if (document == NULL) {
        return NULL;
    }
    zmark_string first = {NULL, 0};
    zmark_string second = {NULL, 0};
    zmark_status a = zmark_document_render(document, format, flags, &first, err, sizeof(err));
    zmark_status b = zmark_render(options, data, strlen(data), format, flags, &second, err,
                                  sizeof(err));
    zmark_document_free(document);
    const char *result = NULL;
    if (a == ZMARK_OK && b == ZMARK_OK && first.len == second.len &&
        memcmp(first.data, second.data, first.len) == 0 && first.len < sizeof(buffer)) {
        memcpy(buffer, first.data, first.len);
        buffer[first.len] = '\0';
        result = buffer;
    }
    if (a == ZMARK_OK) {
        zmark_string_free(first);
    }
    if (b == ZMARK_OK) {
        zmark_string_free(second);
    }
    return result;
}

int main(void) {
    char err[256];
    zmark_status status;
    size_t len = 0;
    const char *html;

    /* Version. */
    CHECK(zmark_version() != NULL, "version is non-null");
    CHECK(strlen(zmark_version()) > 0, "version is %s", zmark_version());

    /* Plain parse and render. */
    zmark_options *plain = zmark_options_create();
    CHECK(plain != NULL, "options created");
    err[0] = '\0';
    html = render_with(plain, "# hi\n", 5, err, sizeof(err), &len);
    CHECK(html != NULL, "plain parse renders");
    CHECK(html != NULL && strcmp(html, "<h1>hi</h1>\n") == 0,
          "heading renders byte for byte");

    /* An empty document renders empty, with a non-null pointer. */
    err[0] = '\0';
    html = render_with(plain, "", 0, err, sizeof(err), &len);
    CHECK(html != NULL && len == 0, "empty document renders empty");
    CHECK(html != NULL && html[0] == '\0', "empty output is terminated");

    /* A NUL byte is ordinary content: U+FFFD replaces it. */
    err[0] = '\0';
    html = render_with(plain, "a\0b\n", 4, err, sizeof(err), &len);
    CHECK(html != NULL && len == 13 &&
              strcmp(html, "<p>a\xEF\xBF\xBD" "b</p>\n") == 0,
          "NUL becomes U+FFFD");

    /* Null input is rejected; the handle is null and the buffer filled. */
    err[0] = '\0';
    zmark_document *document =
        zmark_parse(plain, NULL, 5, err, sizeof(err));
    CHECK(document == NULL, "null input parses nothing");
    CHECK(err[0] != '\0' && strstr(err, "null") != NULL,
          "null input reports: %s", err);

    /* Invalid UTF-8 is rejected with the byte offset. */
    err[0] = '\0';
    document = zmark_parse(plain, "a\xff" "b", 3, err, sizeof(err));
    CHECK(document == NULL, "invalid UTF-8 parses nothing");
    CHECK(err[0] != '\0' && strstr(err, "byte 1") != NULL,
          "invalid UTF-8 reports: %s", err);

    /* Invalid UTF-8 through the one-shot path leaves out untouched. */
    {
        zmark_string out = {(char *)0x1, 99};
        err[0] = '\0';
        status = zmark_render_html(NULL, "a\xff" "b", 3, &out, err, sizeof(err));
        CHECK(status == ZMARK_ERR_UTF8, "one-shot rejects invalid UTF-8");
        CHECK(out.data == (char *)0x1 && out.len == 99,
              "out untouched on failure");
    }

    /* The gfm bundle. */
    zmark_options *gfm = zmark_options_create();
    err[0] = '\0';
    status = zmark_options_enable_builtin(gfm, "gfm", 3, err, sizeof(err));
    CHECK(status == ZMARK_OK, "gfm bundle enabled: %s", err);
    err[0] = '\0';
    html = render_with(gfm, "~~gone~~\n", 9, err, sizeof(err), &len);
    CHECK(html != NULL && strcmp(html, "<p><del>gone</del></p>\n") == 0,
          "strikethrough renders");

    err[0] = '\0';
    html = render_with(gfm, "| a | b |\n| --- | --- |\n| 1 | 2 |\n", 34, err,
                       sizeof(err), &len);
    CHECK(html != NULL &&
              strcmp(html,
                     "<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n"
                     "</thead>\n<tbody>\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n"
                     "</tbody>\n</table>\n") == 0,
          "table renders byte for byte");

    /* An unknown name is rejected with the valid names listed. */
    err[0] = '\0';
    status = zmark_options_enable_builtin(gfm, "nope", 4, err, sizeof(err));
    CHECK(status == ZMARK_ERR_UNKNOWN_EXT, "unknown name rejected");
    CHECK(strstr(err, "valid names") != NULL, "rejection lists names: %s", err);

    /* A document handle: parse, problems, render; the options handle
     * may be freed first because the document keeps its own copy. */
    zmark_options *strike = zmark_options_create();
    err[0] = '\0';
    status = zmark_options_enable_builtin(strike, "strikethrough", 13, err,
                                           sizeof(err));
    CHECK(status == ZMARK_OK, "strikethrough enabled");
    const char *source = "~~x~~ [text][missing]\n";
    document = zmark_parse(strike, source, strlen(source), err, sizeof(err));
    CHECK(document != NULL, "document parsed");
    zmark_options_free(strike);

    zmark_problem_list problems = {NULL, 0};
    err[0] = '\0';
    status = zmark_document_problems(document, &problems, err, sizeof(err));
    CHECK(status == ZMARK_OK, "problems read");
    CHECK(problems.len >= 1, "%zu problems", problems.len);
    CHECK(problems.items != NULL, "problem items non-null");
    {
        size_t source_len = strlen(source);
        int saw_missing = 0;
        for (size_t i = 0; i < problems.len; i++) {
            const zmark_problem *problem = &problems.items[i];
            if (problem->start >= source_len || problem->end > source_len ||
                problem->start >= problem->end) {
                CHECK(0, "problem %zu: span outside the source", i);
                continue;
            }
            if (contains(problem->message, problem->message_len, "missing")) {
                saw_missing = 1;
            }
        }
        CHECK(saw_missing, "a problem names the missing reference");
    }

    {
        zmark_string out = {NULL, 0};
        err[0] = '\0';
        status = zmark_document_html(document, &out, err, sizeof(err));
        CHECK(status == ZMARK_OK, "document renders after options freed");
        CHECK(out.data != NULL && strlen(out.data) == out.len,
              "len agrees with the terminator");
        CHECK(out.data != NULL &&
                  strcmp(out.data, "<p><del>x</del> [text][missing]</p>\n") == 0,
              "document HTML byte for byte");

        /* A second render of the same document. */
        zmark_string again = {NULL, 0};
        err[0] = '\0';
        status = zmark_document_html(document, &again, err, sizeof(err));
        CHECK(status == ZMARK_OK && again.len == out.len,
              "second render identical");
        zmark_string_free(out);
        zmark_string_free(again);
    }
    zmark_document_free(document);
    zmark_options_free(gfm);
    zmark_options_free(plain);

    /* The raw HTML policy, the safe preset and the limits. */
    {
        const char *raw = "<b>x</b>\n";
        zmark_options *policy = zmark_options_create();
        err[0] = '\0';
        status = zmark_options_set_raw_html(policy, ZMARK_RAW_HTML_ESCAPE, err, sizeof(err));
        CHECK(status == ZMARK_OK, "escape policy set: %s", err);
        html = render_with(policy, raw, strlen(raw), err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>&lt;b&gt;x&lt;/b&gt;</p>\n") == 0,
              "escape renders raw HTML as text");
        status = zmark_options_set_raw_html(policy, 9, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID, "an unknown policy is rejected");
        zmark_options_free(policy);

        zmark_options *safe = zmark_options_create_safe();
        html = render_with(safe, raw, strlen(raw), err, sizeof(err), &len);
        CHECK(html != NULL &&
                  strcmp(html, "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n") == 0,
              "the safe preset omits raw HTML");
        status = zmark_options_set_max_nesting(safe, 1, err, sizeof(err));
        CHECK(status == ZMARK_OK, "nesting limit set");
        html = render_with(safe, "> > x\n", 6, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<blockquote>\n<p>&gt; x</p>\n</blockquote>\n") == 0,
              "a block quote past the limit stays text");
        status = zmark_options_set_max_input_bytes(safe, 4, err, sizeof(err));
        CHECK(status == ZMARK_OK, "size limit set");
        zmark_string out = {(char *)0x1, 99};
        err[0] = '\0';
        status = zmark_render_html(safe, "hello", 5, &out, err, sizeof(err));
        CHECK(status == ZMARK_ERR_TOO_LARGE, "a source over the limit is refused");
        CHECK(out.data == (char *)0x1 && out.len == 99, "a refused render leaves out untouched");
        CHECK(strstr(err, "over the limit of 4 bytes") != NULL, "the error names the limit: %s", err);
        err[0] = '\0';
        zmark_document *refused = zmark_parse(safe, "hello", 5, err, sizeof(err));
        CHECK(refused == NULL && strstr(err, "over the limit") != NULL,
              "a parse over the limit returns null");
        zmark_options_free(safe);
    }

    /* Updates: a document handle parses, updates, reports spans. */
    {
        err[0] = '\0';
        zmark_document *previous =
            zmark_parse(NULL, "one\n\ntwo\n\nthree\n", 17, err, sizeof(err));
        CHECK(previous != NULL, "previous document parsed: %s", err);
        const char *edited = "one\n\nTWO\n\nthree\n";
        err[0] = '\0';
        zmark_document *updated =
            zmark_update(previous, edited, strlen(edited), err, sizeof(err));
        CHECK(updated != NULL, "update succeeded: %s", err);

        zmark_change_list changes = {NULL, 0};
        err[0] = '\0';
        status = zmark_document_spans(updated, &changes, err, sizeof(err));
        CHECK(status == ZMARK_OK, "spans read: %s", err);
        CHECK(changes.len == 1, "one change, %zu reported", changes.len);
        int covered = changes.len == 1 &&
                      changes.items[0].start <= 6 &&
                      changes.items[0].end >= 9;
        CHECK(covered, "the change covers the edited bytes");

        /* The update's HTML equals a fresh parse's HTML. */
        zmark_string from_update = {NULL, 0};
        status = zmark_document_html(updated, &from_update, err, sizeof(err));
        CHECK(status == ZMARK_OK, "updated document renders");
        zmark_document *full =
            zmark_parse(NULL, edited, strlen(edited), err, sizeof(err));
        CHECK(full != NULL, "oracle parsed");
        zmark_string from_full = {NULL, 0};
        status = zmark_document_html(full, &from_full, err, sizeof(err));
        CHECK(status == ZMARK_OK, "oracle renders");
        CHECK(from_update.len == from_full.len &&
                  memcmp(from_update.data, from_full.data, from_full.len) == 0,
              "update matches a full parse");

        /* The previous document stays usable until freed, and freeing
         * it does not disturb the update's handle. */
        zmark_string before = {NULL, 0};
        status = zmark_document_html(previous, &before, err, sizeof(err));
        CHECK(status == ZMARK_OK, "previous document still renders");
        zmark_document *after =
            zmark_update(previous, edited, strlen(edited), err, sizeof(err));
        CHECK(after != NULL, "the previous document updates again");
        zmark_document_free(after);
        zmark_document_free(previous);
        zmark_string_free(before);

        /* An identical source reports nothing. */
        err[0] = '\0';
        zmark_document *same =
            zmark_update(updated, edited, strlen(edited), err, sizeof(err));
        CHECK(same != NULL, "identical update succeeds");
        zmark_change_list none = {NULL, 0};
        status = zmark_document_spans(same, &none, err, sizeof(err));
        CHECK(status == ZMARK_OK && none.len == 0,
              "identical sources report no changes");

        /* A null previous handle is an error and leaves the buffer
         * filled. */
        err[0] = '\0';
        zmark_document *bad =
            zmark_update(NULL, edited, strlen(edited), err, sizeof(err));
        CHECK(bad == NULL, "null previous rejected");
        CHECK(strstr(err, "null") != NULL, "null previous reports: %s", err);

        zmark_string_free(from_update);
        zmark_string_free(from_full);
        zmark_document_free(full);
        zmark_document_free(updated);
        zmark_document_free(same);
    }

    /* A declarative package from memory (decision 0059). */
    {
        const char *manifest =
            "[extension]\nname = \"marks\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n"
            "description = \"d\"\nlicense = \"MIT\"\n\n"
            "[[kinds]]\nkind = \"mark\"\ncontainer = false\ninline_text = true\nattrs = []\n\n"
            "[[inline_span]]\nkind = \"mark\"\nopen = \"==\"\nclose = \"==\"\n"
            "html = \"<mark>{children}</mark>\"\n";
        const char *spec = "# marks\n";
        zmark_options *options = zmark_options_create();
        err[0] = '\0';
        status = zmark_options_enable_package(options, manifest, strlen(manifest), spec,
                                              strlen(spec), err, sizeof(err));
        CHECK(status == ZMARK_OK, "a package loads from memory: %s", err);
        html = render_with(options, "a ==b==\n", 8, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>a <mark>b</mark></p>\n") == 0,
              "the package renders: %s", html ? html : err);
        status = zmark_options_enable_package(options, manifest, strlen(manifest), spec,
                                              strlen(spec), err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "already registered") != NULL,
              "a second load is refused: %s", err);
        status = zmark_options_enable_package(options, "[extension]\n", 12, spec,
                                              strlen(spec), err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "extension.") != NULL,
              "an invalid manifest reports the loader's message: %s", err);
        zmark_options_free(options);
    }

    /* A host extension with an option (decision 0059). */
    {
        ZMarkOptionValue declared = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_STRING,
                                     {(const uint8_t *)"bar", 3}, 0, 0.0};
        ZMarkHostVTable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.name.data = (const uint8_t *)"labels";
        vtable.name.len = 6;
        vtable.options = &declared;
        vtable.options_len = 1;
        vtable.incremental = ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS;
        vtable.init = host_init;
        vtable.post_process = host_post_process;
        zmark_options *options = zmark_options_create();
        err[0] = '\0';
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a host extension declares an option: %s", err);
        html = render_with(options, "foo\n", 4, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>bar</p>\n") == 0,
              "init receives the default: %s", html ? html : err);
        ZMarkOptionValue set = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_STRING,
                                {(const uint8_t *)"qux", 3}, 0, 0.0};
        status = zmark_options_set_option(options, "labels", 6, &set, err, sizeof(err));
        CHECK(status == ZMARK_OK, "an option value is set: %s", err);
        html = render_with(options, "foo\n", 4, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>qux</p>\n") == 0,
              "init receives the value set: %s", html ? html : err);
        ZMarkOptionValue wrong = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_BOOL,
                                  {NULL, 0}, 1, 0.0};
        status = zmark_options_set_option(options, "labels", 6, &wrong, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "is a string") != NULL,
              "a value of another type is refused: %s", err);
        vtable.incremental = 7;
        vtable.name.data = (const uint8_t *)"other";
        vtable.name.len = 5;
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "incremental") != NULL,
              "an unknown incremental class is refused: %s", err);
        zmark_options_free(options);
    }

    /* Every output format, through a handle and in one call. */
    {
        const char *source = "# Hi\n\n*a*  b\n";
        const char *out = render_format(NULL, source, ZMARK_FORMAT_HTML, 0);
        CHECK(out != NULL && strcmp(out, "<h1>Hi</h1>\n<p><em>a</em>  b</p>\n") == 0,
              "html through zmark_render: %s", out ? out : "(null)");
        out = render_format(NULL, source, ZMARK_FORMAT_COMMONMARK, 0);
        CHECK(out != NULL && strcmp(out, "# Hi\n\n*a*  b\n") == 0,
              "commonmark output: %s", out ? out : "(null)");
        out = render_format(NULL, source, ZMARK_FORMAT_JSON, 0);
        CHECK(out != NULL && strncmp(out, "{", 1) == 0 && strstr(out, "\n") == NULL &&
                  strstr(out, "\"heading\"") != NULL,
              "compact json tree: %.60s", out ? out : "(null)");
        out = render_format(NULL, source, ZMARK_FORMAT_JSON, ZMARK_RENDER_PRETTY);
        CHECK(out != NULL && strstr(out, "\n  ") != NULL, "pretty json tree is indented");
        out = render_format(NULL, source, ZMARK_FORMAT_MDAST, 0);
        CHECK(out != NULL && strncmp(out, "{\"type\":\"root\"", 14) == 0,
              "mdast json: %.60s", out ? out : "(null)");

        char err[256] = {0};
        zmark_string text = {(char *)0x1, 99};
        zmark_status status = zmark_render(NULL, "x", 1, 9, 0, &text, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "format 9") != NULL &&
                  text.data == (char *)0x1,
              "an unknown format is refused: %s", err);
        status = zmark_render(NULL, "x", 1, ZMARK_FORMAT_HTML, 6, &text, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "flags") != NULL,
              "unknown flags are refused: %s", err);
        status = zmark_document_render(NULL, ZMARK_FORMAT_HTML, 0, &text, err, sizeof(err));
        CHECK(status == ZMARK_ERR_NULL, "a null document is refused");
    }

    /* A host highlighter. */
    {
        char err[256] = {0};
        zmark_options *options = zmark_options_create();
        ZMarkHighlighter missing = {NULL, NULL, host_highlighter_free};
        zmark_status status = zmark_options_set_highlighter(options, &missing, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && highlighter_frees == 0,
              "a highlighter without a callback is refused: %s", err);
        ZMarkHighlighter highlighter = {NULL, host_highlight, host_highlighter_free};
        status = zmark_options_set_highlighter(options, &highlighter, err, sizeof(err));
        CHECK(status == ZMARK_OK, "highlighter set: %s", err);
        const char *source = "```rust\nfn f() {}\n```\n\n```text\n<x>\n```\n";
        const char *out = render_format(options, source, ZMARK_FORMAT_HTML, 0);
        CHECK(out != NULL &&
                  strcmp(out, "<pre><code class=\"language-rust\"><b>fn f() {}\n</b></code>"
                              "</pre>\n<pre><code class=\"language-text\">&lt;x&gt;\n"
                              "</code></pre>\n") == 0,
              "rust is highlighted, text declined: %s", out ? out : "(null)");

        /* "fn f() {}\n" is 10 bytes: a budget of 9 keeps it plain. */
        status = zmark_options_set_max_highlight_bytes(options, 9, err, sizeof(err));
        CHECK(status == ZMARK_OK, "highlight budget set: %s", err);
        out = render_format(options, "```rust\nfn f() {}\n```\n", ZMARK_FORMAT_HTML, 0);
        CHECK(out != NULL &&
                  strcmp(out, "<pre><code class=\"language-rust\">fn f() {}\n</code></pre>\n") == 0,
              "a block over the budget is plain: %s", out ? out : "(null)");
        status = zmark_options_set_max_highlight_bytes(options, 10, err, sizeof(err));
        out = render_format(options, "```rust\nfn f() {}\n```\n", ZMARK_FORMAT_HTML, 0);
        CHECK(status == ZMARK_OK && out != NULL && strstr(out, "<b>") != NULL,
              "a block at the budget is highlighted: %s", out ? out : "(null)");
        status = zmark_options_set_max_highlight_bytes(NULL, 1, err, sizeof(err));
        CHECK(status == ZMARK_ERR_NULL, "a null handle is refused");

        const char *failing = "```boom\nx\n```\n";
        zmark_document *document =
            zmark_parse(options, failing, strlen(failing), err, sizeof(err));
        zmark_string html = {NULL, 0};
        status = zmark_document_html(document, &html, err, sizeof(err));
        CHECK(status == ZMARK_OK &&
                  strcmp(html.data, "<pre><code class=\"language-boom\">x\n</code></pre>\n") ==
                      0,
              "a failed highlight renders plain code: %s", html.data);
        zmark_string_free(html);
        zmark_problem_list problems = {NULL, 0};
        zmark_document_problems(document, &problems, err, sizeof(err));
        CHECK(problems.len == 1 && contains(problems.items[0].message,
                                            problems.items[0].message_len, "highlighter"),
              "the failure is a problem");
        zmark_options_free(options);
        CHECK(highlighter_frees == 0, "the document keeps the highlighter alive");
        zmark_document_free(document);
        CHECK(highlighter_frees == 1, "free_ctx runs once, with the last reference");
    }

    /* A refused host extension leaves its context with the host: a
     * duplicate name no more frees it than a validation failure does. */
    {
        char err[256] = {0};
        ZMarkHostVTable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.name.data = (const uint8_t *)"freed";
        vtable.name.len = 5;
        vtable.free_ctx = host_free;
        zmark_options *options = zmark_options_create();
        zmark_status status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a host extension with free_ctx registers: %s", err);
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && host_frees == 0,
              "a duplicate name is refused without freeing the context (%d frees)", host_frees);
        vtable.name.data = (const uint8_t *)"Bad Name";
        vtable.name.len = 8;
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && host_frees == 0,
              "an invalid name is refused without freeing the context");
        zmark_options_free(options);
        CHECK(host_frees == 1, "the registered context is freed once (%d frees)", host_frees);
    }

    /* Null frees are no-ops. */
    zmark_document_free(NULL);
    zmark_options_free(NULL);
    {
        zmark_string out = {NULL, 0};
        zmark_string_free(out);
    }
    CHECK(1, "null frees are no-ops");

    if (failures == 0) {
        printf("all C checks passed\n");
        return 0;
    }
    printf("%d check(s) failed\n", failures);
    return 1;
}
