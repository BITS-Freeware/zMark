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

/* A host extension built on the generic hooks (decision 0061): a
 * trigger claims `{{name}}` spans as `variable` nodes, render_kind
 * renders those and `.md` links, and the begin and suffix hooks count
 * the variables of each render. */
static int site_variables = 0;
static char site_buffer[256];
static char site_suffix[64];
/* The source being rendered, so the hook can check each span, and
 * whether every span it saw held the node as written. */
static const char *site_source = NULL;
static int site_spans_ok = 1;

static const zmark_attr *find_attr(const zmark_attr *attrs, size_t len, const char *name) {
    for (size_t i = 0; i < len; i++) {
        if (attrs[i].name.len == strlen(name) &&
            memcmp(attrs[i].name.data, name, attrs[i].name.len) == 0) {
            return &attrs[i];
        }
    }
    return NULL;
}

static int site_trigger(void *ctx, const uint8_t *line, size_t line_len, uint32_t pos,
                        uint64_t line_id, zmark_inline_decision *out) {
    static zmark_attr attr;
    (void)ctx;
    (void)line_id;
    if (pos + 2 > line_len || line[pos + 1] != '{') {
        return 0;
    }
    for (size_t at = pos + 2; at + 1 < line_len; at++) {
        if (line[at] == '}' && line[at + 1] == '}') {
            attr.name.data = (const uint8_t *)"name";
            attr.name.len = 4;
            attr.tag = ZMARK_ATTR_STR;
            attr.number = 0;
            attr.text.data = line + pos + 2;
            attr.text.len = at - pos - 2;
            out->tag = ZMARK_INLINE_NODE;
            out->kind.data = (const uint8_t *)"variable";
            out->kind.len = 8;
            out->end = (uint32_t)(at + 2 - pos);
            out->attrs = &attr;
            out->attrs_len = 1;
            return 1;
        }
    }
    return 0;
}

/* `^[` opens an inline note's bracket (decision 0082). */
static int note_trigger(void *ctx, const uint8_t *line, size_t line_len, uint32_t pos,
                        uint64_t line_id, zmark_inline_decision *out) {
    (void)ctx;
    (void)line_id;
    if (pos + 2 > line_len || line[pos + 1] != '[') {
        return 0;
    }
    out->tag = ZMARK_INLINE_BRACKET;
    out->kind.data = (const uint8_t *)"note";
    out->kind.len = 4;
    out->end = 2;
    out->attrs = NULL;
    out->attrs_len = 0;
    return 1;
}

static char note_buffer[256];

static int note_render_kind(void *ctx, const uint8_t *kind, size_t kind_len,
                            const zmark_attr *attrs, size_t attrs_len,
                            const zmark_child *children, size_t children_len,
                            size_t source_start, size_t source_end, zmark_rendered *out) {
    size_t used = 0;
    (void)ctx;
    (void)source_start;
    (void)source_end;
    (void)attrs;
    (void)attrs_len;
    if (kind_len != 4 || memcmp(kind, "note", 4) != 0) {
        return 0;
    }
    used += (size_t)snprintf(note_buffer, sizeof(note_buffer), "<aside>");
    for (size_t i = 0; i < children_len && used < sizeof(note_buffer); i++) {
        used += (size_t)snprintf(note_buffer + used, sizeof(note_buffer) - used, "%.*s",
                                 (int)children[i].html.len,
                                 (const char *)children[i].html.data);
    }
    if (used < sizeof(note_buffer)) {
        used += (size_t)snprintf(note_buffer + used, sizeof(note_buffer) - used, "</aside>");
    }
    out->tag = ZMARK_OUT_HTML;
    out->html.data = (const uint8_t *)note_buffer;
    out->html.len = used < sizeof(note_buffer) ? used : sizeof(note_buffer) - 1;
    return 1;
}

