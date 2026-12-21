export function opensInWindows(filename: string): boolean {
  return /\.(vsdx?|docx?|xlsx?|pptx?|odt|ods|odp)$/i.test(filename);
}

export function normalizeCid(value: string) {
  let id = value.trim().replace(/^cid:/i, "");
  try { id = decodeURIComponent(id); } catch { /* Keep malformed literal IDs. */ }
  return id.replace(/^<|>$/g, "").trim().toLowerCase();
}

export function previewType(file: { filename: string; content_type: string }): string {
  const mime = file.content_type.split(";")[0].trim().toLowerCase();
  if (mime === "message/rfc822" || mime === "message/global" || /\.eml$/i.test(file.filename)) {
    return "message/rfc822";
  }
  if (/^(image\/(png|jpe?g|gif|webp|bmp|avif|x-icon)|application\/pdf|text\/plain)$/.test(mime)) {
    return mime;
  }
  const ext = file.filename.split(".").pop()?.toLowerCase();
  if (ext && /^(png|jpe?g|gif|webp|bmp|avif)$/.test(ext)) {
    return "image/" + (ext === "jpg" ? "jpeg" : ext);
  }
  if (ext === "pdf") return "application/pdf";
  if (ext === "txt") return "text/plain";
  return "application/octet-stream";
}
