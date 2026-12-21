export const messageDragType = "application/x-am-client-messages";

export function draggedIds(id: string, selected: string[]): string[] {
  return selected.includes(id) ? selected : [id];
}

export function droppedIds(raw: string, rows: {id: string; folder_id: string}[], targets: string[]) {
  let ids: unknown;
  try { ids = JSON.parse(raw); } catch { return []; }
  if (!Array.isArray(ids)) return [];
  const wanted = new Set(ids);
  return rows.filter(row => wanted.has(row.id) && !targets.includes(row.folder_id)).map(row => row.id);
}
