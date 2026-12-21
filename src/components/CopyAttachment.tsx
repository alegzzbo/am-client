import { useState } from "react";
import { Check, Copy, Images, Loader } from "lucide-react";
import { previewType } from "../lib/attachmentUtils";
import { formatCommandError, mailApi } from "../lib/tauriApi";

async function copyImage(data: ArrayBuffer, type: string) {
  const image = await createImageBitmap(new Blob([data], { type }));
  try {
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("Не удалось открыть изображение");
    context.drawImage(image, 0, 0);
    const png = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error("Не удалось создать PNG")), "image/png"));
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
  } finally {
    image.close();
  }
}

export function CopyAttachment({ file, id, index }: {
  file: { filename: string; content_type: string }; id: string; index?: number;
}) {
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState("");
  const type = previewType(file);
  const button = (image: boolean) => {
    const label = image ? "Скопировать изображение" : "Скопировать файл";
    const Icon = busy ? Loader : done === label ? Check : image ? Images : Copy;
    return <button type="button" disabled={busy} title={label} aria-label={label + " " + file.filename}
      className="shrink-0 rounded px-1.5 py-1 text-blue-300 hover:bg-slate-800"
      onClick={async () => {
        setBusy(true);
        try {
          if (image) await copyImage(await mailApi.attachmentBytes(id, index), type);
          else await mailApi.copyAttachment(id, index);
          setDone(label);
          setTimeout(() => setDone(""), 1800);
        } catch (err) {
          window.alert("Не удалось скопировать. " + formatCommandError(err));
        } finally { setBusy(false); }
      }}><Icon size={15} className={busy ? "animate-spin" : ""}/></button>;
  };
  return <>{type.startsWith("image/") && button(true)}{button(false)}</>;
}
