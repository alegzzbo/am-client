export interface SanitizedEmailHtml {
  srcDoc: string;
  blockedExternalImages: number;
}

const DANGEROUS_TAG_PATTERN =
  /<\s*(script|iframe|object|embed|applet|form|base|meta|link|noscript|frame|frameset)\b[^>]*>[\s\S]*?<\s*\/\s*\1\s*>|<\s*(script|iframe|object|embed|applet|form|base|meta|link)\b[^>]*\/?>/gi;

const INLINE_EVENT_ATTR_PATTERN =
  /\s+on[a-z]+\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)/gi;

const JAVASCRIPT_URL_ATTR_PATTERN =
  /(\s+(?:href|src|action|xlink:href)\s*=\s*["'])\s*(?:javascript|vbscript):[^"']*(["'])/gi;

const EXTERNAL_IMG_SRC_PATTERN =
  /(<img\b[^>]*?\s+src\s*=\s*)(["'])(https?:\/\/[^"']+|\/\/[^"']+)\2/gi;

const EXTERNAL_SRCSET_PATTERN =
  /\s+srcset\s*=\s*(?:"[^"]*"|'[^']*')/gi;

const EXTERNAL_CSS_URL_PATTERN =
  /url\(\s*(?:["']?)(https?:\/\/[^)"']+|\/\/[^)"']+)(?:["']?)\s*\)/gi;

// Important declarations in the first layer take precedence over sender styles,
// including Outlook's table and font rules. Leave actual images untouched.
const DARK_READER_CSS = `
  @layer reader {
    :root, body {
      color-scheme: dark !important;
      background: #0b1120 !important;
      color: #e2e8f0 !important;
    }
    body * {
      background-color: transparent !important;
      color: inherit !important;
      -webkit-text-fill-color: currentColor !important;
    }
    a { color: #93c5fd !important; }
    blockquote { color: #cbd5e1 !important; border-left-color: #475569 !important; }
    pre, code, img[data-blocked-src] { background-color: #1e293b !important; }
    mark.am-search-hl { background-color: #fef08a !important; color: #0f172a !important; }
  }`;

/**
 * Sanitizes untrusted email HTML and constructs a complete sandboxed `srcdoc` document for
 * `<iframe sandbox="allow-same-origin">` (strictly without script execution).
 *
 * When `allowExternalImages` is `false`, external `http:`/`https:`/`//` image URLs and CSS
 * `url(...)` references are blocked both in markup and via a strict Content Security Policy,
 * preventing tracking pixels from firing.
 */
export function buildSafeEmailSrcDoc(
  rawHtml: string,
  allowExternalImages: boolean,
  highlightTerms: string[] = [],
  originalColors = false,
): SanitizedEmailHtml {
  let blockedExternalImages = 0;

  // 1. Strip dangerous tags, inline event handlers, and javascript:/vbscript: URLs.
  let cleaned = rawHtml
    .replace(DANGEROUS_TAG_PATTERN, "")
    .replace(INLINE_EVENT_ATTR_PATTERN, "")
    .replace(JAVASCRIPT_URL_ATTR_PATTERN, "$1#$2");

  // 2. When DOMParser is available in the browser, run an additional DOM-tree sanitization pass
  //    (handles malformed HTML / nested tags / unquoted attributes cleanly).
  if (typeof DOMParser !== "undefined") {
    const parser = new DOMParser();
    const doc = parser.parseFromString(cleaned, "text/html");

    const forbiddenSelector =
      "script, iframe, object, embed, applet, form, base, meta, link, frame, frameset";
    for (const node of Array.from(doc.querySelectorAll(forbiddenSelector))) {
      node.remove();
    }

    for (const el of Array.from(doc.querySelectorAll("*"))) {
      for (const attr of Array.from(el.attributes)) {
        const name = attr.name.toLowerCase();
        const val = attr.value.trim().toLowerCase();

        if (name.startsWith("on")) {
          el.removeAttribute(attr.name);
          continue;
        }
        if (
          (name === "href" || name === "src" || name === "xlink:href") &&
          (val.startsWith("javascript:") || val.startsWith("vbscript:"))
        ) {
          el.setAttribute(attr.name, "#");
          continue;
        }
        if (name === "href" && el.tagName === "A") {
          el.setAttribute("target", "_blank");
          el.setAttribute("rel", "noopener noreferrer");
        }
      }

      if (el.tagName === "IMG" && el.getAttribute("src")?.startsWith("//")) {
        el.setAttribute("src", "https:" + el.getAttribute("src"));
      }
      if (!allowExternalImages) {
        if (el.hasAttribute("srcset")) {
          if (!isExternalUrl(el.getAttribute("src") ?? "")) blockedExternalImages += 1;
          el.removeAttribute("srcset");
        }
        if (el.tagName === "IMG") {
          const src = el.getAttribute("src")?.trim() ?? "";
          if (isExternalUrl(src)) {
            blockedExternalImages += 1;
            el.setAttribute("data-blocked-src", src);
            el.removeAttribute("src");
            el.removeAttribute("srcset");
            if (!el.getAttribute("alt")) {
              el.setAttribute("alt", "[Изображение заблокировано]");
            }
          }
        }
        const styleAttr = el.getAttribute("style");
        if (styleAttr && EXTERNAL_CSS_URL_PATTERN.test(styleAttr)) {
          EXTERNAL_CSS_URL_PATTERN.lastIndex = 0;
          el.setAttribute(
            "style",
            styleAttr.replace(EXTERNAL_CSS_URL_PATTERN, () => {
              blockedExternalImages += 1;
              return "none";
            }),
          );
        }
      }

      // Inline !important overrides even layered rules.
      if (!originalColors && el instanceof HTMLElement && el.hasAttribute("style")) {
        for (const prop of ["background-color", "color", "-webkit-text-fill-color"]) {
          if (el.style.getPropertyPriority(prop) === "important") {
            el.style.removeProperty(prop);
          }
        }
      }
    }

    // Preserve safe <style> blocks (stripping external url() if images are blocked).
    const styleBlocks: string[] = [];
    for (const styleEl of Array.from(doc.querySelectorAll("style"))) {
      let css = styleEl.textContent ?? "";
      if (!allowExternalImages) {
        css = css.replace(EXTERNAL_CSS_URL_PATTERN, () => {
          blockedExternalImages += 1;
          return "none";
        });
      }
      styleBlocks.push(css);
      styleEl.remove();
    }

    const headStyles =
      styleBlocks.length > 0 ? `<style>${styleBlocks.join("\n")}</style>` : "";
    if (highlightTerms.length > 0) {
      highlightDomTextNodes(doc, doc.body, highlightTerms);
    }
    cleaned = `${headStyles}${doc.body.innerHTML}`;
  } else {
    if (!allowExternalImages) {
      // Pure string pass (used in Node unit tests without DOMParser).
      cleaned = cleaned
        .replace(
          EXTERNAL_IMG_SRC_PATTERN,
          (_match, prefix: string, quote: string, url: string) => {
            blockedExternalImages += 1;
            return `${prefix}${quote}${quote} data-blocked-src=${quote}${url}${quote}`;
          },
        )
        .replace(EXTERNAL_SRCSET_PATTERN, "")
        .replace(EXTERNAL_CSS_URL_PATTERN, () => {
          blockedExternalImages += 1;
          return "none";
        });
    }
    if (highlightTerms.length > 0) {
      cleaned = highlightHtmlTextStringFallback(cleaned, highlightTerms);
    }
  }

  const csp = allowExternalImages
    ? "default-src 'none'; img-src https: http: data: cid: blob:; style-src 'unsafe-inline'; font-src data:;"
    : "default-src 'none'; img-src data: cid: blob:; style-src 'unsafe-inline'; font-src data:;";

  const srcDoc = `<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8" />
<meta http-equiv="Content-Security-Policy" content="${csp}" />
<style>
  ${originalColors ? ":root { color-scheme: light; background: #fff; color: #0f172a; }" : DARK_READER_CSS}
  html, body {
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    font-size: 14px;
    line-height: 1.55;
    word-wrap: break-word;
    overflow-wrap: anywhere;
  }
  body { padding: 16px 20px; }
  img { max-width: 100%; height: auto; }
  img[data-blocked-src] {
    display: inline-block;
    padding: 4px 8px;
    border: 1px dashed #94a3b8;
    border-radius: 4px;
    background: #f8fafc;
    color: #64748b;
    font-size: 12px;
  }
  a { color: #2563eb; }
  blockquote {
    margin: 8px 0;
    padding-left: 12px;
    border-left: 3px solid #cbd5e1;
    color: #475569;
  }
  pre, code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    background: #f1f5f9;
    border-radius: 4px;
  }
  pre { padding: 10px 12px; overflow-x: auto; }
  table { max-width: 100%; border-collapse: collapse; }
  mark.am-search-hl { background: #fef08a; color: #0f172a; padding: 0 2px; border-radius: 2px; }
</style>
</head>
<body>${cleaned}</body>
</html>`;

  return { srcDoc, blockedExternalImages };
}

function isExternalUrl(url: string): boolean {
  const lower = url.toLowerCase();
  return (
    lower.startsWith("http://") ||
    lower.startsWith("https://") ||
    lower.startsWith("//")
  );
}

function buildHighlightRegex(terms: string[]): RegExp | null {
  const escaped = terms
    .filter((t) => t.trim().length >= 2)
    .map((t) => t.trim().replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (escaped.length === 0) return null;
  return new RegExp(`(${escaped.join("|")})`, "giu");
}

function highlightDomTextNodes(
  doc: Document,
  root: HTMLElement,
  terms: string[],
): void {
  const re = buildHighlightRegex(terms);
  if (!re) return;

  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const textNodes: Text[] = [];
  let current = walker.nextNode();
  while (current) {
    const parentTag = current.parentElement?.tagName;
    if (
      parentTag !== "STYLE" &&
      parentTag !== "SCRIPT" &&
      parentTag !== "MARK" &&
      current.nodeValue &&
      re.test(current.nodeValue)
    ) {
      re.lastIndex = 0;
      textNodes.push(current as Text);
    }
    current = walker.nextNode();
  }

  for (const node of textNodes) {
    const value = node.nodeValue ?? "";
    const parts = value.split(re);
    if (parts.length <= 1) continue;
    const frag = doc.createDocumentFragment();
    for (let i = 0; i < parts.length; i += 1) {
      const part = parts[i];
      if (!part) continue;
      if (i % 2 === 1) {
        const mark = doc.createElement("mark");
        mark.className = "am-search-hl";
        mark.textContent = part;
        frag.appendChild(mark);
      } else {
        frag.appendChild(doc.createTextNode(part));
      }
    }
    node.parentNode?.replaceChild(frag, node);
  }
}

function highlightHtmlTextStringFallback(html: string, terms: string[]): string {
  const re = buildHighlightRegex(terms);
  if (!re) return html;
  // Only replace text outside `<...>` HTML tags.
  return html
    .split(/(<[^>]+>)/g)
    .map((segment) => {
      if (segment.startsWith("<")) return segment;
      return segment.replace(re, '<mark class="am-search-hl">$1</mark>');
    })
    .join("");
}
