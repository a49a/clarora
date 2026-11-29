import { uiText as t, useUiLang } from '../data/uiLanguage';
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ActivityIndicator,
  Modal,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import { useAppTheme } from "./ThemeContext";
import { clearPendingCancelled, deletePendingCancelledByClaim, deletePendingLocalVideo, deletePendingLocalVideoForClaims, markPendingCancelledBySource, type LocalVideo } from "../data/database";
import { attachLocalFileToPending, findExistingVideo, newVideoImportClaim, readClipboardSnapshot, resolveVideoImport, saveResolvedVideoPending, withSelectedPart, type ResolvedVideoImport, type VideoImportPlatform } from "../services/videoImport";

export type VideoImportRequest = {
  input?: string;
  source: "share" | "paste" | "manual";
  shareId?: string;
};

type Props = {
  request: VideoImportRequest | null;
  onClose: () => void;
  onImported: (video: LocalVideo) => void;
  onPendingSaved: (video: LocalVideo) => void;
  onClipboardUsed?: (version?: number, source?: VideoImportRequest) => void;
};

type Stage = "input" | "resolving" | "confirm";

function platformLabel(_platform: VideoImportPlatform): string {
  return "哔哩哔哩";
}

export default function VideoImportSheet({ request, onClose, onImported, onPendingSaved, onClipboardUsed }: Props) {
  const { theme } = useAppTheme();
  useUiLang();
  const styles = useMemo(() => makeStyles(theme), [theme]);
  const [stage, setStage] = useState<Stage>("input");
  const [input, setInput] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [resolved, setResolved] = useState<ResolvedVideoImport | null>(null);
  const [existing, setExisting] = useState<LocalVideo | null>(null);
  const [busy, setBusy] = useState(false);
  const [checkingExisting, setCheckingExisting] = useState(false);
  const requestSeqRef = useRef(0);
  const partSeqRef = useRef(0);
  const resolvedRef = useRef<ResolvedVideoImport | null>(null);
  const liveRequestRef = useRef<VideoImportRequest | null>(null);
  // Rows inserted by an action that was superseded while another Sheet was
  // visible. Cleanup is deferred until the Sheet closes, and remains guarded by
  // the action's own claim so it can never delete the newer action's row.
  const latePendingRef = useRef<Array<{ id: string; claim: string }>>([]);
  const confirmedIdsRef = useRef<Set<string>>(new Set());
  const activeSaveClaimRef = useRef<string | null>(null);
  const activeSaveStartedConfirmedRef = useRef(false);
  const pickerPendingRef = useRef(false);
  const closedRef = useRef(true);

  const reset = useCallback(() => {
    setStage("input");
    setInput("");
    setError(null);
    setResolved(null);
    setExisting(null);
    setCheckingExisting(false);
    setBusy(false);
  }, []);

  const closeSheet = useCallback((confirmed = false) => {
    // Invalidate every in-flight parse/part/picker result synchronously before
    // the parent can show the next queued share.
    ++requestSeqRef.current;
    ++partSeqRef.current;
    closedRef.current = true;
    // A picker that is still open owns its temporary row; deleting it from
    // close would race the later B save and lose the shared pending row. Do not
    // touch a row that was already confirmed before this action either.
    if (!confirmed && resolvedRef.current?.sourceKey) {
      void markPendingCancelledBySource(
        resolvedRef.current.sourceKey,
        activeSaveClaimRef.current ?? ""
      ).catch(() => {});
    }
    const late = latePendingRef.current;
    latePendingRef.current = [];
    const lateDeletes: Promise<void>[] = [];
    for (const entry of late) {
      // Preserve only rows explicitly confirmed by this Sheet (possibly by a
      // different request); unconfirmed rows from a cancelled action must not
      // survive a later close.
      if (confirmedIdsRef.current.has(entry.id)) continue;
      lateDeletes.push(
        deletePendingLocalVideoForClaims(entry.id, [
          entry.claim,
          activeSaveClaimRef.current ?? "",
        ]).catch(() => {})
      );
    }
    // The current save owns its row separately. Only after its queued late
    // deletes settle may its own cancelled claim be removed; otherwise a
    // concurrent confirmation UPDATE can be deleted before it lands.
    const claim = activeSaveClaimRef.current ?? "";
    void Promise.allSettled(lateDeletes)
      .then(() => {
        if (
          !confirmed &&
          !pickerPendingRef.current &&
          !activeSaveStartedConfirmedRef.current
        ) {
          return deletePendingCancelledByClaim(claim);
        }
      })
      .catch(() => {});
    activeSaveClaimRef.current = null;
    onClose();
  }, [onClose]);

  const resolve = useCallback(async (text: string, sequence?: number) => {
    const seq = sequence ?? ++requestSeqRef.current;
    const trimmed = text.trim();
    if (!trimmed) {
      if (seq === requestSeqRef.current) {
        setError(t("请先粘贴或输入视频链接", "Pega o escribe un enlace de vídeo"));
        setStage("input");
      }
      return;
    }
    setStage("resolving");
    setError(null);
    setResolved(null);
    setExisting(null);
    setCheckingExisting(false);
    try {
      const next = await resolveVideoImport(trimmed);
      // A cancel or a later parse must never rewrite the newer confirmation.
      if (seq !== requestSeqRef.current) return;
      const current = await findExistingVideo(next);
      if (seq !== requestSeqRef.current) return;
      setResolved(next);
      setExisting(current);
      setStage("confirm");
    } catch (e: any) {
      if (seq !== requestSeqRef.current) return;
      setError(e?.message || t("链接解析失败，请重试", "No se pudo leer el enlace. Inténtalo de nuevo."));
      setStage("input");
    }
  }, []);

  useEffect(() => {
    resolvedRef.current = resolved;
  }, [resolved]);

  useEffect(() => {
    liveRequestRef.current = request;
    closedRef.current = request == null;
  }, [request]);

  useEffect(() => {
    const seq = ++requestSeqRef.current;
    ++partSeqRef.current;
    reset();
    if (!request?.input) return;
    setInput(request.input);
    void resolve(request.input, seq);
  }, [request, reset, resolve]);

  const selectPart = useCallback(async (part: number) => {
    if (!resolved || busy) return;
    const seq = ++partSeqRef.current;
    const next = withSelectedPart(resolved, part);
    setResolved(next);
    setExisting(null);
    setCheckingExisting(true);
    try {
      const current = await findExistingVideo(next);
      if (seq === partSeqRef.current) setExisting(current);
    } catch (e: any) {
      if (seq === partSeqRef.current) setError(e?.message || t("读取视频记录失败", "No se pudo cargar el vídeo"));
    } finally {
      if (seq === partSeqRef.current) setCheckingExisting(false);
    }
  }, [busy, resolved]);

  const pasteClipboard = useCallback(async () => {
    setError(null);
    const sequence = ++requestSeqRef.current;
    const snapshot = await readClipboardSnapshot();
    if (sequence !== requestSeqRef.current) return;
    if (snapshot.verified) {
      onClipboardUsed?.(snapshot.changeCount, request ?? undefined);
    }
    const text = snapshot.text;
    if (!text.trim()) {
      setError(t("剪贴板里没有可读取的文字，请长按输入框手动粘贴", "No se pudo leer el portapapeles. Mantén pulsado el campo para pegar."));
      return;
    }
    setInput(text);
    await resolve(text, sequence);
  }, [onClipboardUsed, request, resolve]);

  const savePending = useCallback(async () => {
    if (!resolved || busy || checkingExisting) return;
    const target = resolved;
    const requestSequence = requestSeqRef.current;
    const saveClaim = newVideoImportClaim();
    activeSaveClaimRef.current = saveClaim;
    activeSaveStartedConfirmedRef.current = false;
    setBusy(true);
    setError(null);
    try {
      const current = await findExistingVideo(target);
      if (requestSequence !== requestSeqRef.current) return;
      activeSaveStartedConfirmedRef.current = current?.import_confirmed === 1;
      if (current?.import_state === "ready") {
        onImported(current);
        closeSheet(true);
        return;
      }
      const saved = await saveResolvedVideoPending(target, saveClaim, true);
      if (requestSequence !== requestSeqRef.current) {
        if (!saved.created || confirmedIdsRef.current.has(saved.id)) return;
        if (liveRequestRef.current && !closedRef.current) {
          latePendingRef.current.push({ id: saved.id, claim: saveClaim });
        } else {
          await deletePendingLocalVideoForClaims(saved.id, [saveClaim]).catch(() => {});
        }
        return;
      }
      onPendingSaved({ ...saved, import_confirmed: 1 });
      confirmedIdsRef.current.add(saved.id);
      void clearPendingCancelled(saved.id).catch(() => {});
      closeSheet(true);
    } catch (e: any) {
      if (requestSequence === requestSeqRef.current) {
        setError(e?.message || t("保存待导入视频失败", "No se pudo guardar el enlace"));
      }
    } finally {
      if (activeSaveClaimRef.current === saveClaim) activeSaveClaimRef.current = null;
      if (requestSequence === requestSeqRef.current) setBusy(false);
    }
  }, [busy, checkingExisting, closeSheet, onImported, onPendingSaved, resolved]);

  const chooseLocal = useCallback(async () => {
    if (!resolved || busy || checkingExisting) return;
    const target = resolved;
    const requestSequence = requestSeqRef.current;
    const saveClaim = newVideoImportClaim();
    activeSaveClaimRef.current = saveClaim;
    activeSaveStartedConfirmedRef.current = false;
    pickerPendingRef.current = false;
    setBusy(true);
    setError(null);
    try {
      const current = await findExistingVideo(target);
      if (requestSequence !== requestSeqRef.current) return;
      activeSaveStartedConfirmedRef.current = current?.import_confirmed === 1;
      if (current?.import_state === "ready") {
        onImported(current);
        closeSheet(true);
        return;
      }
      const pending = await saveResolvedVideoPending(target, saveClaim);
      if (requestSequence !== requestSeqRef.current) {
        if (!pending.created || confirmedIdsRef.current.has(pending.id)) return;
        if (liveRequestRef.current && !closedRef.current) {
          latePendingRef.current.push({ id: pending.id, claim: saveClaim });
        } else {
          await deletePendingLocalVideoForClaims(pending.id, [saveClaim]).catch(() => {});
        }
        return;
      }
      pickerPendingRef.current = true;
      const imported = await attachLocalFileToPending(
        pending,
        () => requestSequence === requestSeqRef.current
      ).finally(() => {
        pickerPendingRef.current = false;
      });
      if (requestSequence !== requestSeqRef.current) {
        if (pending.created && !confirmedIdsRef.current.has(pending.id)) {
          await deletePendingLocalVideo(pending.id).catch(() => {});
        }
        return;
      }
      if (!imported) {
        // The picker was cancelled; keep the pending row if it was just created.
        if (pending.import_state === "pending" && !current) onPendingSaved(pending);
        return;
      }
      confirmedIdsRef.current.add(imported.id);
      void clearPendingCancelled(imported.id).catch(() => {});
      onImported(imported);
      closeSheet(true);
    } catch (e: any) {
      if (requestSequence === requestSeqRef.current) {
        setError(e?.message || t("关联本地视频失败，请重试", "No se pudo vincular el archivo. Inténtalo de nuevo."));
      }
    } finally {
      if (activeSaveClaimRef.current === saveClaim) activeSaveClaimRef.current = null;
      if (requestSequence === requestSeqRef.current) setBusy(false);
    }
  }, [busy, checkingExisting, closeSheet, onImported, onPendingSaved, resolved]);

  const activeExisting = existing?.source_key === resolved?.sourceKey ? existing : null;
  const openExisting = useCallback(async () => {
    if (!resolved || !activeExisting || activeExisting.import_state !== "ready") return;
    const requestSequence = requestSeqRef.current;
    const partSequence = partSeqRef.current;
    try {
      const current = await findExistingVideo(resolved);
      if (
        requestSequence !== requestSeqRef.current ||
        partSequence !== partSeqRef.current ||
        !request
      ) return;
      if (current?.import_state !== "ready") {
        setExisting(current);
        setError(t("这个视频刚刚被移回待导入，请重新选择本地文件。", "El vídeo volvió a la lista de pendientes. Elige un archivo local de nuevo."));
        return;
      }
      onImported(current);
      closeSheet(true);
    } catch (e: any) {
      if (
        requestSequence === requestSeqRef.current &&
        partSequence === partSeqRef.current &&
        request
      ) {
        setError(e?.message || t("读取这个视频的记录失败，请重试", "No se pudo cargar el vídeo. Inténtalo de nuevo."));
      }
    }
  }, [activeExisting, closeSheet, onImported, request, resolved]);

  return (
    <Modal visible={!!request} transparent animationType="slide" onRequestClose={() => closeSheet()}>
      <View style={styles.backdrop}>
        <Pressable style={styles.backdropTouch} onPress={() => closeSheet()} accessibilityLabel={t("关闭导入确认", "Cerrar la confirmación de importación")} />
        <View style={styles.sheet}>
          <View style={styles.handle} />
          <View style={styles.headingRow}>
            <View style={{ flex: 1 }}>
              <Text style={styles.eyebrow}>VIDEO IMPORT</Text>
              <Text style={styles.title}>{t("导入视频", "Importar vídeo")}</Text>
            </View>
            <Pressable accessibilityRole="button" accessibilityLabel={t("取消导入", "Cancelar importación")} onPress={() => closeSheet()} style={styles.closeBtn}>
              <Text style={styles.closeText}>{t("取消", "Cancelar")}</Text>
            </Pressable>
          </View>

          {stage === "input" && (
            <>
              <Text style={styles.hint}>
                支持 b23.tv 短链、完整 bilibili 链接、带标题的分享文案和分 P。解析后确认标题与选集，再决定导入方式。
              </Text>
              <TextInput
                value={input}
                onChangeText={(value) => {
                  setInput(value);
                  if (error) setError(null);
                }}
                multiline
                autoCapitalize="none"
                autoCorrect={false}
                placeholder={t("粘贴 B 站分享链接或 BV 号", "Pega un enlace de Bilibili o un código BV")}
                placeholderTextColor={theme.textMuted}
                style={styles.input}
                accessibilityLabel={t("视频链接输入框", "Enlace de vídeo")}
              />
              {error ? <Text style={styles.error}>{error}</Text> : null}
              <View style={styles.actions}>
                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={t("解析视频链接", "Leer enlace de vídeo")}
                  onPress={() => void resolve(input)}
                  style={({ pressed }) => [styles.primaryBtn, pressed && styles.pressed]}
                >
                  <Text style={styles.primaryText}>{t("解析链接", "Leer enlace")}</Text>
                </Pressable>
                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={t("读取剪贴板", "Leer portapapeles")}
                  onPress={() => void pasteClipboard()}
                  style={({ pressed }) => [styles.secondaryBtn, pressed && styles.pressed]}
                >
                  <Text style={styles.secondaryText}>{t("从剪贴板粘贴", "Pegar desde el portapapeles")}</Text>
                </Pressable>
              </View>
            </>
          )}

          {stage === "resolving" && (
            <View style={styles.loadingBox} accessibilityLabel={t("正在解析视频", "Leyendo información del vídeo")}>
              <ActivityIndicator color={theme.accent} />
              <Text style={styles.hint}>{t("正在解析短链并读取视频信息…", "Leyendo el enlace y los datos del vídeo…")}</Text>
            </View>
          )}

          {stage === "confirm" && resolved && (
            <>
              <Text style={styles.source}>{platformLabel(resolved.platform)} · {resolved.parts.length} 个分 P</Text>
              <Text style={styles.videoTitle} numberOfLines={3}>{resolved.title}</Text>
              <Text style={styles.linkText} numberOfLines={2}>{resolved.url}</Text>
              {resolved.parts.length > 1 ? (
                <>
                  <Text style={styles.sectionLabel}>{t("选集", "Episodios")}</Text>
                  <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.partsScroll}>
                    <View style={styles.partsRow}>
                      {resolved.parts.map((part) => {
                        const selected = part.number === resolved.part;
                        return (
                          <Pressable
                            key={part.number}
                            accessibilityRole="button"
                            accessibilityState={{ selected }}
                            accessibilityLabel={`选择 P${part.number} ${part.title}`}
                            onPress={() => void selectPart(part.number)}
                            style={[styles.partBtn, selected && styles.partBtnSelected]}
                          >
                            <Text style={[styles.partText, selected && styles.partTextSelected]} numberOfLines={1}>
                              P{part.number} · {part.title}
                            </Text>
                          </Pressable>
                        );
                      })}
                    </View>
                  </ScrollView>
                </>
              ) : null}
              {checkingExisting ? (
                <View style={styles.noticeBox}>
                  <Text style={styles.noticeText}>{t("正在读取该分集的记录…", "Cargando el episodio…")}</Text>
                </View>
              ) : activeExisting?.import_state === "ready" ? (
                <View style={styles.noticeBox}>
                  <Text style={styles.noticeText}>{t("这个视频已经导入，可直接打开。", "El vídeo ya está disponible para reproducirlo.")}</Text>
                </View>
              ) : activeExisting?.import_state === "pending" ? (
                <View style={styles.noticeBox}>
                  <Text style={styles.noticeText}>{t("这个视频已保存为待导入，选择本地文件后即可播放。", "El vídeo está pendiente. Elige un archivo local para reproducirlo.")}</Text>
                </View>
              ) : (
                <View style={styles.noticeBox}>
                  <Text style={styles.noticeText}>
                    手机端暂不下载平台原片（App Store 5.2.3 平台授权限制）。可先保存链接，稍后选择本地视频关联。
                  </Text>
                </View>
              )}
              {error ? <Text style={styles.error}>{error}</Text> : null}
              <View style={styles.actions}>
                {activeExisting?.import_state === "ready" ? (
                  <Pressable accessibilityRole="button" accessibilityLabel={t("打开已导入视频", "Abrir vídeo importado")} onPress={() => void openExisting()}
                    style={({ pressed }) => [styles.primaryBtn, pressed && styles.pressed]}>
                    <Text style={styles.primaryText}>{t("打开视频", "Abrir vídeo")}</Text>
                  </Pressable>
                ) : (
                  <>
                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel={t("选择本地视频并关联", "Elegir y vincular un vídeo local")}
                      disabled={busy || checkingExisting}
                      onPress={() => void chooseLocal()}
                      style={({ pressed }) => [styles.primaryBtn, (busy || checkingExisting) && styles.disabled, pressed && styles.pressed]}
                    >
                      {busy ? <ActivityIndicator color={theme.bg} /> : <Text style={styles.primaryText}>{t("选择本地视频", "Elegir vídeo local")}</Text>}
                    </Pressable>
                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel={t("保存为待导入", "Guardar para importar después")}
                      disabled={busy || checkingExisting}
                      onPress={() => void savePending()}
                      style={({ pressed }) => [styles.secondaryBtn, (busy || checkingExisting) && styles.disabled, pressed && styles.pressed]}
                    >
                      <Text style={styles.secondaryText}>{t("仅保存链接", "Guardar solo el enlace")}</Text>
                    </Pressable>
                  </>
                )}
              </View>
            </>
          )}
        </View>
      </View>
    </Modal>
  );
}