static int site_render_kind(void *ctx, const uint8_t *kind, size_t kind_len,
                            const zmark_attr *attrs, size_t attrs_len,
                            const zmark_child *children, size_t children_len,
                            size_t source_start, size_t source_end, zmark_rendered *out) {
    (void)ctx;
    if (kind_len == 8 && memcmp(kind, "variable", 8) == 0) {
        const zmark_attr *name = find_attr(attrs, attrs_len, "name");
        if (name == NULL || name->tag != ZMARK_ATTR_STR) {
            return -1;
        }
        /* The span holds the claim as written: `{{` name `}}`. */
        if (site_source == NULL || source_end != source_start + name->text.len + 4 ||
            memcmp(site_source + source_start, "{{", 2) != 0 ||
            memcmp(site_source + source_start + 2, name->text.data, name->text.len) != 0) {
            site_spans_ok = 0;
        }
        site_variables++;
        snprintf(site_buffer, sizeof(site_buffer), "<var>%.*s</var>", (int)name->text.len,
                 (const char *)name->text.data);
    } else if (kind_len == 4 && memcmp(kind, "link", 4) == 0) {
        const zmark_attr *dest = find_attr(attrs, attrs_len, "destination");
        if (dest == NULL || dest->tag != ZMARK_ATTR_STR || dest->text.len < 3 ||
            memcmp(dest->text.data + dest->text.len - 3, ".md", 3) != 0) {
            return 0;
        }
        int used = snprintf(site_buffer, sizeof(site_buffer), "<a href=\"/p/%.*s\">",
                            (int)(dest->text.len - 3), (const char *)dest->text.data);
        for (size_t i = 0; i < children_len; i++) {
            used += snprintf(site_buffer + used, sizeof(site_buffer) - (size_t)used, "%.*s",
                             (int)children[i].html.len, (const char *)children[i].html.data);
        }
        snprintf(site_buffer + used, sizeof(site_buffer) - (size_t)used, "</a>");
    } else {
        return 0;
    }
    out->tag = ZMARK_OUT_HTML;
    out->html.data = (const uint8_t *)site_buffer;
    out->html.len = strlen(site_buffer);
    return 1;
}

static int site_begin(void *ctx) {
    (void)ctx;
    site_variables = 0;
    return 0;
}

static int site_document_suffix(void *ctx, zmark_rendered *out) {
    (void)ctx;
    if (site_variables == 0) {
        return 0;
    }
    snprintf(site_suffix, sizeof(site_suffix), "<!-- %d -->\n", site_variables);
    out->tag = ZMARK_OUT_HTML;
    out->html.data = (const uint8_t *)site_suffix;
    out->html.len = strlen(site_suffix);
    return 1;
}

/* Slots and a render from inside a hook (decision 0081): each code
 * span renders as `n/` and a slot the fill hook gives the total, and a
 * `/embed` paragraph renders another document through the C API. */
static int count_spans = 0;
static char count_buffer[64];
static char count_total[16];
static char embed_buffer[256];

static int count_render_kind(void *ctx, const uint8_t *kind, size_t kind_len,
                             const zmark_attr *attrs, size_t attrs_len,
                             const zmark_child *children, size_t children_len,
                             size_t source_start, size_t source_end, zmark_rendered *out) {
    (void)ctx;
    (void)attrs;
    (void)attrs_len;
    (void)children;
    (void)children_len;
    if (kind_len == 9 && memcmp(kind, "code_span", 9) == 0) {
        count_spans++;
        int used = snprintf(count_buffer, sizeof(count_buffer), "%d/", count_spans);
        /* The slot: a zero byte, the key, a zero byte. */
        memcpy(count_buffer + used, "\0of\0", 4);
        out->tag = ZMARK_OUT_HTML;
        out->html.data = (const uint8_t *)count_buffer;
        out->html.len = (size_t)used + 4;
        return 1;
    }
    if (kind_len == 9 && memcmp(kind, "paragraph", 9) == 0 &&
        source_end - source_start == 6 && site_source != NULL &&
        memcmp(site_source + source_start, "/embed", 6) == 0) {
        zmark_options *inner = zmark_options_create();
        zmark_string html = {NULL, 0};
        char err[128];
        if (zmark_options_enable_builtin(inner, "strikethrough", 13, err, sizeof(err)) !=
                ZMARK_OK ||
            zmark_render_html(inner, "~~x~~\n", 6, &html, err, sizeof(err)) != ZMARK_OK ||
            html.len + 32 > sizeof(embed_buffer)) {
            zmark_options_free(inner);
            return -1;
        }
        snprintf(embed_buffer, sizeof(embed_buffer), "<section>%s</section>\n", html.data);
        zmark_string_free(html);
        zmark_options_free(inner);
        out->tag = ZMARK_OUT_HTML;
        out->html.data = (const uint8_t *)embed_buffer;
        out->html.len = strlen(embed_buffer);
        return 1;
    }
    return 0;
}

