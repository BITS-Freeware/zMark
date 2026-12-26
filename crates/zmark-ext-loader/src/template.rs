//! Unified OWASP-restricted HTML template tokenizer, validator, and
//! context-aware renderer shared by `manifest`, `decl_inline`, and
//! `decl_block`.
//!
//! Both validation (`validate_template`) and rendering (`substitute`)
//! execute the exact same restricted HTML tokenizer (`walk_template`),
//! guaranteeing that validated and rendered substitution contexts can
//! never disagree.

/// Semantic category of a `{slot}` substitution in a declarative template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotKind {
    /// Pre-rendered HTML (`{children}` on inline spans/block containers, `{info}`).
    /// Never permitted inside HTML tags or attributes.
    RenderedHtml,
    /// Escaped plain text (declared node `{attr}` or wiki-link `{children}`).
    /// Permitted in ordinary element body text and quoted non-URL, non-script attributes.
    PlainText,
    /// URL-encoded target (`{target}` on wiki links), already screened against
    /// dangerous schemes (`javascript:`, etc.).
    Url,
}

/// HTML context where a `{slot}` is being substituted at render time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubstContext {
    /// Ordinary element body text (outside HTML tags).
    Text,
    /// Inside a single- or double-quoted HTML attribute value.
    Attr,
}

/// HTML raw-text, escapable raw-text, and foreign elements forbidden in
/// declarative templates regardless of self-closing syntax or case.
const FORBIDDEN_TAGS: &[u8] =
    b"|script|style|textarea|title|xmp|iframe|noembed|noframes|noscript|plaintext|svg|math|";

/// URL-bearing HTML attributes where only whole-value `SlotKind::Url`
/// substitutions are permitted (never `PlainText`, `RenderedHtml`, or
/// unchecked literal prefixes/suffixes).
const URL_ATTRS: &[u8] =
    b"|href|src|srcset|action|formaction|xlink:href|poster|cite|data|ping|background|longdesc|";

#[inline(never)]
fn in_pipe_list_ci(list: &[u8], name: &[u8]) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut i = 1usize;
    while i < list.len() {
        let start = i;
        while i < list.len() && list[i] != b'|' {
            i += 1;
        }
        if list[start..i].eq_ignore_ascii_case(name) {
            return true;
        }
        i += 1;
    }
    false
}

fn is_forbidden_attr(name: &[u8]) -> bool {
    (name.len() >= 2 && name[..2].eq_ignore_ascii_case(b"on"))
        || name.eq_ignore_ascii_case(b"style")
        || name.eq_ignore_ascii_case(b"srcdoc")
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b':' | b'_')
}

fn find_byte(bytes: &[u8], from: usize, needle: u8) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

#[cold]
#[inline(never)]
fn unknown_slot_err(name: &str, allowed_desc: &str) -> String {
    let mut s = String::from("unknown substitution \"{");
    s.push_str(name);
    s.push_str("}\"; allowed: ");
    s.push_str(allowed_desc);
    s
}

/// Escapes plain text for HTML, additionally encoding `'` as `&#39;` when
/// substituting inside an HTML attribute so single-quoted attributes cannot
/// be broken out of while body-text apostrophes stay untouched.
#[inline(never)]
pub(crate) fn escape_text_into(value: &str, ctx: SubstContext, out: &mut String) {
    if !matches!(ctx, SubstContext::Attr) {
        zmark_core::basic_html::escape_html_into(out, value);
        return;
    }
    let mut rest = value;
    while let Some(pos) = find_byte(rest.as_bytes(), 0, b'\'') {
        zmark_core::basic_html::escape_html_into(out, &rest[..pos]);
        out.push_str("&#39;");
        rest = &rest[pos + 1..];
    }
    zmark_core::basic_html::escape_html_into(out, rest);
}