function makeStyles(theme: ReturnType<typeof useAppTheme>["theme"]) {
  return StyleSheet.create({
    backdrop: { flex: 1, justifyContent: "flex-end", backgroundColor: "rgba(0,0,0,0.45)" },
    backdropTouch: { flex: 1 },
    sheet: { backgroundColor: theme.bg, borderTopLeftRadius: 24, borderTopRightRadius: 24, paddingHorizontal: 20, paddingBottom: 28, paddingTop: 10, maxHeight: "88%" },
    handle: { alignSelf: "center", width: 40, height: 4, borderRadius: 2, backgroundColor: theme.border, marginBottom: 12 },
    headingRow: { flexDirection: "row", alignItems: "flex-start", gap: 12 },
    eyebrow: { fontSize: 11, letterSpacing: 1.4, color: theme.textMuted, fontWeight: "700" },
    title: { fontSize: 22, fontWeight: "700", color: theme.text, marginTop: 2 },
    closeBtn: { paddingHorizontal: 10, paddingVertical: 8 },
    closeText: { color: theme.textMuted, fontSize: 14 },
    hint: { color: theme.textSecondary, fontSize: 13, lineHeight: 19, marginTop: 10 },
    input: { marginTop: 14, minHeight: 96, borderWidth: 1, borderColor: theme.border, borderRadius: 14, padding: 12, color: theme.text, backgroundColor: theme.surface, textAlignVertical: "top", fontSize: 14 },
    error: { color: theme.danger, fontSize: 13, marginTop: 8 },
    actions: { flexDirection: "row", gap: 10, marginTop: 16, flexWrap: "wrap" },
    primaryBtn: { flexGrow: 1, minWidth: 140, minHeight: 46, borderRadius: 14, backgroundColor: theme.accent, alignItems: "center", justifyContent: "center", paddingHorizontal: 16 },
    primaryText: { color: theme.bg, fontWeight: "700", fontSize: 15 },
    secondaryBtn: { flexGrow: 1, minWidth: 120, minHeight: 46, borderRadius: 14, borderWidth: 1, borderColor: theme.border, alignItems: "center", justifyContent: "center", paddingHorizontal: 14, backgroundColor: theme.surface },
    secondaryText: { color: theme.text, fontWeight: "600", fontSize: 15 },
    loadingBox: { marginTop: 24, alignItems: "center", gap: 12 },
    source: { marginTop: 14, color: theme.accent, fontSize: 12, fontWeight: "700" },
    videoTitle: { marginTop: 6, color: theme.text, fontSize: 20, fontWeight: "700", lineHeight: 26 },
    linkText: { marginTop: 8, color: theme.textMuted, fontSize: 12 },
    sectionLabel: { marginTop: 16, color: theme.text, fontSize: 13, fontWeight: "700" },
    partsScroll: { marginTop: 8, maxHeight: 48 },
    partsRow: { flexDirection: "row", gap: 8, paddingRight: 8 },
    partBtn: { borderWidth: 1, borderColor: theme.border, borderRadius: 10, paddingHorizontal: 12, paddingVertical: 9, maxWidth: 190, backgroundColor: theme.surface },
    partBtnSelected: { borderColor: theme.accent, backgroundColor: theme.accent + "22" },
    partText: { color: theme.textSecondary, fontSize: 13 },
    partTextSelected: { color: theme.text, fontWeight: "700" },
    noticeBox: { marginTop: 14, borderRadius: 12, backgroundColor: theme.surface, borderWidth: 1, borderColor: theme.border, padding: 12 },
    noticeText: { color: theme.textSecondary, fontSize: 13, lineHeight: 19 },
    disabled: { opacity: 0.55 },
    pressed: { opacity: 0.75 },
  });
}
