//! HTML email sanitization. Runs in Rust so unsanitized markup never crosses
//! the IPC boundary; the frontend additionally renders the result inside a
//! sandboxed iframe with a strict CSP.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

pub struct SanitizedHtml {
    pub html: String,
    pub blocked_images: usize,
}

/// CSS properties allowed in inline `style` attributes.
const STYLE_ALLOWED: &[&str] = &[
    "color",
    "background",
    "background-color",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "text-align",
    "text-decoration",
    "line-height",
    "letter-spacing",
    "margin",
    "margin-top",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "padding",
    "padding-top",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "border",
    "border-top",
    "border-bottom",
    "border-left",
    "border-right",
    "border-radius",
    "border-collapse",
    "border-spacing",
    "width",
    "max-width",
    "min-width",
    "height",
    "display",
    "vertical-align",
    "white-space",
    "word-break",
    "overflow-wrap",
    // Right-to-left mail (Persian, Arabic, Hebrew). Outlook marks its RTL
    // paragraphs with these rather than a `dir` attribute; values are checked
    // in `bidi_value_ok`.
    "direction",
    "unicode-bidi",
];

/// Only the values that set a direction. `bidi-override` and
/// `isolate-override` reorder the characters on screen against their logical
/// order — text that reads as one domain while spelling another.
fn bidi_value_ok(prop: &str, val: &str) -> bool {
    match prop {
        "direction" => matches!(val, "ltr" | "rtl"),
        "unicode-bidi" => matches!(val, "normal" | "embed" | "isolate" | "plaintext"),
        _ => true,
    }
}

fn filter_style(value: &str) -> Option<String> {
    let mut kept = Vec::new();
    for decl in value.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim().to_lowercase();
        if !STYLE_ALLOWED.contains(&prop.as_str()) {
            continue;
        }
        // Drop an `!important` flag but KEEP the declaration. Bulk-mail
        // preheaders hide themselves with `display:none !important`; discarding
        // the whole declaration (as we used to) un-hid them, turning a screenful
        // of zero-width spacer glyphs into a giant blank scroll area. Inline
        // `!important` only maxes out specificity — which inline styles already
        // do — so it can't reach or override our iframe's protective stylesheet.
        let val = match val.find('!') {
            Some(i) => val[..i].trim(),
            None => val.trim(),
        };
        if val.is_empty() {
            continue;
        }
        let val_lower = val.to_lowercase();
        if !bidi_value_ok(&prop, &val_lower) {
            continue;
        }
        // No external fetches or layout escapes through CSS.
        if val_lower.contains("url(")
            || val_lower.contains("expression(")
            || val_lower.contains("fixed")
            || val_lower.contains("absolute")
        {
            continue;
        }
        // A viewport- or percentage-relative height lets email content size
        // itself to the iframe viewport, which our auto-height measurement then
        // grows — a feedback loop that ratchets the frame up to its cap. Email
        // bodies never legitimately need one (images use height:auto).
        if prop == "height"
            && (val_lower.contains('%')
                || val_lower.contains("vh")
                || val_lower.contains("vw")
                || val_lower.contains("vmin")
                || val_lower.contains("vmax"))
        {
            continue;
        }
        kept.push(format!("{prop}:{val}"));
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(";"))
    }
}

/// Classes mail clients mark a quoted thread with (Gmail, Thunderbird).
const QUOTE_CLASSES: &[&str] = &["gmail_quote", "gmail_quote_container", "moz-cite-prefix"];
/// Ids Outlook marks the start of a quoted thread with.
const QUOTE_IDS: &[&str] = &["appendonsend", "divRplyFwdMsg"];

/// Resolve a `cid:` reference to the URL served by the `skim-cid` protocol.
/// (On Windows, Tauri custom protocols are exposed as `http://<scheme>.localhost/`.)
pub fn cid_url(message_id: i64, content_id: &str) -> String {
    format!(
        "http://skim-cid.localhost/{message_id}/{}",
        urlencode(content_id)
    )
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Sanitize an HTML email body.
///
/// * `message_id` — used to resolve `cid:` inline images.
/// * `allow_remote_images` — when false, http(s) image sources are emptied
///   and counted so the UI can offer a "show images" bar.
pub fn sanitize_email_html(
    html: &str,
    message_id: i64,
    allow_remote_images: bool,
) -> SanitizedHtml {
    let blocked = Arc::new(AtomicUsize::new(0));
    let blocked_in_filter = blocked.clone();
    let html = clean_html(html, move |src| {
        // The scheme is case-insensitive, the content id is not: keep its
        // spelling, or Outlook's mixed-case ids never match.
        if let Some(cid) = cid_of(src) {
            return Some(cid_url(message_id, cid));
        }
        let lower = src.to_lowercase();
        if lower.starts_with("data:image/") {
            return Some(src.to_string());
        }
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if allow_remote_images {
                return Some(src.to_string());
            }
            blocked_in_filter.fetch_add(1, Ordering::Relaxed);
            return Some(String::new());
        }
        None
    });
    SanitizedHtml {
        html,
        blocked_images: blocked.load(Ordering::Relaxed),
    }
}

