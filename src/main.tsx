import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { messageFromWindow } from "./lib/reader";
import { isTauriRuntime } from "./lib/tauriApi";
import "./index.css";

const queryClient = new QueryClient();
const readerId = isTauriRuntime() ? messageFromWindow(getCurrentWindow().label) : null;

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <App readerId={readerId} />
    </QueryClientProvider>
  </StrictMode>,
);
