<script lang="ts">
  // The composer's body: an HTML document edited in place. No toolbar — the
  // browser's own editing does the work (Ctrl+B/I/U, lists via paste, undo),
  // and the reply's quoted original sits in the same document, so a comment can
  // be typed right between its lines.
  //
  // What goes in and out is the *wire* form of the HTML (`cid:` image sources,
  // remote images as they are). On screen, inline images resolve through the
  // app's cid protocol and remote ones stay blocked — composing must not ping a
  // sender's trackers any more than reading does.
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { draftTextToHtml, linesToHtml, nodesToText, TAIL_ATTR } from "../lib/rich-text";

  let {
    html,
    text,
    cidBase,
    placeholder = "",
    onchange,
  }: {
    /** The draft's HTML; null for a draft that only has text. */
    html: string | null;
    /** Its plain body — the starting point when there is no HTML. */
    text: string;
    /** The message a reply quotes, whose inline images the HTML refers to. */
    cidBase: number | null;
    placeholder?: string;
    onchange: (html: string, text: string) => void;
  } = $props();

  let root: HTMLDivElement;
  let empty = $state(false);

  const CID_URL = "http://skim-cid.localhost/";

  /** Wire HTML → nodes for the screen, parsed inert so no image loads early. */
  function toDisplay(wire: string): DocumentFragment {
    const doc = new DOMParser().parseFromString(wire, "text/html");
    for (const img of Array.from(doc.querySelectorAll("img"))) {
      const src = (img.getAttribute("src") ?? "").trim();
      if (/^cid:/i.test(src)) {
        const cid = src.slice(4).trim();
        img.setAttribute("data-skim-cid", cid);
        if (cidBase != null) img.setAttribute("src", `${CID_URL}${cidBase}/${encodeURIComponent(cid)}`);
        else img.removeAttribute("src");
      } else if (/^https?:/i.test(src)) {
        img.setAttribute("data-skim-src", src);
        img.removeAttribute("src");
      }
    }
    const frag = document.createDocumentFragment();
    for (const n of Array.from(doc.body.childNodes)) frag.appendChild(document.adoptNode(n));
    return frag;
  }

  /** What is on screen, back in wire form. */
  function toWire(): string {
    const copy = root.cloneNode(true) as HTMLElement;
    for (const img of Array.from(copy.querySelectorAll("img[data-skim-cid]"))) {
      img.setAttribute("src", `cid:${img.getAttribute("data-skim-cid")}`);
      img.removeAttribute("data-skim-cid");
    }
    for (const img of Array.from(copy.querySelectorAll("img[data-skim-src]"))) {
      img.setAttribute("src", img.getAttribute("data-skim-src") ?? "");
      img.removeAttribute("data-skim-src");
    }
    return copy.innerHTML;
  }

  function tail(): Element | null {
    return root.querySelector(`[${TAIL_ATTR}]`);
  }

  /** The top-level nodes above the tail: the part the user (or the AI) writes. */
  function topNodes(): Node[] {
    const t = tail();
    const nodes: Node[] = [];
    for (const n of Array.from(root.childNodes)) {
      if (t && (n === t || n.contains(t))) break;
      nodes.push(n);
    }
    return nodes;
  }

  function emit() {
    empty = nodesToText(topNodes()).trim() === "" && !tail();
    onchange(toWire(), nodesToText(root.childNodes));
  }

  /** The text written so far, without signature or quote. */
  export function getTopText(): string {
    return nodesToText(topNodes());
  }

  /** Replace what is written above the tail — the AI co-author's draft. */
  export function setTopText(value: string) {
    for (const n of topNodes()) root.removeChild(n);
    const frag = toDisplay(linesToHtml(value.replace(/\n+$/, "")));
    root.insertBefore(frag, root.firstChild);
    emit();
  }

  /** Replace the tail with plain text (a signature swapped with the mailbox). */
  export function setTailText(value: string) {
    tail()?.remove();
    const v = value.replace(/^\n+/, "");
    if (v) root.appendChild(toDisplay(`<div ${TAIL_ATTR}="">${linesToHtml(v)}</div>`));
    emit();
  }

  export function focus() {
    root.focus();
  }

  /** Pasted HTML (Word, Outlook, a web page) goes through the Rust sanitizer;
   *  plain text pastes natively; files are left to the composer, which
   *  attaches them. */
  async function onPaste(e: ClipboardEvent) {
    const data = e.clipboardData;
    const pasted = data?.getData("text/html");
    if (!pasted) return;
    e.preventDefault();
    e.stopPropagation();
    // Remember where to insert: the await hands the event loop back.
    const sel = window.getSelection();
    const range = sel && sel.rangeCount > 0 ? sel.getRangeAt(0).cloneRange() : null;
    let clean: string;
    try {
      clean = await api.sanitizePaste(pasted);
    } catch {
      return;
    }
    if (range && sel) {
      sel.removeAllRanges();
      sel.addRange(range);
    }
    const holder = document.createElement("div");
    holder.appendChild(toDisplay(clean));
    // insertHTML keeps the paste on the undo stack.
    document.execCommand("insertHTML", false, holder.innerHTML);
  }

  onMount(() => {
    root.appendChild(toDisplay(html ?? draftTextToHtml(text)));
    // Formatting as inline styles (a coloured span) rather than legacy tags.
    document.execCommand("styleWithCSS", false, "true");
    empty = getTopText().trim() === "" && !tail();
    // A fresh draft with nothing but a signature or a quote: start writing at
    // the top, not after the original.
    const sel = window.getSelection();
    if (sel && root.firstChild) {
      const r = document.createRange();
      r.setStart(root.firstChild, 0);
      r.collapse(true);
      sel.removeAllRanges();
      sel.addRange(r);
    }
  });
</script>

<div
  bind:this={root}
  class="editor"
  class:empty
  contenteditable="true"
  role="textbox"
  aria-multiline="true"
  tabindex="0"
  spellcheck="true"
  data-placeholder={placeholder}
  oninput={emit}
  onpaste={onPaste}
></div>

<style>
  .editor {
    position: relative;
    flex: 1;
    overflow-y: auto;
    padding: 16px 20px;
    font-size: 14px;
    line-height: 1.6;
    user-select: text;
    cursor: text;
    outline: none;
    overflow-wrap: anywhere;
  }
  .editor.empty::before {
    content: attr(data-placeholder);
    color: var(--text-faint);
    position: absolute;
    pointer-events: none;
  }
  /* The app's global reset zeroes every margin and padding; mail content
     needs the browser defaults back (lists, paragraphs, quotes). Inline
     styles from the mail still win over these. */
  .editor :global(*) {
    margin: revert;
    padding: revert;
    box-sizing: content-box;
  }
  /* Each line runs the way its own first letter does — a Persian reply above
     an English quote reads right in both. */
  .editor :global(div),
  .editor :global(p) {
    unicode-bidi: plaintext;
  }
  /* The quoted original was written against a white page: show it on one,
     dark theme or not, like the reader does. */
  .editor :global([data-skim-tail] > blockquote) {
    background: #fff;
    color: #1a1a1a;
    padding: 8px 12px;
    border-radius: 4px;
  }
  .editor :global(img) {
    max-width: 100%;
    height: auto;
  }
  /* A remote image, blocked while composing (it is still sent). */
  .editor :global(img[data-skim-src]) {
    display: inline-block;
    min-width: 24px;
    min-height: 16px;
    background: var(--hairline);
  }
</style>
