import type { Folder } from "../types/mail";

export function senderAddress(email: string, displayName: string) {
  const name = displayName.trim();
  const addr = email.trim();
  if (!name || name.toLowerCase() === addr.toLowerCase() || /[<>\r\n]/.test(name)) return addr;
  const label = /[()@,;:."\\[\]]/.test(name) ? '"' + name.replace(/["\\]/g, "\\$&") + '"' : name;
  return label + " <" + addr + ">";
}

// Combine top-level standard folders (Inbox, Sent, Drafts, Spam, Trash) that share a localized
// role on servers with both English and localized Outlook mailboxes, while keeping nested
// subfolders (" · ") and each server folder's UID namespace independent via `memberIds`.
export function mailboxViews(folders: Folder[]) {
  const views: (Folder & { memberIds: string[] })[] = [];
  for (const folder of folders) {
    const standard = folder.folder_type !== "custom";
    const baseName = folder.name.replace(/ \(\d+\)$/, "");
    const canGroup = standard && !folder.name.includes(" · ");
    const group = canGroup && views.find((v) =>
      v.account_id === folder.account_id &&
      v.folder_type === folder.folder_type &&
      v.name === baseName,
    );
    if (group) {
      group.memberIds.push(folder.id);
      group.unread_count += folder.unread_count;
      if (folder.is_favorite) {
        group.is_favorite = true;
      }
    } else {
      views.push({
        ...folder,
        name: canGroup ? baseName : folder.name,
        memberIds: [folder.id],
      });
    }
  }
  return views;
}
