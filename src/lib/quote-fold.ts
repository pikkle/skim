// Fold the quoted history of a reply away, Apple Mail style: the message shows
// what was written this time, and one click unfolds the thread underneath —
// including anything the sender typed in between the quoted lines.
//
// Works on the already-sanitized HTML, parsed inert (nothing loads). The fold
// is a native <details>, so it opens inside the script-less message iframe.

/** Where each client starts its quote. Gmail and Outlook mark it with a class
 *  or an id (the sanitizer lets just these through); Apple Mail and
 *  Thunderbird with `<blockquote type="cite">`. */
const MARKERS = [
  "#appendonsend",
  "#divRplyFwdMsg",
  ".gmail_quote_container",
  ".gmail_quote",
  ".moz-cite-prefix",
  'blockquote[type="cite"]',
];

/** Outlook desktop's "From: …" header block, in the languages it ships in. */
const OUTLOOK_HEADER = /^(From|De|Von|Da|Van|Från|Fra|Od|От)\s?:/i;

/** A forward is the message itself, not history — never fold one. */
const FORWARDED = /forwarded|transf[ée]r|r[ée]exp[ée]di|weitergeleitet|inoltrat|reenviad|przekazan|пересланн/i;

/** An "On …, X wrote:" line sitting right above a quote belongs to it. */
function attribution(el: Element): boolean {
  const text = (el.textContent ?? "").trim();
  return text.length > 0 && text.length < 300 && /:\s*$/.test(text);
}

function quoteStart(body: HTMLElement): Element | null {
  const found: Element[] = [];
  for (const sel of MARKERS) {
    const el = body.querySelector(sel);
    if (el) found.push(el);
  }
  for (const div of Array.from(body.querySelectorAll('div[style*="border-top"]'))) {
    if (OUTLOOK_HEADER.test((div.textContent ?? "").trim())) {
      found.push(div);
      break;
    }
  }
  if (found.length === 0) return null;
  // The earliest in the document wins.
  found.sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1));
  let start = found[0];
  // Outlook web puts a rule above its header block.
  const prev = start.previousElementSibling;
  if (prev && (prev.tagName === "HR" || (start.tagName === "BLOCKQUOTE" && attribution(prev)))) {
    start = prev;
  }
  return start;
}

/** Plain text quoted with `> `: fold from the first quoted line, taking the
 *  attribution line above it along. False when there is nothing to fold. */
function foldPlain(pre: HTMLElement, label: (open: boolean) => string, doc: Document): boolean {
  const lines = pre.innerHTML.split("\n");
  let at = lines.findIndex((l) => l.startsWith("&gt;"));
  if (at <= 0) return false;
  if (/:\s*$/.test(lines[at - 1]) && lines[at - 1].trim()) at -= 1;
  const before = lines.slice(0, at).join("\n");
  if (!before.replace(/<[^>]*>/g, "").trim()) return false;
  const details = makeDetails(doc, label);
  const rest = doc.createElement("pre");
  rest.className = "skim-plain";
  rest.innerHTML = lines.slice(at).join("\n");
  details.appendChild(rest);
  pre.innerHTML = before.replace(/\n+$/, "");
  pre.after(details);
  return true;
}

function makeDetails(doc: Document, label: (open: boolean) => string): HTMLDetailsElement {
  const details = doc.createElement("details");
  details.className = "skim-quote";
  const summary = doc.createElement("summary");
  const show = doc.createElement("span");
  show.className = "show";
  show.textContent = label(false);
  const hide = doc.createElement("span");
  hide.className = "hide";
  hide.textContent = label(true);
  summary.append(show, hide);
  details.appendChild(summary);
  return details;
}

/** The message with its quoted history folded into a closed <details>, or the
 *  message unchanged when there is nothing to fold — no quote, a forward, or a
 *  quote with nothing written above it. */
export function foldQuote(html: string, label: (open: boolean) => string): string {
  const doc = new DOMParser().parseFromString(`<body>${html}</body>`, "text/html");
  const body = doc.body;

  const pre = body.querySelector("pre.skim-plain");
  if (pre && body.children.length === 1) {
    return foldPlain(pre as HTMLElement, label, doc) ? body.innerHTML : html;
  }

  const start = quoteStart(body);
  if (!start || start === body) return html;
  if (FORWARDED.test((start.textContent ?? "").slice(0, 300))) return html;

  // Only fold when something was written above the quote.
  const range = doc.createRange();
  range.setStart(body, 0);
  range.setEndBefore(start);
  const above = range.cloneContents();
  if (!(above.textContent ?? "").trim() && !above.querySelector?.("img")) return html;

  // Everything from the quote to the end goes in: an inline comment sits
  // between quote blocks, after the first one, not inside it.
  const details = makeDetails(doc, label);
  start.before(details);
  let node: Node | null = start;
  let parent: Node | null = details.parentNode;
  while (node) {
    const next: Node | null = node.nextSibling;
    details.appendChild(node);
    node = next;
    // Done with this level: continue with what follows the enclosing element.
    while (!node && parent && parent !== body) {
      node = parent.nextSibling;
      parent = parent.parentNode;
    }
  }
  return body.innerHTML;
}
