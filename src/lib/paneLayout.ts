export const defaultWidths = { sidebar: 248, list: 370 };
export type Widths = typeof defaultWidths;
export const minWidths = { sidebar: 180, list: 260 };
const maxWidths = { sidebar: 400, list: 620 };
const reservedWidth = 400 + 2 * 4;

function bound(value: number, pane: keyof Widths) {
  return Number.isFinite(value)
    ? Math.max(minWidths[pane], Math.min(maxWidths[pane], Math.round(value)))
    : defaultWidths[pane];
}

// Reserve 400px for the reader and 4px per separator. Keep the user's
// preferred widths intact so maximizing the window restores the layout.
export function fitWidths(width: number, preferred: Widths): Widths {
  const sidebar = bound(preferred.sidebar, "sidebar");
  const list = bound(preferred.list, "list");
  const budget = Math.max(width - reservedWidth, minWidths.sidebar + minWidths.list);
  if (sidebar + list <= budget) return { sidebar, list };
  const free = budget - minWidths.sidebar - minWidths.list;
  const extra = sidebar + list - minWidths.sidebar - minWidths.list;
  const adjusted = minWidths.sidebar + Math.round(free * (sidebar - minWidths.sidebar) / extra);
  return { sidebar: adjusted, list: budget - adjusted };
}

export function resizeWidths(width: number, current: Widths, pane: keyof Widths, value: number): Widths {
  const sidebar = pane === "sidebar" ? Math.min(bound(value, pane), width - reservedWidth - minWidths.list) : current.sidebar;
  const list = Math.min(bound(pane === "list" ? value : current.list, "list"), width - reservedWidth - sidebar);
  return { sidebar: Math.max(minWidths.sidebar, sidebar), list: Math.max(minWidths.list, list) };
}
