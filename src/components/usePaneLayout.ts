import { useEffect, useRef, useState, type HTMLAttributes } from "react";
import { defaultWidths, fitWidths, minWidths, resizeWidths, type Widths } from "../lib/paneLayout";

const key = "am-client.pane-widths.v1";

function loadWidths(): Widths {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "null");
    return saved ? fitWidths(Infinity, saved) : defaultWidths;
  } catch {
    return defaultWidths;
  }
}

export function usePaneLayout() {
  const [preferred, setPreferred] = useState(loadWidths);
  const [width, setWidth] = useState(window.innerWidth);
  const drag = useRef<{ start: number; initial: Widths } | null>(null);
  const visible = fitWidths(width, preferred);

  useEffect(() => {
    const resize = () => setWidth(window.innerWidth);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);

  const save = (next: Widths) => {
    setPreferred(next);
    try { localStorage.setItem(key, JSON.stringify(next)); } catch { /* Session-only layout. */ }
  };

  function separator(pane: keyof Widths): HTMLAttributes<HTMLDivElement> {
    return {
      role: "separator", tabIndex: 0,
      "aria-orientation": "vertical",
      "aria-label": pane === "sidebar" ? "Изменить ширину панели папок" : "Изменить ширину списка писем",
      "aria-valuenow": visible[pane],
      "aria-valuemin": minWidths[pane],
      "aria-valuemax": resizeWidths(width, visible, pane, 1000)[pane],
      title: "Перетащите для изменения ширины. Двойной щелчок вернёт исходные размеры.",
      className: "w-1 shrink-0 touch-none cursor-col-resize bg-transparent hover:bg-blue-500/60 focus-visible:bg-blue-500",
      onPointerDown: e => {
        if (e.button !== 0 || !e.isPrimary) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { start: e.clientX, initial: visible };
      },
      onPointerMove: e => {
        if (!drag.current || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
        const { initial, start } = drag.current;
        setPreferred(resizeWidths(width, initial, pane, initial[pane] + e.clientX - start));
      },
      onLostPointerCapture: () => {
        if (drag.current) save(preferred);
        drag.current = null;
      },
      onDoubleClick: () => save(defaultWidths),
      onKeyDown: e => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        e.preventDefault();
        save(resizeWidths(width, visible, pane, visible[pane] + (e.key === "ArrowRight" ? 12 : -12)));
      },
    };
  }
  return { ...visible, separator };
}
