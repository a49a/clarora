import { DeviceEventEmitter, Platform } from "react-native";
import {
  findLocalVideoBySourceKey,
  markLocalVideoImported,
  savePendingVideo,
  type LocalVideo,
} from "../data/database";
import { getNativeModules } from "./platform";
import { pickAndPrepareLocalVideo } from "./localVideoFile";

export type VideoImportPlatform = "bilibili" | "unknown";

export type ParsedVideoLink = {
  platform: "bilibili";
  id: string;
  part: number;
  url: string;
  shortUrl?: string;
};

export type VideoImportPart = {
  number: number;
  title: string;
  durationMs: number;
};

export type ResolvedVideoImport = {
  platform: "bilibili";
  id: string;
  part: number;
  url: string;
  title: string;
  parts: VideoImportPart[];
  sourceKey: string;
};

export type PendingShare = {
  id: string;
  url: string;
  title?: string;
  receivedAt?: string;
};

type FetchLike = typeof fetch;

type NativeShareBridge = {
  pendingShares?: () => Promise<PendingShare[]>;
  ackShare?: (id: string) => void;
  hasClipboardUrl?: () => Promise<boolean>;
  getClipboardText?: () => Promise<string>;
  getClipboardChangeCount?: () => Promise<number>;
  getClipboardSnapshot?: () => Promise<{ text?: string; changeCount?: number; verified?: boolean }>;
};

let importClaimSeq = 0;
let lastImportClaimTime = 0;

/** Monotonic claim ticket used to distinguish overlapping Sheet saves. */
export function newVideoImportClaim(): string {
  ++importClaimSeq;
  // Date.now() can move backwards (clock correction); keep claims monotonic
  // within this process so a late action cannot reclaim an older row.
  lastImportClaimTime = Math.max(Date.now(), lastImportClaimTime + 1);
  return `${lastImportClaimTime.toString().padStart(13, "0")}-${importClaimSeq
    .toString()
    .padStart(6, "0")}`;
}

export class VideoImportError extends Error {
  readonly code: string;
  readonly retryable: boolean;
  constructor(code: string, message: string, retryable = false) {
    super(message);
    this.name = "VideoImportError";
    this.code = code;
    this.retryable = retryable;
  }
}

