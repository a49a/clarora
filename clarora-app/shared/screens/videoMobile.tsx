import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Alert,
  Platform,
  Pressable,
  ScrollView,
  StatusBar,
  StyleSheet,
  Text,
  View,
} from "react-native";
import { Details } from "../ui/Details";
import { learningDesign } from "../ui/learningDesign";
import { useAppTheme } from "../ui/ThemeContext";
import { MobileVideoPlayer, type MobileVideoHandle } from "../ui/MobileVideoPlayer";
import {
  deleteLocalVideo,
  getLocalVideo,
  listLocalVideos,
  localVideoClipCount,
  revertUnplayableLocalVideo,
  saveLocalVideo,
  setLocalVideoSubtitle,
  touchLocalVideo,
  type LocalVideo,
} from "../data/database";
import { cueLanguages, parseSubtitleCues, serializeSubtitleCues, type SubtitleCue } from "../data/subtitles";
import { DocumentPicker, FileSystem, nativePath } from "../services/platform";
import {
  beginSubtitleImport,
  beginVideoRemoval,
  endSubtitleImport,
  endVideoRemoval,
  isRemovingVideo,
  notifyVideoRemoved,
  notifyVideoSubtitleSaved,
  subscribeVideoRemoval,
  subscribeVideoSubtitleSaved,
  waitForSubtitleImport,
} from "../services/videoMediaCoordinator";
import RNFS from "../services/rnfs";
import { attachLocalFileToPending } from "../services/videoImport";

const RATES = [0.6, 0.8, 1.0, 1.25, 1.5];
const SEEK_STEP_MS = 2_000;
const LIST_LIMIT = 200;

export type MobileVideoScreenProps = {
  initialVideoId?: string | null;
  initialPositionMs?: number | null;
  onOpenSentenceSearch?: () => void;
  /** Opens the shared link-import sheet from the persistent video entry. */
  onRequestImport?: () => void;
  /** Incremented after the shared import sheet saves or imports a video. */
  refreshToken?: number;
};

