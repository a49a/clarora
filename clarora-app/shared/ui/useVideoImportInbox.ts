import { useCallback, useEffect, useRef, useState } from "react";
import { AppState, Platform } from "react-native";
import {
  ackPendingShare,
  clipboardChangeCount,
  hasPossibleClipboardUrl,
  isAutomaticClipboardLink,
  readClipboardSnapshot,
  subscribePendingShares,
  takePendingShares,
} from "../services/videoImport";
import {
  loadClipboardMode,
  loadClipboardToken,
  normalizeClipboardMode,
  saveClipboardToken,
  subscribeClipboardMode,
  type ClipboardImportMode,
} from "../services/videoImportSettings";
import type { VideoImportRequest } from "./VideoImportSheet";

/**
 * Collects Android share intents and the iOS share-extension queue, and asks
 * the user once per clipboard version when the clipboard may contain a URL.
 * The clipboard content is never read until the user taps "粘贴链接".
 */
export function useVideoImportInbox(enabled: boolean) {
  const [request, setRequest] = useState<VideoImportRequest | null>(null);
  const [clipboardHint, setClipboardHint] = useState(false);
  const requestRef = useRef<VideoImportRequest | null>(null);
  const clipboardDismissedCountRef = useRef<number | null>(null);
  const clipboardUsedRef = useRef(false);
  const clipboardUsedCountRef = useRef<number | null>(null);
  const clipboardHintVersionRef = useRef<number | null>(null);
  const clipboardDetectionSeqRef = useRef(0);
  const consumeRef = useRef<() => void>(() => {});
  const consumeInFlightRef = useRef(false);
  const consumeAgainRef = useRef(false);
  const interactionSeqRef = useRef(0);
  const clipboardModeRef = useRef<ClipboardImportMode>("hint");
  const clipboardTokenRef = useRef("");

  useEffect(() => {
    requestRef.current = request;
  }, [request]);

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    void Promise.all([loadClipboardMode(), loadClipboardToken()]).then(([mode, token]) => {
      if (!active) return;
      clipboardModeRef.current = normalizeClipboardMode(mode);
      clipboardTokenRef.current = token;
    });
    const unsubscribe = subscribeClipboardMode((mode) => {
      clipboardModeRef.current = normalizeClipboardMode(mode);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [enabled]);

  const showRequest = useCallback((next: VideoImportRequest) => {
    // Publish to the ref synchronously; share events can otherwise consume a
    // queued item before React runs the request effect.
    requestRef.current = next;
    setRequest(next);
  }, []);

  const noteClipboardUsed = useCallback((version?: number, source?: VideoImportRequest) => {
    if (source && requestRef.current !== source) return;
    clipboardUsedRef.current = true;
    // Never sample a second version here: only an explicit, verified version
    // from the paste action may be suppressed on close.
    clipboardUsedCountRef.current = version && version > 0 ? version : null;
  }, []);

  const openManual = useCallback(() => {
    ++interactionSeqRef.current;
    clipboardUsedRef.current = false;
    clipboardUsedCountRef.current = null;
    clipboardHintVersionRef.current = null;
    setClipboardHint(false);
    showRequest({ source: "manual" });
  }, [showRequest]);

  const close = useCallback(() => {
    const current = requestRef.current;
    if (current?.source === "share" && current.shareId) {
      ackPendingShare(current.shareId);
    }
    ++interactionSeqRef.current;
    const usedClipboard =
      clipboardUsedRef.current || clipboardUsedCountRef.current !== null;
    const usedVersion = clipboardUsedCountRef.current;
    clipboardUsedRef.current = false;
    clipboardUsedCountRef.current = null;
    clipboardHintVersionRef.current = null;
    requestRef.current = null;
    setRequest(null);
    setClipboardHint(false);
    if (usedClipboard && usedVersion && usedVersion > 0) {
      clipboardDismissedCountRef.current = usedVersion;
    }
    // The native queue is acknowledged above. The request-null effect below
    // asks for the next queued share once the sheet has released this one.
  }, []);

  const pasteClipboard = useCallback(async () => {
    const sequence = ++interactionSeqRef.current;
    const snapshot = await readClipboardSnapshot();
    if (sequence !== interactionSeqRef.current || requestRef.current) return;
    clipboardUsedRef.current = snapshot.verified;
    if (snapshot.verified && snapshot.changeCount > 0) {
      clipboardUsedCountRef.current = snapshot.changeCount;
      clipboardTokenRef.current = `${Platform.OS}:${snapshot.changeCount}`;
      void saveClipboardToken(clipboardTokenRef.current);
    }
    const text = snapshot.text;
    setClipboardHint(false);
    if (!text.trim()) {
      showRequest({ source: "manual" });
      return;
    }
    showRequest({ input: text, source: "paste" });
  }, [showRequest]);

  const dismissClipboard = useCallback(() => {
    ++clipboardDetectionSeqRef.current;
    const hintVersion = clipboardHintVersionRef.current;
    if (hintVersion && hintVersion > 0) {
      clipboardDismissedCountRef.current = hintVersion;
      clipboardTokenRef.current = `${Platform.OS}:${hintVersion}`;
      void saveClipboardToken(clipboardTokenRef.current);
    }
    clipboardHintVersionRef.current = null;
    clipboardUsedRef.current = false;
    clipboardUsedCountRef.current = null;
    setClipboardHint(false);
  }, []);

  useEffect(() => {
    if (!enabled || request) return;
    const timer = setTimeout(() => consumeRef.current(), 0);
    return () => clearTimeout(timer);
  }, [enabled, request]);

  useEffect(() => {
    if (!enabled || (Platform.OS !== "android" && Platform.OS !== "ios")) return;
    let active = true;

    const consumeShares = async () => {
      if (!active || requestRef.current) return;
      if (consumeInFlightRef.current) {
        // A share event can arrive while an empty peek is still awaiting its
        // Promise. Remember the wake-up and drain again after that peek ends.
        consumeAgainRef.current = true;
        return;
      }
      consumeInFlightRef.current = true;
      let showedShare = false;
      try {
        const shares = await takePendingShares();
        if (!active || !shares.length || requestRef.current) return;
        const first = shares[0];
        ++interactionSeqRef.current;
        clipboardHintVersionRef.current = null;
        setClipboardHint(false);
        showRequest({ input: first.url, source: "share", shareId: first.id });
        showedShare = true;
      } finally {
        consumeInFlightRef.current = false;
        if (showedShare) {
          // The next item stays queued until the sheet closes and acks this one.
          consumeAgainRef.current = false;
        } else if (consumeAgainRef.current) {
          consumeAgainRef.current = false;
          // A re-enabled effect may own the new consumeRef; let it run even
          // though this old effect is no longer active.
          consumeRef.current();
        }
      }
    };
    consumeRef.current = () => {
      void consumeShares();
    };

    const checkClipboard = async () => {
      if (requestRef.current || clipboardUsedRef.current) return;
      const mode = clipboardModeRef.current;
      if (mode === "off") return;
      const detection = ++clipboardDetectionSeqRef.current;
      const before = await clipboardChangeCount();
      if (before <= 0 || clipboardDismissedCountRef.current === before) return;
      const token = `${Platform.OS}:${before}`;
      if (clipboardTokenRef.current === token) return;
      if (!(await hasPossibleClipboardUrl())) return;
      const after = await clipboardChangeCount();
      if (detection !== clipboardDetectionSeqRef.current) return;
      if (after <= 0 || after !== before) return;
      if (!active || requestRef.current || clipboardDismissedCountRef.current === before) return;
      if (mode === "auto") {
        // Explicit opt-in only: iOS may show a system paste prompt here.
        const snapshot = await readClipboardSnapshot();
        if (detection !== clipboardDetectionSeqRef.current) return;
        if (!snapshot.verified) return;
        clipboardTokenRef.current = token;
        void saveClipboardToken(token);
        if (isAutomaticClipboardLink(snapshot.text) && !requestRef.current) {
          ++interactionSeqRef.current;
          setClipboardHint(false);
          showRequest({ input: snapshot.text, source: "paste" });
        }
        return;
      }
      clipboardHintVersionRef.current = before;
      setClipboardHint(true);
    };

    consumeRef.current();
    const initial = setTimeout(() => void checkClipboard(), 120);
    const unsubscribeShares = subscribePendingShares(() => {
      consumeRef.current();
    });
    const appStateSubscription = AppState.addEventListener("change", (state) => {
      if (state !== "active") return;
      consumeRef.current();
      // Android needs the activity window to regain focus before the clip
      // description is available; a short delay avoids a false empty read.
      setTimeout(() => void checkClipboard(), 180);
    });
    return () => {
      active = false;
      clearTimeout(initial);
      consumeRef.current = () => {};
      unsubscribeShares();
      appStateSubscription.remove();
    };
  }, [enabled, showRequest]);

  return {
    request,
    clipboardHint,
    openManual,
    close,
    pasteClipboard,
    dismissClipboard,
    noteClipboardUsed,
  };
}
