import { getSetting, setSetting } from "../data/database";

export type ClipboardImportMode = "hint" | "auto" | "off";

export const CLIPBOARD_MODE_KEY = "video_import_clipboard_mode";
export const CLIPBOARD_TOKEN_KEY = "video_import_last_clipboard_token";

type Listener = (mode: ClipboardImportMode) => void;
const listeners = new Set<Listener>();

export function normalizeClipboardMode(value: unknown): ClipboardImportMode {
  return value === "auto" || value === "off" ? value : "hint";
}

export async function loadClipboardMode(): Promise<ClipboardImportMode> {
  return normalizeClipboardMode(await getSetting(CLIPBOARD_MODE_KEY).catch(() => ""));
}

export async function saveClipboardMode(mode: ClipboardImportMode): Promise<void> {
  const next = normalizeClipboardMode(mode);
  await setSetting(CLIPBOARD_MODE_KEY, next);
  listeners.forEach((listener) => listener(next));
}

export function subscribeClipboardMode(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export async function loadClipboardToken(): Promise<string> {
  return (await getSetting(CLIPBOARD_TOKEN_KEY).catch(() => "")) ?? "";
}

export async function saveClipboardToken(token: string): Promise<void> {
  if (!token) return;
  await setSetting(CLIPBOARD_TOKEN_KEY, token).catch(() => undefined);
}