function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  if (minutes >= 60) {
    const hours = Math.floor(minutes / 60);
    return `${hours}:${String(minutes % 60).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
  }
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

function videoName(path: string): string {
  const name = path.split(/[\\/]/).pop() || path;
  try {
    return decodeURIComponent(name);
  } catch {
    // A literal percent sign in the file name is not an escape sequence.
    return name;
  }
}

/** Remove only files that belong to the app's document storage. */
async function removeManagedVideoFile(uri: string | null | undefined): Promise<boolean> {
  if (!uri) return true;
  const root = nativePath(await FileSystem.getDocumentDirectoryAsync()).replace(/[\\/]+$/, "");
  const path = nativePath(uri);
  const managed = [`${root}/videos/`, `${root}/Clarora/Imports/`];
  if (!managed.some((prefix) => path.startsWith(prefix))) return true;
  // Check first so a missing attachment is already considered clean. Android
  // reports a missing unlink target as "File does not exist", not ENOENT.
  try {
    if (!(await RNFS.exists(path))) return true;
  } catch {
    return false;
  }
  try {
    await RNFS.unlink(path);
  } catch {
    // Some bridges throw after deleting; verify the result below.
  }
  try {
    return !(await RNFS.exists(path));
  } catch {
    return false;
  }
}

export default function MobileVideoScreen({
  initialVideoId,
  initialPositionMs,
  onOpenSentenceSearch,
  onRequestImport,
  refreshToken = 0,
}: MobileVideoScreenProps) {
  const { theme, scheme } = useAppTheme();
  const styles = useMemo(() => makeStyles(theme), [theme]);
  const playerRef = useRef<MobileVideoHandle>(null);
  const pendingSeekRef = useRef<number | null>(null);
  const barWidthRef = useRef(0);
  const currentIdRef = useRef<string | null>(null);
  const removedVideoIdsRef = useRef<Set<string>>(new Set());

  const [videos, setVideos] = useState<LocalVideo[]>([]);
  const [current, setCurrent] = useState<LocalVideo | null>(null);
  const [cues, setCues] = useState<SubtitleCue[]>([]);
  const [playing, setPlaying] = useState(false);
  const [rate, setRate] = useState(1.0);
  const [positionMs, setPositionMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [subtitlesVisible, setSubtitlesVisible] = useState(true);
  const [rangeStartMs, setRangeStartMs] = useState<number | null>(null);
  const [rangeEndMs, setRangeEndMs] = useState<number | null>(null);
  const [rangeLoop, setRangeLoop] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [initialLoadError, setInitialLoadError] = useState<string | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [subtitleError, setSubtitleError] = useState<string | null>(null);
  const [recentOpenError, setRecentOpenError] = useState<{ videoId: string; message: string } | null>(null);
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    currentIdRef.current = current?.id ?? null;
  }, [current?.id]);

  const showNotice = useCallback((message: string) => {
    setNotice(message);
    setTimeout(() => setNotice(null), 2400);
  }, []);

  const refresh = useCallback(async () => {
    const rows = (await listLocalVideos()).filter(
      (row) => !removedVideoIdsRef.current.has(row.id)
    );
    setVideos(rows);
    return rows;
  }, []);

  const reloadVideos = useCallback(async () => {
    try {
      await refresh();
      setListError(null);
    } catch (e: any) {
      setListError(`刷新视频列表失败：${e?.message ?? e}`);
    }
  }, [refresh]);

  useEffect(() => {
    if (refreshToken > 0) void reloadVideos();
  }, [refreshToken, reloadVideos]);

  const clearRemovedVideo = useCallback((videoId: string) => {
    if (currentIdRef.current !== videoId) return;
    currentIdRef.current = null;
    setPlaying(false);
    setCurrent(null);
    setCues([]);
    setPositionMs(0);
    setDurationMs(0);
    setRangeStartMs(null);
    setRangeEndMs(null);
    setRangeLoop(false);
    pendingSeekRef.current = null;
  }, []);

  const retryInitialLoad = useCallback(() => {
    setInitialLoadError(null);
    setLoadAttempt((attempt) => attempt + 1);
  }, []);

  const retryRecentOpen = useCallback(async () => {
    const entry = recentOpenError;
    if (!entry) return;
    try {
      await touchLocalVideo(entry.videoId);
      if (currentIdRef.current === entry.videoId) setRecentOpenError(null);
      await reloadVideos();
    } catch (e: any) {
      if (currentIdRef.current === entry.videoId) {
        setRecentOpenError({
          videoId: entry.videoId,
          message: `保存最近打开记录失败：${e?.message ?? e}`,
        });
      }
    }
  }, [recentOpenError, reloadVideos]);

  const retrySubtitle = useCallback(async () => {
    const id = currentIdRef.current;
    if (!id) {
      setSubtitleError(null);
      return;
    }
    try {
      const latest = await getLocalVideo(id);
      if (currentIdRef.current !== id) return;
      if (!latest) {
        clearRemovedVideo(id);
        setSubtitleError(null);
        await reloadVideos();
        return;
      }
      setCurrent(latest);
      setSubtitleError(null);
      await reloadVideos();
    } catch (e: any) {
      if (currentIdRef.current === id) {
        setSubtitleError(`刷新当前字幕失败：${e?.message ?? e}`);
      }
    }
  }, [clearRemovedVideo, reloadVideos]);

  useEffect(() => subscribeVideoRemoval((videoId) => {
    removedVideoIdsRef.current.add(videoId);
    setVideos((rows) => rows.filter((row) => row.id !== videoId));
    if (currentIdRef.current === videoId) {
      setSubtitleError(null);
      setRecentOpenError(null);
    }
    clearRemovedVideo(videoId);
    void reloadVideos();
  }), [clearRemovedVideo, reloadVideos]);

  useEffect(() => subscribeVideoSubtitleSaved((videoId) => {
    void (async () => {
      try {
        if (currentIdRef.current === videoId && !removedVideoIdsRef.current.has(videoId)) {
          const latest = await getLocalVideo(videoId);
          if (latest && currentIdRef.current === videoId && !removedVideoIdsRef.current.has(videoId)) {
            setCurrent(latest);
            setSubtitleError(null);
          }
        }
      } catch (e: any) {
        // The user may have switched away while this query was pending.
        if (currentIdRef.current === videoId && !removedVideoIdsRef.current.has(videoId)) {
          setSubtitleError(`刷新字幕失败：${e?.message ?? e}`);
        }
      }
      await reloadVideos();
    })();
  }), [reloadVideos]);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const rows = (await listLocalVideos()).filter(
          (row) => !removedVideoIdsRef.current.has(row.id)
        );
        if (!active) return;
        setVideos(rows);
        setListError(null);
        const target = initialVideoId
          ? await getLocalVideo(initialVideoId)
          : rows.find((row) => row.import_state !== "pending" && !row.video_uri.startsWith("pending://")) ?? null;
        if (!active) return;
        setInitialLoadError(null);
        setRecentOpenError(null);
        if (
          !target ||
          removedVideoIdsRef.current.has(target.id) ||
          target.import_state === "pending" ||
          target.video_uri.startsWith("pending://")
        ) return;
        setSubtitleError(null);
        currentIdRef.current = target.id;
        setCurrent(target);
        if (initialVideoId) {
          // Wait for onReady so playback starts at the searched sentence
          // instead of flashing the beginning of the video.
          pendingSeekRef.current = initialPositionMs ?? 0;
          setPlaying(false);
        }
        try {
          await touchLocalVideo(target.id);
        } catch (e: any) {
          if (active && currentIdRef.current === target.id) {
            setRecentOpenError({
              videoId: target.id,
              message: `保存最近打开记录失败：${e?.message ?? e}`,
            });
          }
        }
      } catch (e: any) {
        if (active) setInitialLoadError(`读取视频列表失败：${e?.message ?? e}`);
      }
    })();
    return () => {
      active = false;
    };
  }, [initialVideoId, initialPositionMs, loadAttempt]);

  useEffect(() => {
    let active = true;
    setCues([]);
    const uri = current?.subtitle_uri;
    if (!uri) return;
    void (async () => {
      try {
        const text = await FileSystem.readAsStringAsync(uri);
        const parsed = parseSubtitleCues(text);
        if (active && parsed.length) setCues(parsed);
      } catch {
        // A missing sidecar file simply means no subtitles for this video.
      }
    })();
    return () => {
      active = false;
    };
  }, [current?.id, current?.subtitle_uri]);

  const pickVideo = useCallback(async () => {
    setError(null);
    try {
      const result = await DocumentPicker.getDocumentAsync({ type: "video/*" });
      const file = result.assets?.[0];
      if (result.canceled || !file) return;
      const filePath = nativePath(file.uri);
      const stat = await RNFS.stat(filePath).catch(() => null);
      if (!stat || Number(stat.size) <= 0) {
        throw new Error("导入的视频文件为空或不可读");
      }
      const name = file.name || videoName(file.uri);
      let videoUri = file.uri;
      if (Platform.OS === "ios") {
        // The picker copies into NSCachesDirectory; move videos into
        // Documents so iOS cannot purge a recent entry.
        const dir = `${await FileSystem.getDocumentDirectoryAsync()}videos/`;
        await FileSystem.makeDirectoryAsync(dir).catch(() => {});
        const safeName = name.replace(/[\\/:*?"<>|]/g, "_");
        const target = `${dir}${Date.now()}_${safeName}`;
        await FileSystem.copyAsync({ from: file.uri, to: target });
        await FileSystem.deleteAsync(file.uri).catch(() => {});
        // Encode each segment so spaces and reserved characters stay a valid file URL.
        videoUri = `file://${target.split("/").map(encodeURIComponent).join("/")}`;
      }
      const saved = await saveLocalVideo(name, videoUri);
      currentIdRef.current = saved.id;
      setInitialLoadError(null);
      setSubtitleError(null);
      setRecentOpenError(null);
      setCurrent(saved);
      setCues([]);
      setPositionMs(0);
      setDurationMs(0);
      setRangeStartMs(null);
      setRangeEndMs(null);
      setRangeLoop(false);
      setPlaying(true);
      pendingSeekRef.current = 0;
      await reloadVideos();
    } catch (e: any) {
      setError(`打开视频失败：${e?.message ?? e}`);
    }
  }, [reloadVideos]);

  const openVideo = useCallback(
    (video: LocalVideo) => {
      if (removedVideoIdsRef.current.has(video.id)) {
        void reloadVideos();
        return;
      }
      if (video.import_state === "pending" || video.video_uri.startsWith("pending://")) {
        setError("该视频尚未关联本地文件，请先点「关联本地文件」。");
        return;
      }
      setError(null);
      setInitialLoadError(null);
      setSubtitleError(null);
      setRecentOpenError(null);
      currentIdRef.current = video.id;
      setCurrent(video);
      setPositionMs(0);
      setDurationMs(0);
      pendingSeekRef.current = 0;
      setRangeStartMs(null);
      setRangeEndMs(null);
      setRangeLoop(false);
      setPlaying(true);
      // The list row can predate a subtitle written by another screen.
      void getLocalVideo(video.id)
        .then((latest) => {
          if (latest && currentIdRef.current === latest.id) setCurrent(latest);
        })
        .catch((e) => {
          if (currentIdRef.current === video.id) {
            setSubtitleError(`刷新当前字幕失败：${e?.message ?? e}`);
          }
        });
      void touchLocalVideo(video.id).then(() => reloadVideos()).catch(() => {});
    },
    [reloadVideos]
  );

  const removeVideo = useCallback(async (video: LocalVideo) => {
    if (!beginVideoRemoval(video.id)) {
      Alert.alert("正在移除视频", "请等待当前移除完成。");
      return;
    }
    setError(null);
    try {
      // A subtitle write may belong to a previous screen instance; the
      // module-level registry lets this instance wait for it.
      await waitForSubtitleImport(video.id);
      const latest = await getLocalVideo(video.id);
      if (!latest) {
        await reloadVideos();
        return;
      }
      const target = latest;
      const clips = await localVideoClipCount(target.video_uri);
      if (clips > 0) {
        Alert.alert(
          "视频仍被引用",
          `该视频仍有 ${clips} 个片段。请先在视频片段或复习中删除这些片段，再移除视频。`
        );
        return;
      }
      const rows = await listLocalVideos();
      const sharedVideo = rows.some((row) => row.id !== target.id && row.video_uri === target.video_uri);
      const sharedSubtitle = !!target.subtitle_uri
        && rows.some((row) => row.id !== target.id && row.subtitle_uri === target.subtitle_uri);
      let cleaned = true;
      if (!sharedVideo) cleaned = (await removeManagedVideoFile(target.video_uri)) && cleaned;
      if (!sharedSubtitle) cleaned = (await removeManagedVideoFile(target.subtitle_uri)) && cleaned;
      if (!cleaned) {
        setError("移除失败：视频或字幕文件仍存在。请关闭占用它的播放器或应用后重试。");
        return;
      }
      await deleteLocalVideo(target.id);
      clearRemovedVideo(target.id);
      notifyVideoRemoved(target.id);
      await reloadVideos();
      showNotice(`已移除「${target.name}」`);
    } catch (e: any) {
      setError(`移除视频失败：${e?.message ?? e}`);
    } finally {
      endVideoRemoval(video.id);
    }
  }, [clearRemovedVideo, reloadVideos, showNotice]);

  const confirmRemoveVideo = useCallback((video: LocalVideo) => {
    Alert.alert(
      "移除视频？",
      `将删除「${video.name}」在应用内的副本和字幕，无法恢复。`,
      [
        { text: "取消", style: "cancel" },
        { text: "移除", style: "destructive", onPress: () => void removeVideo(video) },
      ]
    );
  }, [removeVideo]);

  const importSubtitle = useCallback(async () => {
    const video = current;
    if (!video) return;
    if (isRemovingVideo(video.id)) {
      setError("视频正在移除，无法导入字幕");
      return;
    }
    const job = beginSubtitleImport(video.id);
    if (!job) {
      setError("字幕正在导入或视频正在移除，请稍候");
      return;
    }
    setError(null);
    setBusy(true);
    let target: string | null = null;
    let committed = false;
    let previousSubtitle = "";
    try {
      // Use the database value after acquiring the import slot; this screen's
      // cached video may predate a subtitle written by another instance.
      const currentRecord = await getLocalVideo(video.id);
      if (!currentRecord) {
        setError("视频已不存在");
        return;
      }
      previousSubtitle = currentRecord.subtitle_uri;
      const result = await DocumentPicker.getDocumentAsync({ type: "text/*", copyToCacheDirectory: true });
      const file = result.assets?.[0];
      if (result.canceled || !file) return;
      const parsed = parseSubtitleCues(await FileSystem.readAsStringAsync(file.uri));
      if (!parsed.length) throw new Error("没有找到带时间轴的字幕，请选择 SRT 或 VTT 文件。");
      const dir = `${await FileSystem.getDocumentDirectoryAsync()}videos/`;
      await FileSystem.makeDirectoryAsync(dir).catch(() => {});
      target = `${dir}${Date.now()}_${video.id}.srt`;
      await FileSystem.writeFileAsync(target, serializeSubtitleCues(parsed));
      // The video may have been removed through another path while writing.
      if (!(await getLocalVideo(video.id))) {
        await removeManagedVideoFile(target);
        return;
      }
      await setLocalVideoSubtitle(video.id, target);
      committed = true;
      const latest = await getLocalVideo(video.id);
      if (!latest) {
        committed = false;
        await removeManagedVideoFile(target);
        return;
      }
      if (previousSubtitle && previousSubtitle !== target) {
        try {
          const rows = await listLocalVideos();
          const shared = rows.some(
            (row) => row.id !== video.id && row.subtitle_uri === previousSubtitle
          );
          if (!shared) await removeManagedVideoFile(previousSubtitle);
        } catch {
          // Keep the newly saved subtitle if the old attachment cannot be checked.
        }
      }
      if (currentIdRef.current === video.id) {
        setCurrent({ ...latest, subtitle_uri: target });
        setCues(parsed);
      }
      notifyVideoSubtitleSaved(video.id);
      await reloadVideos();
      showNotice(`已导入 ${parsed.length} 句字幕`);
    } catch (e: any) {
      setError(`导入字幕失败：${e?.message ?? e}`);
    } finally {
      if (target && !committed) await removeManagedVideoFile(target);
      endSubtitleImport(job);
      setBusy(false);
    }
  }, [current, reloadVideos, showNotice]);

  const seekTo = useCallback((ms: number) => {
    const clamped = Math.min(Math.max(0, ms), durationMs > 0 ? durationMs : ms);
    playerRef.current?.seek(clamped / 1000);
    setPositionMs(clamped);
  }, [durationMs]);

  const seekBy = useCallback((deltaMs: number) => {
    seekTo(positionMs + deltaMs);
  }, [positionMs, seekTo]);

  const activeCueIndex = useMemo(() => {
    return cues.findIndex(
      (cue) => positionMs / 1000 >= cue.start && positionMs / 1000 < cue.end
    );
  }, [cues, positionMs]);

  const activeCue = activeCueIndex >= 0 ? cues[activeCueIndex] : null;
  const loopReady = rangeStartMs != null && rangeEndMs != null && rangeEndMs > rangeStartMs;

  const restartRange = useCallback(() => {
    if (!rangeLoop || !loopReady || rangeStartMs == null) return false;
    playerRef.current?.seek(rangeStartMs / 1000);
    setPositionMs(rangeStartMs);
    setPlaying(true);
    return true;
  }, [loopReady, rangeStartMs, rangeLoop]);

  const onProgress = useCallback(
    (nextMs: number, nextDurationMs: number) => {
      if (nextDurationMs > 0 && Math.abs(nextDurationMs - durationMs) > 1) {
        setDurationMs(nextDurationMs);
      }
      if (rangeEndMs != null && nextMs >= rangeEndMs && restartRange()) return;
      setPositionMs(nextMs);
    },
    [durationMs, rangeEndMs, restartRange]
  );

  const onEnd = useCallback(() => {
    // A range whose B is the file duration may not produce a progress callback
    // at B; restart from A before falling through to the ended state.
    if (restartRange()) return;
    setPlaying(false);
    if (durationMs > 0) setPositionMs(durationMs);
  }, [durationMs, restartRange]);

  const handlePlaybackError = useCallback(async (message: string) => {
    setPlaying(false);
    const video = current;
    if (!video) {
      setError(message);
      return;
    }
    try {
      const reverted = await revertUnplayableLocalVideo(video.id);
      currentIdRef.current = null;
      setCurrent(null);
      setCues([]);
      setPositionMs(0);
      setDurationMs(0);
      setRangeStartMs(null);
      setRangeEndMs(null);
      setRangeLoop(false);
      pendingSeekRef.current = null;
      await reloadVideos();
      setError(
        reverted
          ? `${message} 已移回「待导入」，请重新选择本地文件。`
          : `${message} 已从已导入列表移除。`
      );
    } catch (e: any) {
      setError(`${message}；回退导入状态失败：${e?.message ?? e}`);
    }
  }, [current, reloadVideos]);

  const associatePendingVideo = useCallback(async (video: LocalVideo) => {
    setError(null);
    setBusy(true);
    try {
      const imported = await attachLocalFileToPending(video);
      if (!imported) return;
      currentIdRef.current = imported.id;
      setInitialLoadError(null);
      setSubtitleError(null);
      setRecentOpenError(null);
      setCurrent(imported);
      setCues([]);
      setPositionMs(0);
      setDurationMs(0);
      setRangeStartMs(null);
      setRangeEndMs(null);
      setRangeLoop(false);
      setPlaying(true);
      pendingSeekRef.current = 0;
      await reloadVideos();
    } catch (e: any) {
      setError(`关联本地视频失败：${e?.message ?? e}`);
    } finally {
      setBusy(false);
    }
  }, [reloadVideos]);

  const currentCue = activeCue ? cueLanguages(activeCue.text) : null;

  return (
    <View style={styles.safeArea}>
      <StatusBar barStyle={scheme === "dark" ? "light-content" : "dark-content"} />
      <ScrollView
        style={styles.container}
        contentContainerStyle={styles.content}
        showsVerticalScrollIndicator={false}
      >
        <View style={styles.header}>
          <Text style={styles.eyebrow}>VIDEO LEARNING</Text>
          <Text style={styles.title}>视频学习</Text>
          <Text style={styles.subtitle}>播放本地视频，配合倍速与片段循环做精听；字幕可手动导入 SRT / VTT。</Text>
          <View style={styles.headerActions}>
            {onRequestImport ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel="粘贴视频链接导入"
                onPress={onRequestImport}
                style={({ pressed }) => [styles.searchEntry, pressed && styles.pressed]}
              >
                <Text style={styles.searchEntryText}>🔗 粘贴链接</Text>
              </Pressable>
            ) : null}
            {onOpenSentenceSearch ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel="打开句型搜索"
                onPress={onOpenSentenceSearch}
                style={({ pressed }) => [styles.searchEntry, pressed && styles.pressed]}
              >
                <Text style={styles.searchEntryText}>🔍 句型搜索</Text>
              </Pressable>
            ) : null}
          </View>
        </View>

        {initialLoadError ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="重试打开视频"
            onPress={retryInitialLoad}
            style={({ pressed }) => [styles.refreshErrorRow, pressed && styles.pressed]}
          >
            <Text style={styles.refreshErrorText}>{initialLoadError}</Text>
            <Text style={styles.retryText}>重试</Text>
          </Pressable>
        ) : null}
        {listError ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="重试刷新视频列表"
            onPress={() => void reloadVideos()}
            style={({ pressed }) => [styles.refreshErrorRow, pressed && styles.pressed]}
          >
            <Text style={styles.refreshErrorText}>{listError}</Text>
            <Text style={styles.retryText}>重试</Text>
          </Pressable>
        ) : null}
        {subtitleError ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="重试刷新字幕"
            onPress={() => void retrySubtitle()}
            style={({ pressed }) => [styles.refreshErrorRow, pressed && styles.pressed]}
          >
            <Text style={styles.refreshErrorText}>{subtitleError}</Text>
            <Text style={styles.retryText}>重试</Text>
          </Pressable>
        ) : null}
        {recentOpenError ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="重试保存最近打开记录"
            onPress={() => void retryRecentOpen()}
            style={({ pressed }) => [styles.refreshErrorRow, pressed && styles.pressed]}
          >
            <Text style={styles.refreshErrorText}>{recentOpenError.message}</Text>
            <Text style={styles.retryText}>重试</Text>
          </Pressable>
        ) : null}
        {error ? <Text style={styles.error}>{error}</Text> : null}
        {notice ? <Text style={styles.notice}>{notice}</Text> : null}

        <View style={styles.panel}>
          <View style={styles.row}>
            <Pressable
              accessibilityRole="button"
              onPress={() => void pickVideo()}
              style={({ pressed }) => [styles.primaryBtn, pressed && styles.pressed]}
            >
              <Text style={styles.primaryBtnText}>选择视频</Text>
            </Pressable>
            <Text style={styles.caption} numberOfLines={1}>
              {current ? current.name : "支持本地视频文件，最近打开的会列在下方。"}
            </Text>
          </View>
        </View>

        {current ? (
          <View style={styles.panel}>
            <View style={styles.playerWrap}>
              <MobileVideoPlayer
                ref={playerRef}
                uri={current.video_uri}
                playing={playing}
                rate={rate}
                style={styles.player}
                onReady={(readyDuration, readyPosition) => {
                  setDurationMs(readyDuration);
                  setPositionMs(readyPosition);
                  const target = pendingSeekRef.current;
                  pendingSeekRef.current = null;
                  if (target != null) {
                    if (target > 0) {
                      playerRef.current?.seek(target / 1000);
                      setPositionMs(target);
                    }
                    setPlaying(true);
                  }
                }}
                onProgress={onProgress}
                onEnd={onEnd}
                onError={(message) => {
                  void handlePlaybackError(message);
                }}
              />
              {subtitlesVisible && currentCue ? (
                <View pointerEvents="none" style={styles.subtitleOverlay}>
                  {!!currentCue.english && (
                    <Text style={styles.subtitleEnglish}>{currentCue.english}</Text>
                  )}
                  {!!currentCue.translation && (
                    <Text style={styles.subtitleChinese}>{currentCue.translation}</Text>
                  )}
                </View>
              ) : null}
            </View>

            <View style={styles.timelineRow}>
              <Text style={styles.time}>{formatClock(positionMs)}</Text>
              <Pressable
                accessibilityRole="button"
                accessibilityLabel="播放进度"
                onLayout={(event) => {
                  barWidthRef.current = event.nativeEvent.layout.width;
                }}
                onPress={(event) => {
                  if (barWidthRef.current <= 0 || durationMs <= 0) return;
                  const ratio = Math.min(1, Math.max(0, event.nativeEvent.locationX / barWidthRef.current));
                  seekTo(ratio * durationMs);
                }}
                style={styles.timelineTouch}
              >
                <View style={styles.timelineTrack}>
                  <View
                    style={[
                      styles.timelineFill,
                      { width: durationMs > 0 ? `${Math.min(100, (positionMs / durationMs) * 100)}%` : "0%" },
                    ]}
                  />
                </View>
              </Pressable>
              <Text style={styles.time}>{formatClock(durationMs)}</Text>
            </View>

            <View style={styles.controls}>
              <Pressable accessibilityRole="button" accessibilityLabel="后退 2 秒"
                onPress={() => seekBy(-SEEK_STEP_MS)} style={({ pressed }) => [styles.controlBtn, pressed && styles.pressed]}>
                <Text style={styles.controlText}>−2s</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel={playing ? "暂停" : "播放"}
                onPress={() => setPlaying((value) => !value)} style={({ pressed }) => [styles.playBtn, pressed && styles.pressed]}>
                <Text style={styles.playText}>{playing ? "⏸" : "▶"}</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel="前进 2 秒"
                onPress={() => seekBy(SEEK_STEP_MS)} style={({ pressed }) => [styles.controlBtn, pressed && styles.pressed]}>
                <Text style={styles.controlText}>+2s</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel={`播放速度 ${rate}x`}
                onPress={() => {
                  const index = RATES.indexOf(rate);
                  setRate(RATES[(index + 1) % RATES.length]);
                }} style={({ pressed }) => [styles.controlBtn, pressed && styles.pressed]}>
                <Text style={styles.controlText}>{rate}x</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel={subtitlesVisible ? "关闭字幕" : "显示字幕"}
                onPress={() => setSubtitlesVisible((value) => !value)}
                style={({ pressed }) => [styles.controlBtn, subtitlesVisible && styles.controlBtnActive, pressed && styles.pressed]}>
                <Text style={[styles.controlText, subtitlesVisible && styles.controlTextActive]}>字幕</Text>
              </Pressable>
            </View>

            <View style={styles.rangeRow}>
              <Pressable accessibilityRole="button" accessibilityLabel="设 A 点为当前位置"
                onPress={() => {
                  setRangeStartMs(positionMs);
                  if (rangeEndMs != null) {
                    if (rangeEndMs <= positionMs) setRangeEndMs(null);
                    else setRangeLoop(true);
                  }
                }} style={({ pressed }) => [styles.rangeBtn, pressed && styles.pressed]}>
                <Text style={styles.rangeBtnText}>设 A</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel="设 B 点为当前位置"
                onPress={() => {
                  setRangeEndMs(positionMs);
                  if (rangeStartMs != null && rangeStartMs < positionMs) setRangeLoop(true);
                }} style={({ pressed }) => [styles.rangeBtn, pressed && styles.pressed]}>
                <Text style={styles.rangeBtnText}>设 B</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel={rangeLoop ? "关闭片段循环" : "循环所选片段"}
                disabled={!loopReady}
                onPress={() => setRangeLoop((value) => !value)}
                style={({ pressed }) => [styles.rangeBtn, !loopReady && styles.disabled, rangeLoop && styles.rangeBtnActive, pressed && styles.pressed]}>
                <Text style={[styles.rangeBtnText, rangeLoop && styles.rangeBtnTextActive]}>
                  {rangeLoop ? "循环中" : "循环片段"}
                </Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel="清除 A B 片段"
                onPress={() => {
                  setRangeStartMs(null);
                  setRangeEndMs(null);
                  setRangeLoop(false);
                }} style={({ pressed }) => [styles.rangeBtn, pressed && styles.pressed]}>
                <Text style={styles.rangeBtnText}>清除</Text>
              </Pressable>
            </View>
            <Text style={styles.caption}>
              {loopReady
                ? `A ${formatClock(rangeStartMs ?? 0)} → B ${formatClock(rangeEndMs ?? 0)}`
                : "先设 A 和 B，再开启片段循环；设好 B 会自动开始循环。"}
            </Text>

            <View style={styles.row}>
              <Pressable accessibilityRole="button" disabled={busy}
                onPress={() => void importSubtitle()}
                style={({ pressed }) => [styles.secondaryBtn, busy && styles.disabled, pressed && styles.pressed]}>
                <Text style={styles.secondaryBtnText}>{busy ? "导入中…" : cues.length ? "更换字幕" : "导入字幕"}</Text>
              </Pressable>
              <Text style={styles.caption}>{cues.length ? `${cues.length} 句字幕` : "导入 SRT / VTT 后可显示字幕并参与句型搜索。"}</Text>
            </View>
          </View>
        ) : null}

        {cues.length > 0 && current ? (
          <Details title={`字幕 ${cues.length} 句`}>
            <SubtitleRows cues={cues} activeIndex={activeCueIndex} onSeek={seekTo} styles={styles} />
          </Details>
        ) : null}

        {videos.length > 0 ? (
          <Details title="最近打开">
            <View style={styles.panel}>
              {videos.map((video) => {
                const pending = video.import_state === "pending" || video.video_uri.startsWith("pending://");
                return (
                  <View key={video.id} style={styles.recentRow}>
                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel={pending ? `${video.name}，待导入` : `打开 ${video.name}`}
                      onPress={() => {
                        if (pending) void associatePendingVideo(video);
                        else openVideo(video);
                      }}
                      style={({ pressed }) => [styles.recentMain, pressed && styles.pressed]}
                    >
                      <View style={styles.recentTitleRow}>
                        <Text style={[styles.recentName, current?.id === video.id && styles.recentNameActive]} numberOfLines={1}>
                          {video.name}
                        </Text>
                        {pending ? <Text style={styles.pendingBadge}>待导入</Text> : null}
                      </View>
                      <Text style={styles.caption}>
                        {pending ? "仅保存链接 · 点按选择本地视频" : video.subtitle_uri ? "有字幕" : "无字幕"}
                      </Text>
                    </Pressable>
                    {pending ? (
                      <Pressable
                        accessibilityRole="button"
                        accessibilityLabel={`为 ${video.name} 关联本地视频`}
                        disabled={busy}
                        onPress={() => void associatePendingVideo(video)}
                        style={({ pressed }) => [styles.recentAssociate, pressed && styles.pressed]}
                      >
                        <Text style={styles.recentAssociateText}>关联</Text>
                      </Pressable>
                    ) : null}
                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel={`移除 ${video.name}`}
                      onPress={() => confirmRemoveVideo(video)}
                      style={({ pressed }) => [styles.recentRemove, pressed && styles.pressed]}
                    >
                      <Text style={styles.recentRemoveText}>移除</Text>
                    </Pressable>
                  </View>
                );
              })}
            </View>
          </Details>
        ) : null}
      </ScrollView>
    </View>
  );
}

