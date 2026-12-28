import { useEffect, useRef, useState } from "react";
import { Download, RefreshCw } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { formatCommandError, isTauriRuntime, mailApi } from "../lib/tauriApi";
import { hasActiveOutgoingSend } from "../lib/reader";
import { useMailStore } from "../store/useMailStore";
import type { SyncStatusSummary } from "../types/mail";

export function AppUpdates({
  syncStatus,
  isSending = false,
}: {
  syncStatus?: SyncStatusSummary;
  isSending?: boolean;
}) {
  const [version, setVersion] = useState("");
  const [available, setAvailable] = useState<string | null>(null);
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState("");
  const running = useRef(false);
  const editing = useMailStore(s => Boolean(s.composer));
  const hasUndoSend = useMailStore(s => Boolean(s.pendingUndoSend));
  const sendingActive = Boolean(isSending) || hasUndoSend || hasActiveOutgoingSend(syncStatus);
  const blocked = editing || sendingActive;

  async function check(manual: boolean, install: string | null = null) {
    if (running.current) return;
    running.current = true;
    if (manual) {
      setNotice("");
      setBusy(install ? "Загрузка обновления…" : "Проверка…");
    }
    try {
      const next = await mailApi.appUpdate(install);
      setAvailable(next);
      setNotice(!next && manual ? "Установлена последняя версия" : "");
    } catch (error) {
      if (manual) setNotice("Не удалось обновить приложение. " + formatCommandError(error));
    } finally {
      running.current = false;
      setBusy("");
    }
  }

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void getVersion().then(setVersion).catch(() => {});
    void check(false);
    const timer = setInterval(() => void check(false), 6 * 60 * 60 * 1000);
    return () => clearInterval(timer);
  }, []);

  return <div className="mt-2 text-center text-[11px]">
    <button type="button" disabled={Boolean(busy)} title="Проверить обновления на GitHub"
      className="inline-flex items-center gap-1 text-slate-400 hover:text-blue-300"
      onClick={() => void check(true)}>
      <RefreshCw size={11}/> {busy || ("Обновления · " + version)}
    </button>
    {available && !busy && <button type="button" disabled={blocked}
      className="mt-1 flex w-full items-center justify-center gap-1 rounded bg-blue-600 px-2 py-1.5 text-white disabled:bg-slate-800"
      onClick={() => {
        if (window.confirm("Установить AM Client " + available + "? Приложение будет перезапущено.")) {
          void check(true, available);
        }
      }}>
      <Download size={13}/> Установить {available}
    </button>}
    {available && blocked && (
      <p>
        {sendingActive
          ? "Дождитесь завершения отправки письма перед установкой обновления."
          : "Перед установкой закройте редактор письма."}
      </p>
    )}
    {notice && <p role="status" className="mt-1 break-words text-slate-300">{notice}</p>}
  </div>;
}
