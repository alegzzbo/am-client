import type { Account, MailRule, NotificationSettings } from "../types/mail";

export type Profile = Omit<Account, "created_at" | "credential_ref">;
export interface SettingsFile {
  format: "am-client-settings-v1";
  preferences: NotificationSettings;
  accounts: Profile[];
  rules: MailRule[];
  templates: unknown[];
  signatures: unknown[];
  folders: unknown[];
  actions: unknown[];
  searches: unknown[];
}

export function parseSettings(text: string): SettingsFile {
  const file = JSON.parse(text.replace(/^\uFEFF/, "")) as SettingsFile;
  const validPort = (v: number) => Number.isInteger(v) && v > 0 && v <= 65535;
  if (file?.format !== "am-client-settings-v1" || file.preferences?.scope_id !== "global" ||
      ![file.accounts, file.rules, file.templates, file.signatures, file.folders, file.actions, file.searches].every(Array.isArray) ||
      !file.accounts.every(a => typeof a.email === "string" && a.email.includes("@") &&
        typeof a.display_name === "string" && typeof a.imap_host === "string" && typeof a.smtp_host === "string" &&
        validPort(a.imap_port) && validPort(a.smtp_port) && ["password", "oauth2"].includes(a.auth_type))) {
    throw new Error("Выберите файл настроек AM Client версии 1.");
  }
  return file;
}

export async function readSettings(file: File) {
  if (file.size > 64 * 1024 * 1024) throw new Error("Файл настроек больше 64 МБ.");
  return parseSettings(await file.text());
}

export function saveSettings(file: SettingsFile) {
  const blob = new Blob([JSON.stringify(file, null, 2)], { type: "application/json" });
  if (blob.size > 64 * 1024 * 1024) throw new Error("Файл настроек больше 64 МБ. Уменьшите число звуков.");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = "AM-Client-settings.json";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 5000);
}
