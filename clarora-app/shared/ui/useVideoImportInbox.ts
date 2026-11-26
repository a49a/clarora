import { useCallback, useEffect, useRef, useState } from "react";
import { AppState, Platform } from "react-native";
import {
  ackPendingShare,
  clipboardChangeCount,
  hasPossibleClipboardUrl,
  readClipboardSnapshot,
  subscribePendingShares,
  takePendingShares,
} from "../services/videoImport";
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

  useEffect(() => {
    requestRef.current = request;
  }, [request]);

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
      if (Platform.OS !== "ios" || requestRef.current || clipboardUsedRef.current) return;
      const detection = ++clipboardDetectionSeqRef.current;
      const before = await clipboardChangeCount();
      if (before <= 0 || clipboardDismissedCountRef.current === before) return;
      if (await hasPossibleClipboardUrl()) {
        // Detection is asynchronous. Only publish a hint when both samples are
        // valid and identical; otherwise the dismissed version would be a guess.
        const after = await clipboardChangeCount();
        if (detection !== clipboardDetectionSeqRef.current) return;
        if (after <= 0 || after !== before) return;
        if (
          active &&
          !requestRef.current &&
          !clipboardUsedRef.current &&
          clipboardDismissedCountRef.current !== before
        ) {
          clipboardHintVersionRef.current = before;
          setClipboardHint(true);
        }
      }
    };

    consumeRef.current();
    const unsubscribeShares = subscribePendingShares(() => {
      consumeRef.current();
    });
    const appStateSubscription = AppState.addEventListener("change", (state) => {
      if (state !== "active") return;
      consumeRef.current();
      void checkClipboard();
    });
    return () => {
      active = false;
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
