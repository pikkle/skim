//! The quoted original under a reply or forward, and the HTML that leaves
//! with a draft.
//!
//! A reply draft carries the original twice: as `> ` lines in its plain-text
//! twin, and with its own formatting in the HTML the composer edits — so the
//! recipient sees it the way it was written, and a comment typed in between
//! its lines keeps the formatting around it.

use crate::db::bodies;
use crate::mail::sanitize;
use rusqlite::{params, Connection, OptionalExtension};

/// The message being replied to or forwarded, as far as quoting needs it.
pub struct Original {
    /// "On 2026-12-15 09:30, Jane <jane@x.com> wrote:"
    pub header: String,
    pub text: String,
    pub html: Option<String>,
}

impl Original {
    /// The quote as it is put in a fresh draft, below the signature.
    pub fn plain(&self) -> String {
        let mut q = format!("\n\n{}\n", self.header);
        for line in self.text.lines() {
            q.push_str("> ");
            q.push_str(line);
            q.push('\n');
        }
        q
    }
}

/// Load what the quote of `message_id` is made of; `None` if there is no such
/// message. A body not fetched yet quotes as empty.
pub fn original(conn: &Connection, message_id: i64) -> rusqlite::Result<Option<Original>> {
    let row: Option<(Option<String>, Option<String>, i64)> = conn
        .query_row(
            "SELECT from_name, from_addr, date FROM messages WHERE id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((from_name, from_addr, date)) = row else {
        return Ok(None);
    };
    let (html, text) = bodies::get_body(conn, message_id)?.unwrap_or((None, None));
    let who = match (&from_name, &from_addr) {
        (Some(n), Some(a)) => format!("{n} <{a}>"),
        (_, Some(a)) => a.clone(),
        _ => "unknown sender".into(),
    };
    Ok(Some(Original {
        header: format!("On {}, {who} wrote:", format_date(date)),
        text: text.unwrap_or_default(),
        html: html.filter(|h| !h.trim().is_empty()),
    }))
}

/// Marks the part of a composer document that the AI co-author leaves alone:
/// the signature and the quoted original. Stripped again on the way out.
pub const TAIL_ATTR: &str = "data-skim-tail";

/// The HTML a fresh reply or forward opens with: an empty line to write on,
/// then the signature and the original, quoted with its formatting (or as
/// text, when it had none).
pub fn reply_html(signature: Option<&str>, original: &Original) -> String {
    let signature = signature
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("<div><br></div><div>-- <br>{}</div>", text_to_html(s)))
        .unwrap_or_default();
    let quoted = match &original.html {
        Some(html) => sanitize::sanitize_outgoing_html(html),
        None => text_to_html(&original.text),
    };
    format!(
        "<div><br></div><div {TAIL_ATTR}=\"\">{signature}<div><br></div><div>{}</div>\
         <blockquote type=\"cite\" style=\"margin:0 0 0 0.8ex;border-left:1px solid #ccc;padding-left:1ex\">\
         {quoted}</blockquote></div>",
        escape(&original.header),
    )
}

/// A draft's HTML as it is sent: sanitized once more (it went through an
/// editor), wrapped in a document, with the `cid:` images it refers to.
pub fn wire_html(body_html: &str) -> (String, Vec<String>) {
    let body = sanitize::sanitize_outgoing_html(body_html);
    let cids = referenced_cids(&body);
    let html = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"></head><body>\n{body}\n</body></html>\n"
    );
    (html, cids)
}

/// Plain text as HTML lines: escaped, links clickable, line breaks kept.
fn text_to_html(text: &str) -> String {
    sanitize::linkify(&escape(text)).replace('\n', "<br>\n")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Content ids of the `cid:` images in sanitized HTML, each once.
fn referenced_cids(html: &str) -> Vec<String> {
    let mut cids: Vec<String> = Vec::new();
    for (i, _) in html.match_indices("src=\"cid:") {
        let rest = &html[i + "src=\"cid:".len()..];
        let Some(end) = rest.find('"') else { continue };
        let cid = rest[..end].replace("&amp;", "&");
        if !cid.is_empty() && !cids.contains(&cid) {
            cids.push(cid);
        }
    }
    cids
}

fn format_date(unix: i64) -> String {
    // RFC-ish absolute date for the quote header; avoids locale machinery.
    let days = unix / 86400;
    let (y, m, d) = civil_from_days(days);
    let secs = unix % 86400;
    format!(
        "{y}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60
    )
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    // Howard Hinnant's algorithm.
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original(html: Option<&str>) -> Original {
        Original {
            header: "On 2026-12-15 09:30, Jane <jane@example.com> wrote:".into(),
            text: "Hello & bye\nSee the table".into(),
            html: html.map(str::to_string),
        }
    }

    #[test]
    fn a_reply_quotes_the_original_with_its_formatting() {
        let o = original(Some(
            "<p><b>Hello</b></p><script>x()</script><img src=\"cid:Logo@x\">",
        ));
        let html = reply_html(Some("Me"), &o);
        assert!(html.contains("<b>Hello</b>"));
        assert!(!html.contains("script"));
        assert!(html.contains("src=\"cid:Logo@x\""));
        assert!(html.contains("-- <br>Me"));
        assert!(html.contains("Jane &lt;jane@example.com&gt; wrote:"));
        // The writing line comes first, the tail after it.
        assert!(html.starts_with("<div><br></div><div data-skim-tail"));
    }

    #[test]
    fn a_plain_original_is_quoted_as_text() {
        let html = reply_html(None, &original(None));
        assert!(html.contains("Hello &amp; bye<br>"));
        assert!(!html.contains("-- <br>"));
    }

    #[test]
    fn the_sent_html_is_clean_and_lists_its_images() {
        let edited = "<div>Ok <span style=\"color:#1f4e9c\">noted</span></div>\
            <div data-skim-tail=\"\"><blockquote><img src=\"cid:Logo@x\"><img src=\"cid:Logo@x\">\
            <img onerror=\"x()\" src=\"https://e.com/a.png\"></blockquote></div>";
        let (html, cids) = wire_html(edited);
        assert!(html.starts_with("<!DOCTYPE html>"));
        // The user's colour survives, the editor's marker and handlers don't.
        assert!(html.contains("color:#1f4e9c"));
        assert!(!html.contains("data-skim-tail"));
        assert!(!html.contains("onerror"));
        assert!(html.contains("https://e.com/a.png"));
        assert_eq!(cids, vec!["Logo@x".to_string()]);
    }
}