/// Single restricted HTML template tokenizer shared by validation and
/// substitution. Enforces strict forward progress on every loop step:
/// - Rejects comments (`<!--`), declarations (`<!`), processing
///   instructions (`<?`), raw-text/foreign elements (`<script>`, `<style>`,
///   `<title>`, etc., even with `/>`), stray `<`, stray `/`, malformed tag
///   or attribute names, unquoted attributes, unterminated tags/quotes, and
///   incomplete `{` placeholders.
/// - Validates every `{slot}` against `slot_kind`, forbidding
///   `RenderedHtml` inside attributes, any slot in `on*`/`style`/`srcdoc`,
///   and non-URL or prefix/suffix-composed slots in `URL_ATTRS`.
type TemplateValidator<'a> = (&'a dyn Fn(&str) -> Option<SlotKind>, &'a str);

type TemplateEmitter<'a> = (
    &'a mut String,
    &'a mut dyn FnMut(&str, SubstContext, &mut String) -> bool,
);

#[cold]
#[inline(never)]
fn tpl_err(msg: &str) -> Result<(), String> {
    Err(msg.to_owned())
}

fn emit_slot(
    emit: &mut Option<TemplateEmitter<'_>>,
    template: &str,
    lit: usize,
    open: usize,
    close: usize,
    ctx: SubstContext,
) {
    if let Some((out, resolve)) = emit.as_mut() {
        if lit < open {
            out.push_str(&template[lit..open]);
        }
        if !resolve(&template[open + 1..close], ctx, out) {
            out.push_str(&template[open..=close]);
        }
    }
}

