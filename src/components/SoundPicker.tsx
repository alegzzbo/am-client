import { useRef, useState } from "react";
import { mailApi, formatCommandError } from "../lib/tauriApi";

// WebView decodes user-selected audio. Store only bounded PCM, never a path supplied by a rule.
async function importClip(file: File) {
  if (file.size > 16 * 1024 * 1024) throw new Error("Выберите аудиофайл до 16 МБ");
  const rate = 22050;
  const context = new OfflineAudioContext(1, rate, rate);
  const buffer = await context.decodeAudioData(await file.arrayBuffer());
  const samples = Math.min(buffer.length, rate * 30);
  const bytes = new Uint8Array(samples * 2);
  const view = new DataView(bytes.buffer);
  const channels = Array.from({ length: buffer.numberOfChannels }, (_, i) => buffer.getChannelData(i));
  for (let i = 0; i < samples; i++) {
    let v = 0;
    for (const channel of channels) v += channel[i];
    view.setInt16(i * 2, Math.round(32767 * Math.max(-1, Math.min(1, v / channels.length))), true);
  }
  let binary = "";
  for (let i = 0; i < bytes.length; i += 8192) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  }
  return mailApi.importSound(file.name, btoa(binary));
}

export function SoundPicker({ file, onChange, rule = false, sound = true, onBusy }: {
  file: string | null;
  onChange: (file: string | null) => void;
  rule?: boolean;
  sound?: boolean;
  onBusy?: (busy: boolean) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [sent, setSent] = useState(false);
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    onBusy?.(true);
    setError("");
    setSent(false);
    try { await action(); }
    catch (e) { setError(e instanceof DOMException ? "Не удалось прочитать аудиофайл" : formatCommandError(e)); }
    finally { setBusy(false); onBusy?.(false); }
  };
  return <div aria-busy={busy} className="min-w-0 flex-1 space-y-1.5 text-xs">
    <p className="truncate text-slate-300">{file ? file.slice(37, -4) : rule ? "Файл не выбран" : "Стандартный звук AM Client"}</p>
    <div className="flex flex-wrap items-center gap-2">
      <input hidden ref={input} type="file" accept="audio/*,.wav,.mp3,.ogg,.m4a"
        onChange={(e) => {
          const selected = e.target.files?.[0];
          e.target.value = "";
          if (selected) void run(async () => onChange(await importClip(selected)));
        }} />
      <button type="button" className="rounded border border-slate-600 px-2 py-1 hover:bg-slate-800"
        disabled={busy} onClick={() => input.current?.click()}>{busy ? "Подождите…" : "Выбрать файл"}</button>
      {file && !rule && <button type="button" className="text-slate-400" disabled={busy}
        onClick={() => { onChange(null); setSent(false); }}>Сбросить</button>}
      <button type="button" disabled={busy || (rule && !file)}
        className="rounded bg-blue-600 px-2 py-1 text-white disabled:opacity-50"
        onClick={() => void run(async () => {
          await mailApi.testNotification(file, sound, !rule);
          setSent(!rule);
        })}>{rule ? "Прослушать" : "Проверить уведомление"}</button>
    </div>
    <p className="text-[11px] text-slate-400">WAV, MP3 и другие аудиофайлы до 16 МБ. Воспроизводятся первые 30 секунд.</p>
    {sent && <p role="status" className="text-blue-200">Проверка отправлена в Windows. Если баннера нет, проверьте режим «Не беспокоить» и разрешения AM Client в разделе «Система → Уведомления».</p>}
    {error && <p role="alert" className="text-rose-300">{error}</p>}
  </div>;
}