/// Sanitize a received HTML body for quoting in an outgoing reply or forward.
/// Same allowlist as the reader, but image sources stay what they were: `cid:`
/// parts travel with the message, and remote images are the recipient's
/// client's business, not ours to block.
pub fn sanitize_outgoing_html(html: &str) -> String {
    clean_html(html, |src| {
        if let Some(cid) = cid_of(src) {
            return Some(format!("cid:{cid}"));
        }
        let lower = src.to_lowercase();
        (lower.starts_with("data:image/")
            || lower.starts_with("http://")
            || lower.starts_with("https://"))
        .then(|| src.to_string())
    })
}

/// The content id of a `cid:` image source, spelling kept.
pub fn cid_of(src: &str) -> Option<&str> {
    let src = src.trim();
    src.get(..4)
        .filter(|scheme| scheme.eq_ignore_ascii_case("cid:"))
        .map(|_| src[4..].trim())
}

/// The shared ammonia pass. `img_src` decides what an image source becomes
/// (already trimmed); `None` drops the attribute.
fn clean_html(
    html: &str,
    img_src: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> String {
    let tags: HashSet<&str> = [
        "a",
        "abbr",
        "b",
        "blockquote",
        "br",
        "caption",
        "center",
        "code",
        "col",
        "colgroup",
        "dd",
        "div",
        "dl",
        "dt",
        "em",
        "font",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "hr",
        "i",
        "img",
        "li",
        "ol",
        "p",
        "pre",
        "q",
        "s",
        "small",
        "span",
        "strike",
        "strong",
        "sub",
        "sup",
        "table",
        "tbody",
        "td",
        "tfoot",
        "th",
        "thead",
        "tr",
        "u",
        "ul",
    ]
    .into();

    let mut builder = ammonia::Builder::empty();
    builder
        .tags(tags)
        .clean_content_tags(["script", "style", "svg", "math", "head", "title"].into())
        .generic_attributes(["style", "align", "valign", "dir", "class", "id"].into())
        .add_tag_attributes("blockquote", ["type"])
        .add_tag_attributes("a", ["href", "title"])
        .add_tag_attributes("img", ["src", "alt", "width", "height", "border"])
        .add_tag_attributes("td", ["colspan", "rowspan", "width", "height", "bgcolor"])
        .add_tag_attributes("th", ["colspan", "rowspan", "width", "height", "bgcolor"])
        .add_tag_attributes(
            "table",
            ["cellpadding", "cellspacing", "border", "width", "bgcolor"],
        )
        .add_tag_attributes("font", ["color", "size", "face"])
        // `cid`/`data` are allowed through so the img filter below can see
        // them; anchors are re-restricted to http/https/mailto in the filter.
        .url_schemes(["http", "https", "mailto", "cid", "data"].into())
        .link_rel(Some("noopener noreferrer"))
        .attribute_filter(move |element, attribute, value| {
            if attribute == "style" {
                return filter_style(value).map(Cow::Owned);
            }
            // Classes and ids only as the marks mail clients put on a quoted
            // thread, which the reader folds away; nothing else, so a mail
            // can't hook into the reader's own styles.
            if attribute == "class" {
                let kept: Vec<&str> = value
                    .split_ascii_whitespace()
                    .filter(|c| QUOTE_CLASSES.contains(c))
                    .collect();
                return (!kept.is_empty()).then(|| Cow::Owned(kept.join(" ")));
            }
            if attribute == "id" {
                return QUOTE_IDS.contains(&value).then_some(Cow::Borrowed(value));
            }
            if element == "a" && attribute == "href" {
                let lower = value.trim().to_lowercase();
                if lower.starts_with("http://")
                    || lower.starts_with("https://")
                    || lower.starts_with("mailto:")
                {
                    return Some(Cow::Borrowed(value));
                }
                return None;
            }
            if element == "img" && attribute == "src" {
                return img_src(value.trim()).map(Cow::Owned);
            }
            Some(Cow::Borrowed(value))
        });

    builder.clean(html).to_string()
}

/// Render a plain-text body as safe HTML: escape, linkify, preserve wrapping.
pub fn text_to_html(text: &str) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let linkified = linkify(&escaped);
    format!("<pre class=\"skim-plain\">{linkified}</pre>")
}