static int count_begin(void *ctx) {
    (void)ctx;
    count_spans = 0;
    return 0;
}

static int count_fill_slot(void *ctx, const uint8_t *key, size_t key_len, zmark_rendered *out) {
    (void)ctx;
    if (key_len != 2 || memcmp(key, "of", 2) != 0) {
        return 0;
    }
    snprintf(count_total, sizeof(count_total), "%d", count_spans);
    out->tag = ZMARK_OUT_HTML;
    out->html.data = (const uint8_t *)count_total;
    out->html.len = strlen(count_total);
    return 1;
}

/* A host extension's state: the label its init hook last received. */
static char host_label[64];

static int host_init(void *ctx, const zmark_option_value *options, size_t options_len) {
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
static int host_post_process(void *ctx, const uint8_t *text, size_t text_len, zmark_span *out) {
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
                          const uint8_t *language, size_t language_len, zmark_span *out) {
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

static int check_claim_start(void *ctx, const uint8_t *line, size_t line_len,
                             int32_t indented, uint32_t column,
                             const uint8_t *container_kind, size_t container_kind_len,
                             zmark_start_decision *out) {
    static zmark_attr attr;
    (void)ctx;
    (void)indented;
    (void)column;
    (void)container_kind;
    (void)container_kind_len;
    /* UTF-8 bytes for "✓ " are E2 9C 93 20 (4 bytes). */
    if (line_len < 4 || line[0] != 0xE2 || line[1] != 0x9C || line[2] != 0x93 || line[3] != 0x20) {
        return 0;
    }
    attr.name.data = (const uint8_t *)"data-checked";
    attr.name.len = 12;
    attr.tag = ZMARK_ATTR_BOOL;
    attr.number = 1;
    attr.text.data = NULL;
    attr.text.len = 0;
    out->tag = ZMARK_START_CLAIM;
    out->kind.data = NULL;
    out->kind.len = 0;
    out->attrs = &attr;
    out->attrs_len = 1;
    out->columns = 4;
    return 1;
}

static char check_claim_buf[256];

static int check_claim_override(void *ctx, const uint8_t *kind, size_t kind_len,
                                const zmark_attr *attrs, size_t attrs_len,
                                uint32_t child_count, zmark_child_fetch get_child,
                                void *child_ctx, zmark_rendered *out) {
    (void)ctx;
    const zmark_attr *flag = find_attr(attrs, attrs_len, "data-checked");
    if (kind_len != 4 || memcmp(kind, "item", 4) != 0 || flag == NULL ||
        flag->tag != ZMARK_ATTR_BOOL || flag->number == 0) {
        return 0;
    }
    size_t used = (size_t)snprintf(check_claim_buf, sizeof(check_claim_buf),
                                   "<li class=\"checked\">");
    for (uint32_t i = 0; i < child_count && used < sizeof(check_claim_buf); i++) {
        zmark_span piece = {NULL, 0};
        if (get_child(child_ctx, i, &piece) == 0) {
            used += (size_t)snprintf(check_claim_buf + used, sizeof(check_claim_buf) - used,
                                     "%.*s", (int)piece.len, (const char *)piece.data);
        }
    }
    if (used < sizeof(check_claim_buf)) {
        used += (size_t)snprintf(check_claim_buf + used, sizeof(check_claim_buf) - used,
                                 "</li>\n");
    }
    out->tag = ZMARK_OUT_HTML;
    out->html.data = (const uint8_t *)check_claim_buf;
    out->html.len = used < sizeof(check_claim_buf) ? used : sizeof(check_claim_buf) - 1;
    return 1;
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
    /* The header's version is the library's (decision 0069). */
    CHECK(zmark_version_major() == ZMARK_VERSION_MAJOR, "library major %u, header %u",
          zmark_version_major(), ZMARK_VERSION_MAJOR);
    CHECK(zmark_version_minor() == ZMARK_VERSION_MINOR, "library minor %u, header %u",
          zmark_version_minor(), ZMARK_VERSION_MINOR);
    {
        char expected[64];
        snprintf(expected, sizeof expected, "%u.%u.%u", ZMARK_VERSION_MAJOR,
                 ZMARK_VERSION_MINOR, ZMARK_VERSION_PATCH);
        CHECK(strncmp(zmark_version(), expected, strlen(expected)) == 0,
              "version %s starts with %s", zmark_version(), expected);
    }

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

    /* An update in place: the handle becomes the new document. */
    {
        const char *expected = "<p>one</p>\n<p>TWO</p>\n<p>three</p>\n";
        err[0] = '\0';
        zmark_document *document =
            zmark_parse(NULL, "one\n\ntwo\n\nthree\n", 17, err, sizeof(err));
        CHECK(document != NULL, "document parsed: %s", err);
        const char *edited = "one\n\nTWO\n\nthree\n";
        status = zmark_update_in_place(document, edited, strlen(edited), err, sizeof(err));
        CHECK(status == ZMARK_OK, "in-place update succeeded: %s", err);
        zmark_change_list changes = {NULL, 0};
        status = zmark_document_spans(document, &changes, err, sizeof(err));
        CHECK(status == ZMARK_OK && changes.len == 1 && changes.items[0].start <= 6 &&
                  changes.items[0].end >= 9,
              "the in-place update reports its change");
        zmark_string html = {NULL, 0};
        status = zmark_document_html(document, &html, err, sizeof(err));
        CHECK(status == ZMARK_OK && html.len == strlen(expected) &&
                  memcmp(html.data, expected, html.len) == 0,
              "the handle renders the new source");
        zmark_string_free(html);
        err[0] = '\0';
        status = zmark_update_in_place(NULL, edited, strlen(edited), err, sizeof(err));
        CHECK(status == ZMARK_ERR_NULL && strstr(err, "null") != NULL,
              "a null handle is rejected: %s", err);
        zmark_document_free(document);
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
        zmark_option_value declared = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_STRING,
                                     {(const uint8_t *)"bar", 3}, 0, 0.0};
        zmark_host_vtable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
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
        zmark_option_value set = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_STRING,
                                {(const uint8_t *)"qux", 3}, 0, 0.0};
        status = zmark_options_set_option(options, "labels", 6, &set, err, sizeof(err));
        CHECK(status == ZMARK_OK, "an option value is set: %s", err);
        html = render_with(options, "foo\n", 4, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>qux</p>\n") == 0,
              "init receives the value set: %s", html ? html : err);
        zmark_option_value wrong = {{(const uint8_t *)"label", 5}, ZMARK_OPTION_BOOL,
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

    /* A host extension on the generic hooks (decision 0061). */
    {
        zmark_span name_attr = {(const uint8_t *)"name", 4};
        zmark_kind_decl kind = {{(const uint8_t *)"variable", 8}, 0, 0, &name_attr, 1};
        zmark_span kinds_rendered[2] = {{(const uint8_t *)"variable", 8},
                                       {(const uint8_t *)"link", 4}};
        static const uint8_t triggers[1] = {'{'};
        zmark_host_vtable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
        vtable.name.data = (const uint8_t *)"site";
        vtable.name.len = 4;
        vtable.kinds = &kind;
        vtable.kinds_len = 1;
        vtable.triggers = triggers;
        vtable.triggers_len = 1;
        vtable.inline_trigger = site_trigger;
        vtable.front_matter_delimiter.data = (const uint8_t *)"+++";
        vtable.front_matter_delimiter.len = 3;
        vtable.render_kinds = kinds_rendered;
        vtable.render_kinds_len = 2;
        vtable.render_kind = site_render_kind;
        vtable.begin_render = site_begin;
        vtable.document_suffix = site_document_suffix;
        zmark_options *options = zmark_options_create();
        err[0] = '\0';
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a host extension uses the generic hooks: %s", err);
        const char *source = "+++\na = 1\n+++\nHi {{user}} [a](x.md) [b](y.html) {{site}}\n";
        const char *expected =
            "<p>Hi <var>user</var> <a href=\"/p/x\">a</a> <a href=\"y.html\">b</a> "
            "<var>site</var></p>\n<!-- 2 -->\n";
        site_source = source;
        for (int round = 0; round < 2; round++) {
            html = render_with(options, source, strlen(source), err, sizeof(err), &len);
            CHECK(html != NULL && strcmp(html, expected) == 0,
                  "trigger claims, render_kind, front matter and suffix (render %d): %s",
                  round + 1, html ? html : err);
        }
        CHECK(site_spans_ok, "render_kind gets each claim's span in bytes");
        site_source = NULL;
        html = render_with(options, "plain\n", 6, err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<p>plain</p>\n") == 0,
              "the suffix declines when nothing was collected: %s", html ? html : err);
        zmark_options_free(options);

        zmark_span counted[2] = {{(const uint8_t *)"code_span", 9},
                                 {(const uint8_t *)"paragraph", 9}};
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
        vtable.name.data = (const uint8_t *)"count";
        vtable.name.len = 5;
        vtable.render_kinds = counted;
        vtable.render_kinds_len = 2;
        vtable.render_kind = count_render_kind;
        vtable.begin_render = count_begin;
        vtable.fill_slot = count_fill_slot;
        options = zmark_options_create();
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a host extension fills slots: %s", err);
        const char *counted_source = "`a` `b`\n\n/embed\n\n`c`\n";
        site_source = counted_source;
        html = render_with(options, counted_source, strlen(counted_source), err, sizeof(err),
                           &len);
        site_source = NULL;
        CHECK(html != NULL &&
                  strcmp(html, "<p>1/3 2/3</p>\n<section><p><del>x</del></p>\n</section>\n"
                               "<p>3/3</p>\n") == 0,
              "slots are filled after the render, and a hook renders another document: %s",
              html ? html : err);
        zmark_options_free(options);

        zmark_span bad_kind = {(const uint8_t *)"document", 8};
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
        vtable.name.data = (const uint8_t *)"bad";
        vtable.name.len = 3;
        vtable.render_kinds = &bad_kind;
        vtable.render_kinds_len = 1;
        vtable.render_kind = site_render_kind;
        options = zmark_options_create();
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "document") != NULL,
              "rendering the document kind is refused: %s", err);
        zmark_options_free(options);
    }

    /* A trigger opens a bracket whose content spans lines (decision 0082). */
    {
        zmark_kind_decl kind = {{(const uint8_t *)"note", 4}, 1, 1, NULL, 0};
        zmark_span kinds_rendered[1] = {{(const uint8_t *)"note", 4}};
        static const uint8_t triggers[1] = {'^'};
        zmark_host_vtable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
        vtable.name.data = (const uint8_t *)"notes";
        vtable.name.len = 5;
        vtable.kinds = &kind;
        vtable.kinds_len = 1;
        vtable.triggers = triggers;
        vtable.triggers_len = 1;
        vtable.inline_trigger = note_trigger;
        vtable.render_kinds = kinds_rendered;
        vtable.render_kinds_len = 1;
        vtable.render_kind = note_render_kind;
        zmark_options *options = zmark_options_create();
        err[0] = '\0';
        status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a note extension is enabled: %s", err);
        const char *source = "Soft ^[line one\nline two *em*] here\n";
        html = render_with(options, source, strlen(source), err, sizeof(err), &len);
        CHECK(html != NULL &&
                  strcmp(html, "<p>Soft <aside>line one\nline two <em>em</em></aside> here</p>\n") == 0,
              "a bracket trigger keeps inline children across lines: %s", html ? html : err);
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
        zmark_highlighter missing = {sizeof(zmark_highlighter), NULL, NULL, host_highlighter_free};
        zmark_status status = zmark_options_set_highlighter(options, &missing, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && highlighter_frees == 0,
              "a highlighter without a callback is refused: %s", err);
        zmark_highlighter highlighter = {sizeof(zmark_highlighter), NULL, host_highlight,
                                         host_highlighter_free};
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
        zmark_host_vtable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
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

    /* struct_size (decision 0069): the engine reads the fields the
     * host's header declared and refuses fields it does not know. */
    {
        char err[256] = {0};
        struct {
            zmark_host_vtable vtable;
            void *later_hook;
        } newer;
        memset(&newer, 0, sizeof(newer));
        newer.vtable.name.data = (const uint8_t *)"sized";
        newer.vtable.name.len = 5;
        zmark_options *options = zmark_options_create();
        zmark_status status = zmark_options_enable_host(options, &newer.vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "struct_size") != NULL,
              "a vtable without its size is refused: %s", err);
        newer.vtable.struct_size = sizeof(newer);
        newer.later_hook = (void *)&newer;
        status = zmark_options_enable_host(options, &newer.vtable, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "newer zmark") != NULL,
              "a hook this library does not know is refused: %s", err);
        newer.later_hook = NULL;
        err[0] = '\0';
        status = zmark_options_enable_host(options, &newer.vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "a larger vtable that leaves its new hooks null registers: %s",
              err);

        zmark_highlighter unsized_highlighter = {0, NULL, host_highlight, NULL};
        status = zmark_options_set_highlighter(options, &unsized_highlighter, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID && strstr(err, "struct_size") != NULL,
              "a highlighter without its size is refused: %s", err);
        zmark_options_free(options);
    }

    /* zmark_string_free stays sound after caller writes an interior
     * NUL or modifies the public len field. */
    {
        char err[256] = {0};
        const char *src = "# hello world\n";
        zmark_string out = {NULL, 0};
        zmark_status status =
            zmark_render_html(NULL, src, strlen(src), &out, err, sizeof(err));
        CHECK(status == ZMARK_OK && out.data != NULL && out.len > 4,
              "rendered string for interior-NUL free test: %s", err);
        if (status == ZMARK_OK && out.data != NULL && out.len > 4) {
            out.data[0] = '\0';
            out.len = 0;
            zmark_string_free(out);
            CHECK(1, "zmark_string_free survives interior NUL and mutated len");
        }
    }

    /* Package conflict checks are symmetric across registration order
     * (A conflicts with B must reject both B->A and A->B). */
    {
        char err[256] = {0};
        const char *pkg_a =
            "[extension]\nname = \"pkg-a\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n"
            "description = \"Test A\"\nlicense = \"MIT\"\n"
            "homepage = \"https://example.com/pkg-a\"\n"
            "hooks = [\"inline_span\", \"render\"]\nconflicts = [\"pkg-b\"]\n\n"
            "[[kinds]]\nkind = \"kind-a\"\ncontainer = false\ninline_text = true\nattrs = []\n\n"
            "[[inline_span]]\nkind = \"kind-a\"\nopen = \"@@\"\nclose = \"@@\"\n"
            "html = \"<span>{children}</span>\"\n";
        const char *pkg_b =
            "[extension]\nname = \"pkg-b\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n"
            "description = \"Test B\"\nlicense = \"MIT\"\n"
            "homepage = \"https://example.com/pkg-b\"\n"
            "hooks = [\"inline_span\", \"render\"]\n\n"
            "[[kinds]]\nkind = \"kind-b\"\ncontainer = false\ninline_text = true\nattrs = []\n\n"
            "[[inline_span]]\nkind = \"kind-b\"\nopen = \"%%\"\nclose = \"%%\"\n"
            "html = \"<span>{children}</span>\"\n";
        const char *spec = "# Spec\n";
        zmark_options *options = zmark_options_create();
        zmark_status status = zmark_options_enable_package(
            options, pkg_a, strlen(pkg_a), spec, strlen(spec), err, sizeof(err));
        CHECK(status == ZMARK_OK, "pkg-a registers first: %s", err);
        status = zmark_options_enable_package(
            options, pkg_b, strlen(pkg_b), spec, strlen(spec), err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID,
              "pkg-b is refused after pkg-a declared conflict with pkg-b");
        zmark_options_free(options);
    }

    /* NULL array pointer with non-zero length in host vtable is refused. */
    {
        char err[256] = {0};
        zmark_options *options = zmark_options_create();
        zmark_host_vtable bad;
        memset(&bad, 0, sizeof(bad));
        bad.struct_size = sizeof(bad);
        bad.name.data = (const uint8_t *)"bad-arr";
        bad.name.len = 7;
        bad.triggers = NULL;
        bad.triggers_len = 2;
        zmark_status status = zmark_options_enable_host(options, &bad, err, sizeof(err));
        CHECK(status == ZMARK_ERR_INVALID,
              "vtable with NULL triggers and non-zero length is refused");
        zmark_options_free(options);
    }

    /* ZMARK_START_CLAIM counts UTF-8 bytes and ignores empty kind. */
    {
        char err[256] = {0};
        zmark_host_vtable vtable;
        memset(&vtable, 0, sizeof(vtable));
        vtable.struct_size = sizeof(vtable);
        vtable.name.data = (const uint8_t *)"check-claim";
        vtable.name.len = 11;
        vtable.block_start = check_claim_start;
        vtable.render_override = check_claim_override;
        zmark_options *options = zmark_options_create();
        zmark_status status = zmark_options_enable_host(options, &vtable, err, sizeof(err));
        CHECK(status == ZMARK_OK, "check-claim host extension registers: %s", err);
        const char *src = "- \xE2\x9C\x93 rest\n";
        html = render_with(options, src, strlen(src), err, sizeof(err), &len);
        CHECK(html != NULL && strcmp(html, "<ul>\n<li class=\"checked\">rest</li>\n</ul>\n") == 0,
              "ZMARK_START_CLAIM consumes 4 UTF-8 bytes with empty kind: %s",
              html ? html : err);
        zmark_options_free(options);
    }

    /* Persistent B-tree incremental document C ABI (`zmark_incremental_*`). */
    {
        char err[256] = {0};
        zmark_options *opts = zmark_options_create();
        CHECK(zmark_options_enable_builtin(opts, "gfm", 3, err, sizeof(err)) == ZMARK_OK,
              "incremental opts gfm: %s", err);
        CHECK(zmark_options_enable_builtin(opts, "footnotes", 9, err, sizeof(err)) == ZMARK_OK,
              "incremental opts footnotes: %s", err);
        CHECK(zmark_options_enable_builtin(opts, "heading_identifiers", 19, err, sizeof(err)) ==
                  ZMARK_OK,
              "incremental opts heading_identifiers: %s", err);

        const char *init_src =
            "# Hello\n\nBody \xF0\x9F\x98\x80 ref[^1].\n\n[^1]: Note one.\n";
        zmark_incremental_doc *inc =
            zmark_incremental_create(opts, init_src, strlen(init_src), err, sizeof(err));
        CHECK(inc != NULL, "zmark_incremental_create succeeds: %s", err);

        uint64_t rev = 99;
        CHECK(zmark_incremental_revision(inc, &rev, err, sizeof(err)) == ZMARK_OK && rev == 0,
              "initial incremental revision is 0");

        zmark_string h0 = {NULL, 0};
        CHECK(zmark_incremental_html(inc, &h0, err, sizeof(err)) == ZMARK_OK && h0.data != NULL,
              "initial zmark_incremental_html succeeds: %s", err);

        zmark_snapshot *snap0 = zmark_incremental_snapshot(inc, err, sizeof(err));
        CHECK(snap0 != NULL, "zmark_incremental_snapshot succeeds: %s", err);
        uint64_t snap_rev = 99;
        CHECK(zmark_incremental_snapshot_revision(snap0, &snap_rev, err, sizeof(err)) == ZMARK_OK &&
                  snap_rev == 0,
              "snapshot revision is 0");

        /* A report without its size is refused before the edit applies. */
        zmark_eager_edit_report unsized_rep;
        memset(&unsized_rep, 0, sizeof(unsized_rep));
        CHECK(zmark_incremental_apply_edit(inc, 0, 0, "x", 1, &unsized_rep, err, sizeof(err)) ==
                      ZMARK_ERR_INVALID &&
                  strstr(err, "sizeof(zmark_eager_edit_report)") != NULL,
              "an eager report with struct_size 0 is refused: %s", err);
        zmark_lazy_invalidation unsized_lazy;
        memset(&unsized_lazy, 0, sizeof(unsized_lazy));
        CHECK(zmark_incremental_apply_edit_lazy(inc, 0, 0, "x", 1, &unsized_lazy, err,
                                                sizeof(err)) == ZMARK_ERR_INVALID &&
                  strstr(err, "sizeof(zmark_lazy_invalidation)") != NULL,
              "a lazy report with struct_size 0 is refused: %s", err);
        CHECK(zmark_incremental_revision(inc, &rev, err, sizeof(err)) == ZMARK_OK && rev == 0,
              "a refused report leaves the revision unchanged");

        /* UTF-16 edit replacing astral emoji (2 code units at offset 14..16). */
        zmark_eager_edit_report rep;
        memset(&rep, 0, sizeof(rep));
        rep.struct_size = sizeof(rep);
        const char *rocket = "\xF0\x9F\x9A\x80";
        CHECK(zmark_incremental_apply_edit_utf16(
                  inc, 14, 16, rocket, strlen(rocket), &rep, err, sizeof(err)) == ZMARK_OK &&
                  rep.struct_size == sizeof(rep) && rep.base_revision == 0 &&
                  rep.new_revision == 1 && rep.patches_len >= 1,
              "zmark_incremental_apply_edit_utf16 succeeds: %s", err);

        /* Surrogate-pair split at offset 15 is rejected with atomic rollback. */
        zmark_eager_edit_report bad_rep;
        memset(&bad_rep, 0, sizeof(bad_rep));
        bad_rep.struct_size = sizeof(bad_rep);
        CHECK(zmark_incremental_apply_edit_utf16(
                  inc, 15, 16, "x", 1, &bad_rep, err, sizeof(err)) == ZMARK_ERR_INVALID,
              "surrogate split rejected");
        CHECK(zmark_incremental_revision(inc, &rev, err, sizeof(err)) == ZMARK_OK && rev == 1,
              "revision unchanged after failed edit");

        /* Lazy byte edit + render_block_range + problems. */
        zmark_lazy_invalidation lazy;
        memset(&lazy, 0, sizeof(lazy));
        lazy.struct_size = sizeof(lazy);
        CHECK(zmark_incremental_apply_edit_lazy(
                  inc, 0, 7, "# Title [x][missing]", 20, &lazy, err, sizeof(err)) == ZMARK_OK &&
                  lazy.struct_size == sizeof(lazy) && lazy.base_revision == 1 &&
                  lazy.new_revision == 2,
              "zmark_incremental_apply_edit_lazy succeeds: %s", err);

        zmark_string vp = {NULL, 0};
        CHECK(zmark_incremental_render_block_range(inc, 0, 1, &vp, err, sizeof(err)) == ZMARK_OK &&
                  vp.data != NULL && strstr(vp.data, "Title") != NULL,
              "zmark_incremental_render_block_range renders first block: %s", err);
        zmark_string_free(vp);

        zmark_problem_list probs = {NULL, 0};
        CHECK(zmark_incremental_problems(inc, &probs, err, sizeof(err)) == ZMARK_OK &&
                  probs.len == 1,
              "zmark_incremental_problems reports missing ref: %s", err);

        /* Foreign snapshot rejected without mutating doc. */
        zmark_incremental_doc *other =
            zmark_incremental_create(opts, "other\n", 6, err, sizeof(err));
        zmark_snapshot *other_snap =
            zmark_incremental_snapshot(other, err, sizeof(err));
        CHECK(zmark_incremental_restore(inc, other_snap, err, sizeof(err)) == ZMARK_ERR_INVALID,
              "foreign snapshot rejected");

        /* Restore snap0 advances revision monotonically (2 -> 3) and restores original HTML. */
        CHECK(zmark_incremental_restore(inc, snap0, err, sizeof(err)) == ZMARK_OK,
              "zmark_incremental_restore succeeds: %s", err);
        CHECK(zmark_incremental_revision(inc, &rev, err, sizeof(err)) == ZMARK_OK && rev == 3,
              "restore advances revision monotonically");
        zmark_string h_restored = {NULL, 0};
        CHECK(zmark_incremental_html(inc, &h_restored, err, sizeof(err)) == ZMARK_OK &&
                  h_restored.len == h0.len && memcmp(h_restored.data, h0.data, h0.len) == 0,
              "restored HTML matches initial HTML byte for byte");

        zmark_string_free(h_restored);
        zmark_string_free(h0);
        zmark_incremental_snapshot_free(other_snap);
        zmark_incremental_snapshot_free(snap0);
        zmark_incremental_snapshot_free(NULL);
        zmark_incremental_free(other);
        zmark_incremental_free(inc);
        zmark_incremental_free(NULL);
        zmark_options_free(opts);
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