const B23_RE = /https?:\/\/(?:b23\.tv|bili2233\.cn)\/[A-Za-z0-9]+(?:\?[^#\s<>]*)?/i;
const BILI_FULL_RE = /https?:\/\/(?:www\.|m\.)?bilibili\.com\/video\/(BV[0-9A-Za-z]{10}|av[1-9][0-9]*)(?![0-9A-Za-z_])(?:\/?)(?:\?([^#\s<>]*))?(?=$|[\s<>"'#，。；！？、）)\]】」』])/i;
const BILI_ID_RE = /(?:^|[^0-9A-Za-z_])(BV[0-9A-Za-z]{10}|av[1-9][0-9]*)(?=$|[^0-9A-Za-z_])/;
const TRAILING_PUNCTUATION = /[，。；！？、）)\]】」』]+$/;

const metadataCache = new Map<string, Promise<{ title: string; parts: VideoImportPart[]; canonicalId: string }>>();

/** Extract a b23 link, a full bilibili video URL or a BV/av identifier. */
export function extractVideoLink(input: string): string | null {
  const text = input.trim();
  if (!text) return null;
  const b23 = B23_RE.exec(text)?.[0];
  if (b23) return b23.replace(TRAILING_PUNCTUATION, "");
  const full = BILI_FULL_RE.exec(text)?.[0];
  if (full) return full.replace(TRAILING_PUNCTUATION, "");
  // Do not rescue a bare BV/av token out of an invalid bilibili URL: a typo
  // such as /BV.../extra or BV..._junk must fail instead of silently picking P1.
  if (/https?:\/\//i.test(text)) return null;
  const id = BILI_ID_RE.exec(text)?.[1];
  return id ?? null;
}

/** Auto-popup must only accept a copied HTTP(S) Bilibili link, never a bare
 * BV/av token or a long note that merely contains one. */
export function isAutomaticClipboardLink(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed || trimmed.length > 2048) return false;
  // Bilibili's copy/share caption usually wraps the URL, so accept any short
  // text whose extracted link is an HTTP(S) Bilibili URL. Bare BV/av stays out.
  const link = extractVideoLink(trimmed);
  return !!link && /^https?:\/\//i.test(link);
}

function partFromQuery(query: string | undefined): number {
  if (!query) return 1;
  const match = /(?:^|&)(?:p|part)=([1-9][0-9]{0,4})(?:&|$)/.exec(query);
  return match ? Number(match[1]) : 1;
}

function queryFromUrl(link: string): string | undefined {
  const index = link.indexOf("?");
  if (index < 0) return undefined;
  return link.slice(index + 1).split("#")[0];
}

/** Parse a full bilibili URL or a bare BV/av token. */
export function parseVideoLink(link: string): ParsedVideoLink {
  const text = link.trim();
  const bare = /^(BV[0-9A-Za-z]{10}|av[1-9][0-9]*)$/.exec(text)?.[1];
  if (bare) {
    return {
      platform: "bilibili",
      id: bare,
      part: 1,
      url: `https://www.bilibili.com/video/${bare}`,
    };
  }
  const match = BILI_FULL_RE.exec(text);
  if (!match) {
    if (B23_RE.test(text)) {
      throw new VideoImportError("short_link", "正在解析 b23 短链接…", true);
    }
    throw new VideoImportError("unsupported_link", "未识别到 bilibili 视频链接");
  }
  const id = match[1];
  const part = partFromQuery(match[2]);
  return {
    platform: "bilibili",
    id,
    part,
    url: `https://www.bilibili.com/video/${id}${part > 1 ? `?p=${part}` : ""}`,
  };
}

export function sourceKeyFor(platform: string, id: string, part: number): string {
  return `${platform}:${id}:${part}`;
}

function b23Url(link: string): boolean {
  return B23_RE.test(link);
}

async function resolveShortLink(link: string, fetchImpl: FetchLike): Promise<string> {
  let response: Response;
  try {
    response = await fetchImpl(link, {
      method: "GET",
      redirect: "follow",
      headers: {
        "User-Agent": "Clarora-Mobile/1.0",
        Accept: "text/html,application/xhtml+xml",
      },
    });
  } catch {
    throw new VideoImportError(
      "short_link_offline",
      "短链接解析失败，请检查网络后重试",
      true
    );
  }
  const finalUrl = typeof response.url === "string" ? response.url : "";
  if (finalUrl && /bilibili\.com\/video\//i.test(finalUrl)) {
    return finalUrl;
  }
  // Some native fetch implementations hide the final URL; the redirect page
  // usually still contains the canonical link in its HTML.
  try {
    const text = await response.text();
    const match = BILI_FULL_RE.exec(text)?.[0];
    if (match) return match;
  } catch {
    // Fall through to a user-facing retryable error.
  }
  throw new VideoImportError(
    "short_link_failed",
    "短链接解析失败，请重试或粘贴完整视频链接",
    true
  );
}

async function fetchMetadata(
  id: string,
  fetchImpl: FetchLike
): Promise<{ title: string; parts: VideoImportPart[]; canonicalId: string }> {
  const cached = metadataCache.get(id);
  if (cached) return cached;
  const task = (async () => {
    const param = id.startsWith("av") ? `aid=${id.slice(2)}` : `bvid=${encodeURIComponent(id)}`;
    let response: Response;
    try {
      response = await fetchImpl(
        `https://api.bilibili.com/x/web-interface/view?${param}`,
        {
          method: "GET",
          headers: {
            Accept: "application/json",
            Referer: "https://www.bilibili.com/",
            "User-Agent": "Clarora-Mobile/1.0",
          },
        }
      );
    } catch {
      throw new VideoImportError("metadata_offline", "获取视频信息失败，请检查网络后重试", true);
    }
    if (!response.ok) {
      throw new VideoImportError("metadata_http", "视频信息暂时不可用，请稍后重试", true);
    }
    const payload = (await response.json()) as {
      code?: number;
      message?: string;
      data?: {
        title?: string;
        bvid?: string;
        aid?: number;
        pages?: Array<{ page?: number; part?: string; duration?: number }>;
      };
    };
    if (payload.code !== 0 || !payload.data) {
      throw new VideoImportError(
        "metadata_unavailable",
        payload.message || "视频不存在或暂时无法访问",
        payload.code === -404 ? false : true
      );
    }
    const data = payload.data;
    const title = (data.title || "").trim() || id;
    const canonicalId = /^BV[0-9A-Za-z]{10}$/.test(data.bvid || "")
      ? String(data.bvid)
      : Number.isFinite(data.aid) && Number(data.aid) > 0
        ? `av${data.aid}`
        : id;
    const pages = Array.isArray(data.pages) ? data.pages : [];
    const parts: VideoImportPart[] =
      pages.length > 0
        ? pages
            .map((page, index) => ({
              number: Number(page.page) > 0 ? Number(page.page) : index + 1,
              title: (page.part || "").trim() || `P${index + 1}`,
              durationMs: Math.max(0, Math.round(Number(page.duration ?? 0) * 1000)),
            }))
            .sort((left, right) => left.number - right.number)
        : [{ number: 1, title: "P1", durationMs: 0 }];
    return { title, parts, canonicalId };
  })();
  metadataCache.set(id, task);
  task.catch(() => metadataCache.delete(id));
  return task;
}

/** Parse, resolve short links and fetch title/parts for the confirmation sheet. */
export async function resolveVideoImport(
  input: string,
  fetchImpl: FetchLike = fetch
): Promise<ResolvedVideoImport> {
  const link = extractVideoLink(input);
  if (!link) {
    throw new VideoImportError(
      "invalid_link",
      "没有识别到视频链接；可粘贴 b23.tv 短链、完整 bilibili 链接或 BV 号"
    );
  }
  const shortQueryPart = b23Url(link) ? partFromQuery(queryFromUrl(link)) : 1;
  const resolvedUrl = b23Url(link) ? await resolveShortLink(link, fetchImpl) : link;
  const parsed = parseVideoLink(resolvedUrl);
  // A short link may carry the selected part in its own query string even when
  // the redirect target drops it (or points at P1).
  const requestedPart = parsed.part > 1 ? parsed.part : shortQueryPart;
  const metadata = await fetchMetadata(parsed.id, fetchImpl);
  const found = metadata.parts.find((item) => item.number === requestedPart);
  if (!found) {
    throw new VideoImportError(
      "part_missing",
      `视频没有 P${requestedPart}；可选分 P：${metadata.parts.map((item) => `P${item.number}`).join("、")}`
    );
  }
  const part = found.number;
  const canonicalId = metadata.canonicalId;
  const url = `https://www.bilibili.com/video/${canonicalId}${part > 1 ? `?p=${part}` : ""}`;
  return {
    platform: "bilibili",
    id: canonicalId,
    part,
    url,
    title: metadata.title,
    parts: metadata.parts,
    sourceKey: sourceKeyFor("bilibili", canonicalId, part),
  };
}

/** Jump to an already selected part without a second metadata request. */
export function withSelectedPart(
  resolved: ResolvedVideoImport,
  part: number
): ResolvedVideoImport {
  if (!resolved.parts.some((item) => item.number === part)) return resolved;
  return {
    ...resolved,
    part,
    sourceKey: sourceKeyFor(resolved.platform, resolved.id, part),
    url: `https://www.bilibili.com/video/${resolved.id}${part > 1 ? `?p=${part}` : ""}`,
  };
}

export function pendingInputFor(resolved: ResolvedVideoImport) {
  return {
    source_key: resolved.sourceKey,
    source_platform: resolved.platform,
    source_id: resolved.id,
    source_part: resolved.part,
    source_url: resolved.url,
    name: resolved.parts.find((part) => part.number === resolved.part)?.title
      ? `${resolved.title} · ${resolved.parts.find((part) => part.number === resolved.part)?.title}`
      : resolved.title,
  };
}

export async function saveResolvedVideoPending(
  resolved: ResolvedVideoImport,
  claim?: string,
  confirmed = false
) {
  return savePendingVideo(pendingInputFor(resolved), claim, confirmed);
}

export async function findExistingVideo(
  resolved: ResolvedVideoImport
): Promise<LocalVideo | null> {
  return findLocalVideoBySourceKey(resolved.sourceKey);
}

/** The user picked a file for a pending row; only mark it imported after validation. */
export async function attachLocalFileToPending(
  pending: LocalVideo,
  stillCurrent?: () => boolean
): Promise<LocalVideo | null> {
  const picked = await pickAndPrepareLocalVideo();
  if (!picked) return null;
  // The OS picker can outlive the Sheet that opened it. Check ownership before
  // writing a ready row, so a cancelled A cannot overwrite the newer B.
  if (stillCurrent && !stillCurrent()) return null;
  return markLocalVideoImported(pending.id, picked.name, picked.uri, stillCurrent);
}

function nativeShareBridge(): NativeShareBridge | undefined {
  return getNativeModules().RNMobileVideoShare as NativeShareBridge | undefined;
}

export async function takePendingShares(): Promise<PendingShare[]> {
  if (Platform.OS !== "android" && Platform.OS !== "ios") return [];
  const bridge = nativeShareBridge();
  if (!bridge?.pendingShares) return [];
  try {
    const shares = await bridge.pendingShares();
    return Array.isArray(shares) ? shares.filter((item) => !!item?.url) : [];
  } catch {
    return [];
  }
}

export function ackPendingShare(id: string): void {
  try {
    nativeShareBridge()?.ackShare?.(id);
  } catch {
    // The share queue is best-effort; a stale id is harmless.
  }
}

export function subscribePendingShares(listener: () => void): () => void {
  if (Platform.OS !== "android" && Platform.OS !== "ios") return () => {};
  const subscription = DeviceEventEmitter.addListener("ClaroraVideoShare", listener);
  return () => subscription.remove();
}

export async function hasPossibleClipboardUrl(): Promise<boolean> {
  // Android has no automatic hint: the only clipboard access there is an
  // explicit paste action.
  if (Platform.OS !== "ios") return false;
  const bridge = nativeShareBridge();
  if (!bridge?.hasClipboardUrl) return false;
  try {
    return await bridge.hasClipboardUrl();
  } catch {
    return false;
  }
}

export async function clipboardChangeCount(): Promise<number> {
  if (Platform.OS !== "ios") return 0;
  const bridge = nativeShareBridge();
  if (!bridge?.getClipboardChangeCount) return 0;
  try {
    return Number(await bridge.getClipboardChangeCount()) || 0;
  } catch {
    return 0;
  }
}

export type ClipboardSnapshot = { text: string; changeCount: number; verified: boolean };

/** Read text and its pasteboard version from one native call when available. */
export async function readClipboardSnapshot(): Promise<ClipboardSnapshot> {
  const bridge = nativeShareBridge();
  if (bridge?.getClipboardSnapshot) {
    try {
      const snapshot = await bridge.getClipboardSnapshot();
      const text = typeof snapshot?.text === "string" ? snapshot.text : "";
      const changeCount = Number(snapshot?.changeCount) || 0;
      return { text, changeCount, verified: snapshot?.verified === true };
    } catch {
      return { text: "", changeCount: 0, verified: false };
    }
  }
  const text = await readClipboardText();
  return { text, changeCount: await clipboardChangeCount(), verified: false };
}

export async function readClipboardText(): Promise<string> {
  const bridge = nativeShareBridge();
  if (!bridge?.getClipboardText) return "";
  try {
    return (await bridge.getClipboardText()) ?? "";
  } catch {
    return "";
  }
}