pub(crate) fn linkify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("http") {
        let (before, tail) = rest.split_at(pos);
        out.push_str(before);
        if tail.starts_with("http://") || tail.starts_with("https://") {
            let end = tail
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '<')
                .unwrap_or(tail.len());
            let (url, after) = tail.split_at(end);
            let trimmed = url.trim_end_matches(['.', ',', ')', ']', ';']);
            let extra = &url[trimmed.len()..];
            out.push_str(&format!(
                "<a href=\"{trimmed}\" rel=\"noopener noreferrer\">{trimmed}</a>{extra}"
            ));
            rest = after;
        } else {
            out.push_str("http");
            rest = &tail[4..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn quote_marks_survive_and_nothing_else_does() {
        let html = r#"<div class="gmail_quote evil" id="divRplyFwdMsg"><blockquote type="cite" class="x">q</blockquote><p id="other" class="pwn">p</p></div>"#;
        let out = super::sanitize_email_html(html, 1, false).html;
        assert!(out.contains(r#"class="gmail_quote""#));
        assert!(out.contains(r#"id="divRplyFwdMsg""#));
        assert!(out.contains(r#"<blockquote type="cite">"#));
        assert!(!out.contains("evil") && !out.contains("pwn") && !out.contains("other"));
    }

    use super::*;

    #[test]
    fn strips_scripts_and_event_handlers() {
        let s = sanitize_email_html(
            "<p onclick=\"evil()\">hi<script>alert(1)</script></p><style>body{}</style>",
            1,
            true,
        );
        assert!(!s.html.contains("script"));
        assert!(!s.html.contains("onclick"));
        assert!(!s.html.contains("body{}"));
        assert!(s.html.contains("hi"));
    }

    #[test]
    fn blocks_remote_images_and_counts() {
        let s = sanitize_email_html(
            "<img src=\"https://tracker.example/x.png\"><img src=\"data:image/png;base64,AA==\">",
            1,
            false,
        );
        assert_eq!(s.blocked_images, 1);
        assert!(!s.html.contains("tracker.example"));
        assert!(s.html.contains("data:image/png"));
    }

    #[test]
    fn rewrites_cid_references() {
        let s = sanitize_email_html("<img src=\"cid:logo@corp\">", 42, false);
        assert_eq!(s.blocked_images, 0);
        assert!(s.html.contains("http://skim-cid.localhost/42/logo%40corp"));
    }

    #[test]
    fn keeps_the_case_of_a_mixed_case_cid() {
        let s = sanitize_email_html(
            "<img src=\"CID:67BC238C@6FE36411.78FD156B00000000.png\">",
            7,
            false,
        );
        assert!(
            s.html
                .contains("http://skim-cid.localhost/7/67BC238C%406FE36411.78FD156B00000000.png"),
            "{}",
            s.html
        );
    }

    #[test]
    fn style_filter_drops_dangerous_values() {
        assert_eq!(
            filter_style("color: red; background: url(https://x); position: absolute"),
            Some("color:red".to_string())
        );
        assert_eq!(filter_style("position: fixed"), None);
    }

    #[test]
    fn style_filter_keeps_declaration_minus_important() {
        // `!important` is stripped, not the whole declaration — otherwise
        // `display:none !important` preheaders un-hide into a giant blank area.
        assert_eq!(
            filter_style("display: none !important"),
            Some("display:none".to_string())
        );
        assert_eq!(
            filter_style("color: red !important"),
            Some("color:red".to_string())
        );
    }

    /// Outlook's RTL paragraphs carry their direction only in the style.
    #[test]
    fn keeps_right_to_left_direction() {
        assert_eq!(
            filter_style("text-align:right;direction:rtl;unicode-bidi:embed"),
            Some("text-align:right;direction:rtl;unicode-bidi:embed".to_string())
        );
        let s = sanitize_email_html("<p dir=\"rtl\">سلام</p>", 1, false);
        assert!(s.html.contains("dir=\"rtl\""));
    }

    #[test]
    fn drops_bidi_overrides() {
        // An override shows the characters in an order other than the one
        // they are in — the classic way to dress one link up as another.
        assert_eq!(filter_style("unicode-bidi: bidi-override"), None);
        assert_eq!(filter_style("unicode-bidi: isolate-override"), None);
        assert_eq!(
            filter_style("direction: inherit; color: red"),
            Some("color:red".to_string())
        );
    }

    #[test]
    fn style_filter_rejects_viewport_relative_height() {
        // Viewport/percentage heights feed the iframe auto-height loop.
        assert_eq!(filter_style("height: 100vh"), None);
        assert_eq!(filter_style("height: 100%"), None);
        assert_eq!(
            filter_style("height: 40px"),
            Some("height:40px".to_string())
        );
    }

    #[test]
    fn preheader_stays_hidden() {
        let s = sanitize_email_html(
            "<div style=\"display: none !important; max-width: 0px; overflow: hidden;\">spacer</div>",
            1,
            true,
        );
        assert!(s.html.contains("display:none"));
    }

    #[test]
    fn javascript_links_removed() {
        let s = sanitize_email_html("<a href=\"javascript:alert(1)\">x</a>", 1, true);
        assert!(!s.html.contains("javascript"));
    }

    #[test]
    fn plain_text_is_escaped_and_linkified() {
        let html = text_to_html("see <b> https://example.com/a.");
        assert!(html.contains("&lt;b&gt;"));
        assert!(html.contains("<a href=\"https://example.com/a\""));
    }
}