// Memoized so 4 Hz playback progress does not re-render up to 200 rows; only
// a cue change or a new video updates the list.
const SubtitleRows = memo(function SubtitleRows({
  cues,
  activeIndex,
  onSeek,
  styles,
}: {
  cues: SubtitleCue[];
  activeIndex: number;
  onSeek: (ms: number) => void;
  styles: ReturnType<typeof makeStyles>;
}) {
  return (
    <View style={styles.subtitleList}>
      {cues.slice(0, LIST_LIMIT).map((cue, index) => {
        const lines = cueLanguages(cue.text);
        return (
          <Pressable
            key={cue.id}
            accessibilityRole="button"
            accessibilityLabel={`从 ${formatClock(cue.start * 1000)} 播放`}
            onPress={() => onSeek(cue.start * 1000)}
            style={({ pressed }) => [
              styles.subtitleRow,
              index === activeIndex && styles.subtitleRowActive,
              pressed && styles.pressed,
            ]}
          >
            <Text style={styles.subtitleTime}>{formatClock(cue.start * 1000)}</Text>
            <View style={styles.subtitleTextWrap}>
              <Text style={styles.subtitleRowText}>{lines.english || cue.text}</Text>
              {!!lines.translation && (
                <Text style={styles.subtitleRowTranslation}>{lines.translation}</Text>
              )}
            </View>
          </Pressable>
        );
      })}
      {cues.length > LIST_LIMIT ? (
        <Text style={styles.caption}>仅显示前 {LIST_LIMIT} 句，搜索仍覆盖全部字幕。</Text>
      ) : null}
    </View>
  );
});

