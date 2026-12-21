import type { TaskItem, TaskPriority } from "../types/mail";

export function isTaskOverdue(
  task: Pick<TaskItem, "status" | "due_ts">,
  nowUnixSecs = Math.floor(Date.now() / 1000),
): boolean {
  return task.status !== "done" && task.due_ts !== null && task.due_ts < nowUnixSecs;
}

export function priorityLabel(priority: TaskPriority): string {
  switch (priority) {
    case "high":
      return "Высокий";
    case "low":
      return "Низкий";
    default:
      return "Обычный";
  }
}

export function filterTasksByTab(
  tasks: TaskItem[],
  tab: "active" | "done" | "all",
): TaskItem[] {
  if (tab === "active") return tasks.filter((t) => t.status !== "done");
  if (tab === "done") return tasks.filter((t) => t.status === "done");
  return tasks;
}

export const NOTE_COLOR_PRESETS: ReadonlyArray<{ hex: string; label: string }> = [
  { hex: "#334155", label: "Графит" },
  { hex: "#1e3a5f", label: "Синий" },
  { hex: "#14532d", label: "Зелёный" },
  { hex: "#713f12", label: "Янтарный" },
  { hex: "#581c87", label: "Фиолетовый" },
  { hex: "#7f1d1d", label: "Бордовый" },
];
