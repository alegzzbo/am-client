import type { Folder } from "../types/mail";

export function senderAddress(email: string, displayName: string) {
  const name = displayName.trim();
  const addr = email.trim();
  if (!name || name.toLowerCase() === addr.toLowerCase() || /[<>\r\n]/.test(name)) return addr;
  const label = /[()@,;:."\\[\]]/.test(name) ? '"' + name.replace(/["\\]/g, "\\$&") + '"' : name;
  return label + " <" + addr + ">";
}

// Keep each server UID namespace independent. Only combine the two standard views.
export function mailboxViews(folders: Folder[]) {
  const views: (Folder & { memberIds: string[] })[] = [];
  for (const folder of folders) {
    const standard = folder.folder_type === "sent" || folder.folder_type === "drafts";
    const group = standard && !folder.name.includes(" · ") && views.find((v) =>
      v.account_id === folder.account_id && v.folder_type === folder.folder_type &&
      v.name === folder.name.replace(/ \(\d+\)$/, ""));
    if (group) {
      group.memberIds.push(folder.id);
      group.unread_count += folder.unread_count;
    } else {
      views.push({ ...folder, memberIds: [folder.id] });
    }
  }
  return views;
}
