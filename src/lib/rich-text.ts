// Text <-> HTML for the composer. The HTML is what the user edits and what is
// sent as text/html; the text is its plain twin (the text/plain part, the
// drafts list preview, and what the AI co-author reads and writes).

/** Marks the composer's tail — the signature and the quoted original — which
 *  the AI co-author never rewrites. Same name as `quote::TAIL_ATTR` in Rust. */
export const TAIL_ATTR = "data-skim-tail";

/** The RFC 3676 sign-off delimiter Rust puts above a signature. */
const SIG_MARK = "\n\n-- \n";

/** Split a plain body into the part being written and the tail that must
 *  survive a rewrite: the signature block, the quoted original, or both. */
export function splitTail(body: string): [string, string] {
  const quote = body.indexOf("\n\nOn ");
  const marks = [
    body.indexOf(SIG_MARK),
    quote >= 0 && body.slice(quote).includes(" wrote:\n") ? quote : -1,
  ].filter((i) => i >= 0);
  if (marks.length === 0) return [body, ""];
  const idx = Math.min(...marks);
  return [body.slice(0, idx), body.slice(idx)];
}

function escape(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

/** Plain lines as the blocks the editor itself makes: one `<div>` per line,
 *  an empty line as `<div><br></div>`. */
export function linesToHtml(text: string): string {
  return text
    .split("\n")
    .map((line) => `<div>${line ? escape(line) : "<br>"}</div>`)
    .join("");
}

/** The editor document for a draft that only has text (a fresh compose, or one
 *  from before the HTML composer): the writing area, then the tail. */
export function draftTextToHtml(body: string): string {
  const [top, tail] = splitTail(body);
  const head = linesToHtml(top.replace(/\n+$/, "") || "");
  return tail ? `${head}<div ${TAIL_ATTR}="">${linesToHtml(tail.replace(/^\n+/, ""))}</div>` : head;
}

const BLOCK = new Set([
  "ADDRESS", "ARTICLE", "ASIDE", "BLOCKQUOTE", "CENTER", "DD", "DIV", "DL", "DT",
  "FIGURE", "FOOTER", "H1", "H2", "H3", "H4", "H5", "H6", "HEADER", "HR", "LI",
  "OL", "P", "PRE", "SECTION", "TABLE", "TR", "UL",
]);
const SKIP = new Set(["SCRIPT", "STYLE", "HEAD", "TITLE"]);

/** The plain-text twin of editor content: blocks and `<br>` become line
 *  breaks, list items get a dash, quoted blocks get `> `. */
export function nodesToText(nodes: Iterable<Node>): string {
  let out = "";
  const newline = () => {
    if (out && !out.endsWith("\n")) out += "\n";
  };
  const walk = (n: Node, pre: boolean) => {
    if (n.nodeType === Node.TEXT_NODE) {
      const v = (n.nodeValue ?? "").replace(/ /g, " ");
      out += pre ? v : v.replace(/[ \t\r\n]+/g, " ");
      return;
    }
    if (!(n instanceof Element) || SKIP.has(n.tagName)) return;
    const tag = n.tagName;
    if (tag === "BR") {
      // A trailing <br> only holds an otherwise empty block open.
      const last = n.nextSibling === null && n.previousSibling !== null;
      if (!last) out += "\n";
      return;
    }
    if (tag === "BLOCKQUOTE") {
      newline();
      const inner = nodesToText(n.childNodes).replace(/\n+$/, "");
      out += inner
        .split("\n")
        .map((l) => (l ? `> ${l}` : ">"))
        .join("\n");
      out += "\n";
      return;
    }
    const block = BLOCK.has(tag);
    if (block) newline();
    if (tag === "LI") out += "- ";
    const isPre = pre || tag === "PRE";
    for (const c of Array.from(n.childNodes)) walk(c, isPre);
    if (tag === "TD" || tag === "TH") out += " ";
    if (block) newline();
  };
  for (const n of Array.from(nodes)) walk(n, false);
  return out
    .split("\n")
    .map((l) => (l === "-- " ? l : l.replace(/^ +| +$/g, "")))
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .replace(/\n+$/, "");
}
