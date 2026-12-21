import type { CalendarEvent, RsvpStatus } from "../types/mail";

export function formatEventDateTimeRange(
  startTs: number,
  endTs: number,
  allDay: boolean,
): string {
  const start = new Date(startTs * 1000);
  const end = new Date(endTs * 1000);

  if (allDay) {
    const startStr = start.toLocaleDateString("ru-RU", {
      day: "numeric",
      month: "long",
      year: "numeric",
    });
    return `${startStr} · Весь день`;
  }

  const sameDay =
    start.getFullYear() === end.getFullYear() &&
    start.getMonth() === end.getMonth() &&
    start.getDate() === end.getDate();

  const datePart = start.toLocaleDateString("ru-RU", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
  const startTime = start.toLocaleTimeString("ru-RU", {
    hour: "2-digit",
    minute: "2-digit",
  });
  const endTime = end.toLocaleTimeString("ru-RU", {
    hour: "2-digit",
    minute: "2-digit",
  });

  if (sameDay) {
    return `${datePart}, ${startTime} – ${endTime}`;
  }

  const endDatePart = end.toLocaleDateString("ru-RU", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
  return `${datePart} ${startTime} – ${endDatePart} ${endTime}`;
}

export function rsvpLabel(status: RsvpStatus): string {
  switch (status) {
    case "accepted":
      return "Принято";
    case "tentative":
      return "Под вопросом";
    case "declined":
      return "Отклонено";
    default:
      return "Ожидает ответа";
  }
}

export interface CalendarDayGroup {
  dayKey: string;
  label: string;
  events: CalendarEvent[];
}

export function groupEventsByDay(events: CalendarEvent[]): CalendarDayGroup[] {
  const map = new Map<string, CalendarDayGroup>();
  const sorted = [...events].sort((a, b) => a.start_ts - b.start_ts);

  for (const ev of sorted) {
    const dt = new Date(ev.start_ts * 1000);
    const yyyy = dt.getFullYear();
    const mm = String(dt.getMonth() + 1).padStart(2, "0");
    const dd = String(dt.getDate()).padStart(2, "0");
    const dayKey = `${yyyy}-${mm}-${dd}`;
    let group = map.get(dayKey);
    if (!group) {
      group = {
        dayKey,
        label: dt.toLocaleDateString("ru-RU", {
          weekday: "short",
          day: "numeric",
          month: "long",
          year: "numeric",
        }),
        events: [],
      };
      map.set(dayKey, group);
    }
    group.events.push(ev);
  }

  return Array.from(map.values());
}

/**
 * Formats a Unix timestamp (seconds) into `YYYY-MM-DDTHH:MM` for `<input type="datetime-local">`.
 */
export function unixToLocalDatetimeInput(unixSecs: number): string {
  const dt = new Date(unixSecs * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())}T${pad(dt.getHours())}:${pad(dt.getMinutes())}`;
}
