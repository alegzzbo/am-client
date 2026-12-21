export type CommandPaletteCategory =
  | "action"
  | "folder"
  | "account"
  | "smart_folder"
  | "tag";

export interface CommandPaletteItem {
  id: string;
  category: CommandPaletteCategory;
  title: string;
  subtitle?: string;
  keywords?: string;
  shortcut?: string;
}

export type AttachmentCategory = "pdf" | "images" | "documents" | "archives" | "other";

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "heic"]);
const DOC_EXTS = new Set([
  "doc",
  "docx",
  "xls",
  "xlsx",
  "ppt",
  "pptx",
  "odt",
  "ods",
  "rtf",
  "txt",
  "csv",
  "md",
]);
const ARCHIVE_EXTS = new Set(["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz"]);

/**
 * Classifies an attachment by filename extension and MIME content-type for badges & filtering.
 */
export function classifyAttachmentCategory(
  filename: string,
  contentType: string,
): AttachmentCategory {
  const ct = contentType.toLowerCase();
  const dotIdx = filename.lastIndexOf(".");
  const ext = dotIdx >= 0 ? filename.slice(dotIdx + 1).toLowerCase() : "";

  if (ext === "pdf" || ct === "application/pdf") return "pdf";
  if (ct.startsWith("image/") || IMAGE_EXTS.has(ext)) return "images";
  if (
    ct.includes("zip") ||
    ct.includes("compressed") ||
    ct.includes("tar") ||
    ARCHIVE_EXTS.has(ext)
  ) {
    return "archives";
  }
  if (
    ct.includes("word") ||
    ct.includes("excel") ||
    ct.includes("spreadsheet") ||
    ct.includes("presentation") ||
    DOC_EXTS.has(ext)
  ) {
    return "documents";
  }
  return "other";
}

/**
 * Filters and ranks Command Palette items by multi-word Cyrillic/Latin query matching.
 * Title prefix matches rank first, followed by title substring matches, then subtitle/keyword matches.
 */
export function filterCommandPaletteItems<T extends CommandPaletteItem>(
  items: T[],
  rawQuery: string,
): T[] {
  const query = rawQuery.trim().toLowerCase();
  if (!query) return items;

  const tokens = query.split(/\s+/).filter(Boolean);
  const scored: Array<{ item: T; score: number }> = [];

  for (const item of items) {
    const titleLower = item.title.toLowerCase();
    const haystack = `${titleLower} ${(item.subtitle ?? "").toLowerCase()} ${(item.keywords ?? "").toLowerCase()}`;

    let allMatch = true;
    for (const token of tokens) {
      if (!haystack.includes(token)) {
        allMatch = false;
        break;
      }
    }
    if (!allMatch) continue;

    let score = 10;
    if (titleLower.startsWith(query)) {
      score = 100;
    } else if (titleLower.includes(query)) {
      score = 60;
    } else if (tokens.every((t) => titleLower.includes(t))) {
      score = 40;
    }
    scored.push({ item, score });
  }

  scored.sort((a, b) => b.score - a.score);
  return scored.map((entry) => entry.item);
}