#[inline(never)]
fn walk_template(
    template: &str,
    validate: Option<TemplateValidator<'_>>,
    mut emit: Option<TemplateEmitter<'_>>,
) -> Result<(), String> {
    let bytes = template.as_bytes();
    let mut i = 0usize;
    let mut lit = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let Some(close) = find_byte(bytes, i + 1, b'}') else {
                    return tpl_err("unterminated substitution placeholder in template");
                };
                let name = &template[i + 1..close];
                if name.as_bytes().contains(&b'<') {
                    return tpl_err("malformed substitution placeholder in template");
                }
                if let Some((slot_kind, allowed_desc)) = validate {
                    if slot_kind(name).is_none() {
                        return Err(unknown_slot_err(name, allowed_desc));
                    }
                }
                emit_slot(&mut emit, template, lit, i, close, SubstContext::Text);
                i = close + 1;
                lit = i;
            }
            b'<' => {
                let Some(&next) = bytes.get(i + 1) else {
                    return tpl_err("unterminated '<' in template");
                };
                if next == b'/' {
                    // Closing tag: `</name>`.
                    let name_start = i + 2;
                    if !bytes.get(name_start).is_some_and(u8::is_ascii_alphabetic) {
                        return tpl_err("malformed closing HTML tag in template");
                    }
                    let mut j = name_start + 1;
                    while j < bytes.len() && is_name_byte(bytes[j]) {
                        j += 1;
                    }
                    if in_pipe_list_ci(FORBIDDEN_TAGS, &bytes[name_start..j]) {
                        return tpl_err("forbidden HTML element in template");
                    }
                    j = skip_ws(bytes, j);
                    if bytes.get(j) != Some(&b'>') {
                        return tpl_err("malformed closing HTML tag in template");
                    }
                    i = j + 1;
                } else if next.is_ascii_alphabetic() {
                    // Start tag: `<name (attr="val"|attr='val'|attr)* /?>`.
                    let tag_start = i + 1;
                    let mut j = tag_start + 1;
                    while j < bytes.len() && is_name_byte(bytes[j]) {
                        j += 1;
                    }
                    let tag_name = &bytes[tag_start..j];
                    if in_pipe_list_ci(FORBIDDEN_TAGS, tag_name) {
                        return tpl_err("forbidden HTML element in template");
                    }
                    match bytes.get(j) {
                        Some(&b) if b.is_ascii_whitespace() || b == b'>' || b == b'/' => {}
                        _ => return tpl_err("malformed HTML tag name in template"),
                    }
                    let mut closed = false;
                    while j < bytes.len() {
                        j = skip_ws(bytes, j);
                        if j >= bytes.len() {
                            break;
                        }
                        if bytes[j] == b'>' {
                            j += 1;
                            closed = true;
                            break;
                        }
                        if bytes[j] == b'/' {
                            if bytes.get(j + 1) == Some(&b'>') {
                                j += 2;
                                closed = true;
                                break;
                            }
                            return tpl_err("stray '/' in HTML start tag");
                        }
                        let attr_start = j;
                        if !(bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
                            return tpl_err("malformed HTML attribute name in template");
                        }
                        j += 1;
                        while j < bytes.len() && is_name_byte(bytes[j]) {
                            j += 1;
                        }
                        let attr_name = &bytes[attr_start..j];
                        match bytes.get(j) {
                            Some(&b)
                                if b.is_ascii_whitespace()
                                    || b == b'='
                                    || b == b'>'
                                    || b == b'/' => {}
                            _ => {
                                return tpl_err("malformed HTML attribute name in template");
                            }
                        }
                        j = skip_ws(bytes, j);
                        if bytes.get(j) != Some(&b'=') {
                            continue;
                        }
                        j = skip_ws(bytes, j + 1);
                        if j >= bytes.len() {
                            return tpl_err("unterminated HTML attribute in template");
                        }
                        if !matches!(bytes[j], b'"' | b'\'') {
                            return tpl_err(
                                "unquoted HTML attribute values are not allowed in templates",
                            );
                        }
                        let quote = bytes[j];
                        let val_start = j + 1;
                        let Some(val_end) = find_byte(bytes, val_start, quote) else {
                            return tpl_err("unterminated attribute quote in template");
                        };
                        let is_url = in_pipe_list_ci(URL_ATTRS, attr_name);
                        let is_forb = is_forbidden_attr(attr_name);
                        let mut p = val_start;
                        while p < val_end {
                            let Some(open) = find_byte(bytes, p, b'{') else {
                                break;
                            };
                            if open >= val_end {
                                break;
                            }
                            let Some(close) = find_byte(bytes, open + 1, b'}') else {
                                return tpl_err(
                                    "unterminated substitution placeholder in attribute",
                                );
                            };
                            if close >= val_end {
                                return tpl_err(
                                    "unterminated substitution placeholder in attribute",
                                );
                            }
                            let name = &template[open + 1..close];
                            if let Some((slot_kind, allowed_desc)) = validate {
                                let Some(kind) = slot_kind(name) else {
                                    return Err(unknown_slot_err(name, allowed_desc));
                                };
                                if matches!(kind, SlotKind::RenderedHtml) || is_forb {
                                    return tpl_err(
                                        "substitution is not allowed in this HTML attribute context",
                                    );
                                }
                                if is_url
                                    && (!matches!(kind, SlotKind::Url)
                                        || open != val_start
                                        || close + 1 != val_end)
                                {
                                    return tpl_err(
                                        "URL attribute must contain only a whole URL substitution",
                                    );
                                }
                            }
                            emit_slot(&mut emit, template, lit, open, close, SubstContext::Attr);
                            lit = close + 1;
                            p = close + 1;
                        }
                        j = val_end + 1;
                    }
                    if !closed {
                        return tpl_err("unterminated HTML start tag in template");
                    }
                    i = j;
                } else {
                    return tpl_err("unsupported HTML construct in template");
                }
            }
            _ => i += 1,
        }
    }

    if let Some((out, _)) = emit {
        if lit < bytes.len() {
            out.push_str(&template[lit..]);
        }
    }
    Ok(())
}

/// Validates a declarative HTML template against the OWASP-restricted
/// template grammar.
pub(crate) fn validate_template(
    template: &str,
    slot_kind: &dyn Fn(&str) -> Option<SlotKind>,
    allowed_desc: &str,
) -> Result<(), String> {
    walk_template(template, Some((slot_kind, allowed_desc)), None)
}

/// Renders `template` into `out`, resolving each `{name}` using the exact
/// HTML context determined by [`walk_template`]. Unknown `{...}` spans are
/// emitted literally.
#[inline(never)]
pub(crate) fn substitute(
    template: &str,
    resolve: &mut dyn FnMut(&str, SubstContext, &mut String) -> bool,
    out: &mut String,
) {
    let start_len = out.len();
    let res = walk_template(template, None, Some((out, resolve)));
    if res.is_err() {
        // Manifest validation rejects malformed templates at load time; if a
        // synthetic caller invokes `substitute` directly with invalid markup,
        // emit it safely escaped rather than partially substituted.
        out.truncate(start_len);
        zmark_core::basic_html::escape_html_into(out, template);
    }
}