function makeStyles(theme: ReturnType<typeof useAppTheme>["theme"]) {
  const ui = learningDesign(theme);
  return StyleSheet.create({
    safeArea: { flex: 1, backgroundColor: theme.bg },
    container: { flex: 1 },
    content: { gap: 14, ...ui.page },
    header: { ...ui.header, marginBottom: 0 },
    eyebrow: { color: theme.textMuted, fontSize: 11, fontWeight: "700", letterSpacing: 1.2 },
    title: { ...ui.title, marginTop: 2 },
    subtitle: { ...ui.subtitle },
    headerActions: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginTop: 10 },
    searchEntry: {
      alignSelf: "flex-start",
      marginTop: 10,
      paddingHorizontal: 12,
      paddingVertical: 7,
      borderRadius: 999,
      backgroundColor: theme.surfaceHover,
    },
    searchEntryText: { color: theme.textSecondary, fontSize: 13, fontWeight: "600" },
    panel: { ...ui.panel, gap: 12 },
    row: { flexDirection: "row", alignItems: "center", gap: 12 },
    caption: { flexShrink: 1, color: theme.textMuted, fontSize: 12, lineHeight: 18 },
    error: {
      color: theme.danger,
      backgroundColor: theme.surface,
      borderColor: theme.border,
      borderWidth: 1,
      borderRadius: 12,
      padding: 12,
      fontSize: 13,
    },
    refreshErrorRow: {
      flexDirection: "row",
      alignItems: "center",
      gap: 10,
      backgroundColor: theme.surface,
      borderColor: theme.border,
      borderWidth: 1,
      borderRadius: 12,
      padding: 12,
    },
    refreshErrorText: { flex: 1, color: theme.danger, fontSize: 13 },
    retryText: { color: theme.accent, fontSize: 13, fontWeight: "600" },
    notice: {
      color: theme.text,
      backgroundColor: theme.surfaceHover,
      borderRadius: 12,
      padding: 12,
      fontSize: 13,
    },
    primaryBtn: {
      ...ui.button,
      alignItems: "center",
      paddingHorizontal: 16,
      backgroundColor: theme.accent,
    },
    primaryBtnText: { color: "#fff", fontSize: 14, fontWeight: "700" },
    secondaryBtn: {
      ...ui.button,
      alignItems: "center",
      paddingHorizontal: 16,
      borderWidth: 1,
      borderColor: theme.border,
      backgroundColor: theme.surfaceHover,
    },
    secondaryBtnText: { color: theme.text, fontSize: 13, fontWeight: "600" },
    playerWrap: {
      width: "100%",
      aspectRatio: 16 / 9,
      borderRadius: 16,
      overflow: "hidden",
      backgroundColor: "#000",
    },
    player: { ...StyleSheet.absoluteFillObject },
    subtitleOverlay: {
      position: "absolute",
      left: 12,
      right: 12,
      bottom: 10,
      alignItems: "center",
      gap: 2,
    },
    subtitleEnglish: {
      color: "#fff",
      fontSize: 16,
      lineHeight: 22,
      fontWeight: "600",
      textAlign: "center",
      textShadowColor: "#000",
      textShadowRadius: 6,
    },
    subtitleChinese: {
      color: "#e9e2d4",
      fontSize: 13,
      lineHeight: 18,
      textAlign: "center",
      textShadowColor: "#000",
      textShadowRadius: 6,
    },
    timelineRow: { flexDirection: "row", alignItems: "center", gap: 10 },
    time: { color: theme.textMuted, fontSize: 11, fontVariant: ["tabular-nums"] },
    timelineTouch: { flex: 1, paddingVertical: 10 },
    timelineTrack: { height: 6, borderRadius: 999, backgroundColor: theme.border, overflow: "hidden" },
    timelineFill: { height: "100%", borderRadius: 999, backgroundColor: theme.accent },
    controls: {
      flexDirection: "row",
      flexWrap: "wrap",
      alignItems: "center",
      justifyContent: "space-between",
      gap: 8,
    },
    controlBtn: {
      minWidth: 52,
      minHeight: 40,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 12,
      borderWidth: 1,
      borderColor: theme.border,
      paddingHorizontal: 8,
    },
    controlBtnActive: { borderColor: theme.accent, backgroundColor: `${theme.accent}22` },
    controlText: { color: theme.text, fontSize: 13, fontWeight: "600" },
    controlTextActive: { color: theme.accent },
    playBtn: {
      width: 56,
      height: 46,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 14,
      backgroundColor: theme.accent,
    },
    playText: { color: "#fff", fontSize: 18, fontWeight: "700" },
    rangeRow: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
    rangeBtn: {
      minHeight: 36,
      justifyContent: "center",
      paddingHorizontal: 12,
      borderRadius: 10,
      borderWidth: 1,
      borderColor: theme.border,
    },
    rangeBtnActive: { borderColor: theme.accent, backgroundColor: `${theme.accent}22` },
    rangeBtnText: { color: theme.textSecondary, fontSize: 12, fontWeight: "600" },
    rangeBtnTextActive: { color: theme.accent },
    disabled: { opacity: 0.45 },
    pressed: { opacity: 0.72 },
    subtitleList: { gap: 6 },
    subtitleRow: {
      flexDirection: "row",
      alignItems: "flex-start",
      gap: 10,
      padding: 10,
      borderRadius: 12,
      backgroundColor: theme.surface,
      borderWidth: 1,
      borderColor: theme.border,
    },
    subtitleRowActive: { borderColor: theme.accent, backgroundColor: `${theme.accent}12` },
    subtitleTime: { width: 44, color: theme.textMuted, fontSize: 11, fontVariant: ["tabular-nums"] },
    subtitleTextWrap: { flex: 1, gap: 2 },
    subtitleRowText: { color: theme.text, fontSize: 14, lineHeight: 20 },
    subtitleRowTranslation: { color: theme.textSecondary, fontSize: 12, lineHeight: 17 },
    recentRow: {
      minHeight: 44,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
      gap: 6,
      paddingHorizontal: 10,
      borderRadius: 10,
    },
    recentMain: {
      flex: 1,
      minWidth: 0,
      flexDirection: "column",
      alignItems: "flex-start",
      gap: 2,
      paddingVertical: 6,
    },
    recentTitleRow: { flexDirection: "row", alignItems: "center", gap: 6, alignSelf: "stretch" },
    recentName: { flexShrink: 1, color: theme.text, fontSize: 13 },
    recentNameActive: { color: theme.accent, fontWeight: "600" },
    pendingBadge: {
      color: theme.accent,
      fontSize: 10,
      fontWeight: "700",
      paddingHorizontal: 6,
      paddingVertical: 2,
      borderRadius: 6,
      backgroundColor: theme.surfaceHover,
      overflow: "hidden",
    },
    recentAssociate: {
      minHeight: 36,
      justifyContent: "center",
      paddingHorizontal: 8,
      borderRadius: 8,
    },
    recentAssociateText: { color: theme.accent, fontSize: 12, fontWeight: "600" },
    recentRemove: {
      minHeight: 36,
      justifyContent: "center",
      paddingHorizontal: 8,
      borderRadius: 8,
    },
    recentRemoveText: { color: theme.danger, fontSize: 12 },
  });
}
