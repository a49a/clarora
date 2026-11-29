import { uiText as t, useUiLang } from '../data/uiLanguage';
import {
  mergeLibraryAudio,
  removeLibraryAudio,
  removeLibraryPractice,
} from '../services/listeningLibrary';
import { formatMediaBytes, previewMediaRelease, releaseLocalMedia, restoreReleasedMedia } from '../services/localMediaRelease';
import { LibraryActionMenu } from '../ui/LibraryActionMenu';
import { AudioLibraryManager } from '../ui/AudioLibraryManager';
import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, AppState, Platform, Pressable, ScrollView, StatusBar, Text, TextInput, View } from 'react-native';
import { copyToClipboard, DocumentPicker, FileSystem } from '../services/platform';

import {
  ListeningPractice,
  ListeningAudio,
  createListeningPractice,
  addAudioToPractice,
  renameListeningPractice,
  renameListeningAudio,
} from '../data/database';
import { chooseSubtitleImport, translationName } from '../ui/subtitleImport';
import { useTranslationTargetLang } from '../data/languageSettings';
import { classifySubtitleLanguage, parseSubtitleCues, subtitleTrackStatus, SubtitleCue, type SubtitleLanguage } from '../data/subtitles';
import { getActiveAsrEngine, listAsrEngines, updateAsrEngine, type AsrEngineInfo } from '../services/ai';
import { useAppTheme } from '../ui/ThemeContext';

import { makeListeningStyles } from '../ui/listeningStyles';
import { useListeningLibrary, type ListeningSelection } from '../ui/useListeningLibrary';
import { useListeningSubtitles, ASR_ENGINE_LABELS } from '../ui/useListeningSubtitles';

function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = Math.floor(seconds % 60);
  return `${m}:${s.toString().padStart(2, '0')}`;
}

type AudioManagerProps = ListeningSelection & {
  onStartStudy: (practiceId: string, audioId: string) => void;
  onOpenBackup?: () => void;
};

export default function AudioManagerScreen({ onStartStudy, onOpenBackup, ...selection }: AudioManagerProps) {
  const { theme, scheme } = useAppTheme();
  const subtitleTarget = useTranslationTargetLang();
  useUiLang();
  const styles = makeListeningStyles(theme);
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const {
    practices,
    selectedPractice,
    selectedAudio,
    selectedPracticeId,
    selectedAudioId,
    setSelectedPracticeId,
    setSelectedAudioId,
    refreshPractices,
  } = useListeningLibrary(selection, setError);
  const [activeAsrModel, setActiveAsrModel] = useState('');
  const [asrEngines, setAsrEngines] = useState<AsrEngineInfo[]>([]);
  const [activeAsrBackend, setActiveAsrBackend] = useState<string>('');
  const [asrEnginesLoading, setAsrEnginesLoading] = useState(false);
  const [showEnginePicker, setShowEnginePicker] = useState(false);

  useEffect(() => {
    const refreshAsrModel = () => {
      void getActiveAsrEngine().then((engine) => {
        if (engine) {
          setActiveAsrModel(`${ASR_ENGINE_LABELS[engine.backend] ?? engine.backend} ${engine.model}`.trim());
        }
      });
    };
    refreshAsrModel();
    const subscription = AppState.addEventListener('change', (state) => {
      if (state === 'active') refreshAsrModel();
    });
    return () => subscription.remove();
  }, []);

  const [batchMode, setBatchMode] = useState(false);
  const [batchSelected, setBatchSelected] = useState<string[]>([]);

  // Batch audio management
  const [batchAudioMode, setBatchAudioMode] = useState(false);
  const [batchAudioSelected, setBatchAudioSelected] = useState<string[]>([]);
  const [mergingAudios, setMergingAudios] = useState(false);

  // Prompt dialog state (cross-platform replacement for Alert.prompt)
  const [promptVisible, setPromptVisible] = useState(false);
  const [libraryMenu, setLibraryMenu] = useState<'audio' | 'practice' | 'restore' | null>(null);
  const [promptTitle, setPromptTitle] = useState('');
  // 字幕查看器：生成或导入后可以直接翻看转录结果。
  const [subtitleViewerVisible, setSubtitleViewerVisible] = useState(false);
  const [subtitleViewerLoading, setSubtitleViewerLoading] = useState(false);
  const [subtitleViewerCues, setSubtitleViewerCues] = useState<SubtitleCue[]>([]);
  const [promptValue, setPromptValue] = useState('');
  const promptResolveRef = useRef<((value: string | null) => void) | null>(null);

  const showPrompt = useCallback((title: string, defaultValue = ''): Promise<string | null> => {
    return new Promise((resolve) => {
      setPromptTitle(title);
      setPromptValue(defaultValue);
      promptResolveRef.current = resolve;
      setPromptVisible(true);
    });
  }, []);

  useEffect(
    () => () => {
      promptResolveRef.current?.(null);
      promptResolveRef.current = null;
    },
    [],
  );

  const handlePromptConfirm = useCallback(() => {
    setPromptVisible(false);
    promptResolveRef.current?.(promptValue);
    promptResolveRef.current = null;
  }, [promptValue]);

  const handlePromptCancel = useCallback(() => {
    setPromptVisible(false);
    promptResolveRef.current?.(null);
    promptResolveRef.current = null;
  }, []);

  // NOTE: no programmatic focus here. react-native-macos's focus command
  // crashes in AppKit (NSWindow first-responder exception), so the user
  // clicks into the input manually.

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => setToast(null), 2300);
  }, []);

  const loadAsrEngines = useCallback(async () => {
    setAsrEnginesLoading(true);
    try {
      const list = await listAsrEngines();
      setAsrEngines(list.backends);
      setActiveAsrBackend(list.config.backend ?? '');
    } catch (e: any) {
      setError(`读取转写引擎失败：${e?.message ?? e}`);
      setShowEnginePicker(false);
    } finally {
      setAsrEnginesLoading(false);
    }
  }, []);

  const selectAsrEngine = useCallback(
    async (engine: AsrEngineInfo) => {
      if (!engine.available || engine.backend === activeAsrBackend) return;
      setAsrEnginesLoading(true);
      try {
        const updated = await updateAsrEngine(engine.backend);
        setActiveAsrBackend(updated.backend);
        showToast(`转写模型已切换为 ${updated.label}`);
        await loadAsrEngines();
      } catch (e: any) {
        setError(`切换失败：${e?.message ?? e}`);
      } finally {
        setAsrEnginesLoading(false);
      }
    },
    [activeAsrBackend, loadAsrEngines, showToast],
  );

  const preview = useCallback((cues: SubtitleCue[]) => {
    setSubtitleViewerCues(cues);
    setSubtitleViewerLoading(false);
    setSubtitleViewerVisible(true);
  }, []);
  const { aiStatus, subtitleTaskRef, handleUploadSubtitle, handleAiSubtitle, runTranslate } = useListeningSubtitles({
    selectedAudio,
    refreshPractices,
    showToast,
    setError,
    onPreview: preview,
  });

  function selectLibraryItem(practice: ListeningPractice, audio?: ListeningAudio) {
    if (subtitleTaskRef.current) return;
    setSelectedPracticeId(practice.id);
    setSelectedAudioId(audio?.id ?? null);
  }

  // ── Practice management ─────────────────────────────────────────────────────

  // 字幕语言形态（双语/中文/仅原文）：管理页按 audioId 展示徽标与筛选。
  const [subtitleKinds, setSubtitleKinds] = useState<Record<string, SubtitleLanguage>>({});
  const subtitleKindCache = useRef<Record<string, SubtitleLanguage | 'unknown'>>({});

  useEffect(() => {
    // 缓存键为 id:uri，翻译/更换字幕后自动重新判定。
    let cancelled = false;
    const run = async () => {
      for (const practice of practices) {
        for (const audio of practice.audios) {
          const cacheKey = `${audio.id}:${audio.subtitle_uri}`;
          if (!audio.subtitle_uri || subtitleKindCache.current[cacheKey]) continue;
          try {
            const content = await FileSystem.readAsStringAsync(audio.subtitle_uri);
            const kind = classifySubtitleLanguage(parseSubtitleCues(content));
            subtitleKindCache.current[cacheKey] = kind;
            if (cancelled) return;
            setSubtitleKinds((prev) => ({ ...prev, [audio.id]: kind }));
          } catch {
            // 读取失败保持未知，列表回退显示「字幕就绪」。
            subtitleKindCache.current[cacheKey] = 'unknown';
          }
        }
      }
    };
    void run();
    return () => {
      cancelled = true;
    };
  }, [practices]);

  const handleCreatePractice = useCallback(async () => {
    const name = await showPrompt('请输入练习组名称', `我的听力练习 ${new Date().toLocaleDateString()}`);
    if (!name?.trim()) return;
    try {
      const created = await createListeningPractice(name.trim());
      await refreshPractices();
      setSelectedPracticeId(created.id);
      setSelectedAudioId(null);
      showToast(`练习已创建：${created.name}`);
    } catch (e: any) {
      setError(`创建失败：${e?.message ?? e}`);
    }
  }, [refreshPractices, showToast, showPrompt]);

  const handleAddAudio = useCallback(async () => {
    if (!selectedPracticeId) return;
    setError(null);
    try {
      // Pick audio file
      const audioResult = await DocumentPicker.getDocumentAsync({
        type: 'audio/*',
        copyToCacheDirectory: true,
      });
      if (audioResult.canceled || !audioResult.assets?.length) return;
      const audioAsset = audioResult.assets[0];

      const defaultName = audioAsset.name.replace(/\.[^.]+$/, '');

      const inputName = await showPrompt('请输入音频名称', defaultName);
      if (inputName == null) return;
      const name = inputName.trim() || defaultName;
      try {
        const created = await addAudioToPractice(selectedPracticeId, name, audioAsset.uri, '');
        await refreshPractices();
        setSelectedAudioId(created.id);
        showToast(`音频已添加：${name}`);
      } catch (e: any) {
        setError(`添加音频失败：${e?.message ?? e}`);
      }
    } catch (e: any) {
      setError(`添加音频失败：${e?.message ?? e}`);
    }
  }, [selectedPracticeId, refreshPractices, showToast, showPrompt]);

  const openSubtitleViewer = useCallback(async () => {
    if (!selectedAudio?.subtitle_uri) return;
    setSubtitleViewerVisible(true);
    setSubtitleViewerLoading(true);
    try {
      const content = await FileSystem.readAsStringAsync(selectedAudio.subtitle_uri);
      setSubtitleViewerCues(parseSubtitleCues(content));
    } catch (e: any) {
      setSubtitleViewerCues([]);
      setError(`读取字幕失败：${e?.message ?? e}`);
    } finally {
      setSubtitleViewerLoading(false);
    }
  }, [selectedAudio]);

  const copySubtitleViewerText = useCallback(() => {
    const text = subtitleViewerCues.map((cue) => cue.text).join('\n');
    if (!text) {
      showToast('字幕内容为空');
      return;
    }
    if (!copyToClipboard(text)) {
      showToast('当前设备暂不支持复制');
      return;
    }
    showToast('已复制字幕文本');
  }, [subtitleViewerCues, showToast]);

  // Translate the current subtitle through the configured model API.
  // Provider credentials belong to this device.
  // If the current subtitle is already a generated translation, confirm  // before overwriting the old one.
  const handleTranslateSubtitle = useCallback(async () => {
    if (!selectedAudio?.subtitle_uri) return;
    try {
      const cues = parseSubtitleCues(await FileSystem.readAsStringAsync(selectedAudio.subtitle_uri));
      const status = subtitleTrackStatus(cues, subtitleTarget);
      if (status.hasTranslation) {
        const name = translationName(subtitleTarget);
        Alert.alert(t('重新翻译', 'Volver a traducir'),
          t(`已有${name}译文。要用新译文替换吗？`, `Ya hay una traducción al ${name}. ¿Quieres sustituirla?`), [
          { text: t('取消', 'Cancelar'), style: 'cancel' },
          { text: t('重新翻译', 'Volver a traducir'), onPress: () => void runTranslate(subtitleTarget) },
        ]);
        return;
      }
      await runTranslate(subtitleTarget);
    } catch (error) {
      setError(t(`读取字幕失败：${error}`, `No se pudieron leer los subtítulos: ${error}`));
    }
  }, [selectedAudio, runTranslate, subtitleTarget]);

  const handleRenamePractice = useCallback(
    async (name: string) => {
      if (!selectedPractice || !name.trim() || name.trim() === selectedPractice.name) return;
      await renameListeningPractice(selectedPractice.id, name.trim());
      await refreshPractices();
      showToast('练习组已重命名');
    },
    [selectedPractice, refreshPractices, showToast],
  );

  const handleRenameAudio = useCallback(
    async (name: string) => {
      if (!selectedAudio || !name.trim() || name.trim() === selectedAudio.name) return;
      await renameListeningAudio(selectedAudio.id, name.trim());
      await refreshPractices();
      showToast('音频已重命名');
    },
    [selectedAudio, refreshPractices, showToast],
  );

  const handleDeletePractice = useCallback(async () => {
    if (!selectedPractice) return;
    await removeLibraryPractice(selectedPractice.id);
    setSelectedPracticeId(null);
    setSelectedAudioId(null);
    await refreshPractices();
    showToast('练习组已删除');
  }, [selectedPractice, refreshPractices, showToast]);

  const handleDeleteAudio = useCallback(async () => {
    if (!selectedAudio) return;
    await removeLibraryAudio(selectedAudio.id);
    setSelectedAudioId(null);
    await refreshPractices();
    showToast('音频已删除');
  }, [selectedAudio, refreshPractices, showToast]);

  // ── Batch practice management ───────────────────────────────────────────────

  const allBatchSelected = practices.length > 0 && batchSelected.length === practices.length;

  const toggleBatchMode = useCallback(() => {
    setBatchMode((v) => !v);
    setBatchSelected([]);
  }, []);

  const toggleBatchItem = useCallback((id: string) => {
    setBatchSelected((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  }, []);

  const toggleBatchAll = useCallback(() => {
    setBatchSelected(allBatchSelected ? [] : practices.map((p) => p.id));
  }, [allBatchSelected, practices]);

  const handleBatchDelete = useCallback(() => {
    if (batchSelected.length === 0) return;
    Alert.alert('删除练习组', `确认删除所选 ${batchSelected.length} 个练习组及其全部音频？`, [
      { text: '取消', style: 'cancel' },
      {
        text: '删除',
        style: 'destructive',
        onPress: async () => {
          try {
            if (selectedPracticeId && batchSelected.includes(selectedPracticeId)) {
              setSelectedPracticeId(null);
              setSelectedAudioId(null);
            }
            for (const id of batchSelected) await removeLibraryPractice(id);
            await refreshPractices();
            setBatchSelected([]);
            setBatchMode(false);
            showToast(`已删除 ${batchSelected.length} 个练习组`);
          } catch (e: any) {
            await refreshPractices();
            setError(`批量删除失败：${e?.message ?? e}`);
          }
        },
      },
    ]);
  }, [batchSelected, selectedPracticeId, refreshPractices, showToast]);

  // ── Batch audio management ──────────────────────────────────────────────

  const allBatchAudioSelected =
    !!selectedPractice &&
    selectedPractice.audios.length > 0 &&
    batchAudioSelected.length === selectedPractice.audios.length;

  const toggleBatchAudioMode = useCallback(() => {
    setBatchAudioMode((visible) => !visible);
    setBatchAudioSelected([]);
  }, []);

  const toggleBatchAudioItem = useCallback((id: string) => {
    setBatchAudioSelected((prev) => (prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]));
  }, []);

  const toggleBatchAudioAll = useCallback(() => {
    const audios = selectedPractice?.audios ?? [];
    setBatchAudioSelected(allBatchAudioSelected ? [] : audios.map((audio) => audio.id));
  }, [allBatchAudioSelected, selectedPractice]);

  const handleBatchAudioDelete = useCallback(() => {
    if (batchAudioSelected.length === 0) return;
    Alert.alert('删除音频', `确认删除所选 ${batchAudioSelected.length} 个音频及其字幕文件？`, [
      { text: '取消', style: 'cancel' },
      {
        text: '删除',
        style: 'destructive',
        onPress: async () => {
          try {
            if (selectedAudioId && batchAudioSelected.includes(selectedAudioId)) {
              setSelectedAudioId(null);
            }
            for (const id of batchAudioSelected) await removeLibraryAudio(id);
            await refreshPractices();
            setBatchAudioSelected([]);
            setBatchAudioMode(false);
            showToast(`已删除 ${batchAudioSelected.length} 个音频`);
          } catch (e: any) {
            await refreshPractices();
            setError(`批量删除失败：${e?.message ?? e}`);
          }
        },
      },
    ]);
  }, [batchAudioSelected, selectedAudioId, refreshPractices, showToast]);

  // Concatenate the selected audios (in practice order) into one new audio so
  // short recordings can be studied as a single continuous item. Subtitles are
  // re-based on each segment's real duration and stored as one SRT file.
  const mergeSelectedAudios = useCallback(
    async (chosen: ListeningAudio[], name: string) => {
      if (!selectedPractice) return;
      setMergingAudios(true);
      setError(null);
      try {
        const created = await mergeLibraryAudio(selectedPractice.id, chosen, name);
        await refreshPractices();
        setBatchAudioSelected([]);
        setBatchAudioMode(false);
        setSelectedAudioId(created.id);
        showToast(`已合并为「${name}」`);
      } catch (e: any) {
        setError(`合并失败：${e?.message ?? e}`);
      } finally {
        setMergingAudios(false);
      }
    },
    [selectedPractice, refreshPractices, showToast],
  );

  const handleBatchAudioMerge = useCallback(() => {
    if (Platform.OS !== 'macos' && Platform.OS !== 'windows') {
      showToast('合并音频请在桌面端操作');
      return;
    }
    if (!selectedPractice || mergingAudios) return;
    // Practice order (导入顺序) — the order shown in the list is the order
    // that will play in the merged audio.
    const chosen = selectedPractice.audios.filter((audio) => audio.audio_uri && batchAudioSelected.includes(audio.id));
    if (chosen.length < 2) {
      showToast('请至少选择两个音频');
      return;
    }
    const defaultName = `合并 · ${chosen[0].name} 等${chosen.length}篇`;
    void (async () => {
      const name = await showPrompt('请输入合并后的音频名称', defaultName);
      if (!name?.trim()) return;
      Alert.alert(
        '合并音频',
        `将按以下顺序拼接成一个音频（原音频保留）：\n${chosen
          .map((audio, index) => `${index + 1}. ${audio.name}`)
          .join('\n')}`,
        [
          { text: '取消', style: 'cancel' },
          { text: '开始合并', onPress: () => void mergeSelectedAudios(chosen, name.trim()) },
        ],
      );
    })();
  }, [selectedPractice, batchAudioSelected, mergingAudios, mergeSelectedAudios, showPrompt, showToast]);

  const showPracticeMenu = useCallback(() => {
    if (selectedPractice) setLibraryMenu('practice');
  }, [selectedPractice]);
  const showAudioMenu = useCallback(() => {
    if (selectedAudio) setLibraryMenu('audio');
  }, [selectedAudio]);

  return (
    <View style={styles.safeArea}>
      <StatusBar barStyle={scheme === 'dark' ? 'light-content' : 'dark-content'} />
      <View style={styles.screenBody}>
        <View style={styles.container}>
          {/* Management header stays above the management workspace. */}
          <View style={styles.header}>
            <View style={styles.headerCopy}>
              <Text style={styles.title}>音频管理</Text>
              <Text style={styles.subtitle}>
                整理练习组、导入音频，或释放本机空间。
              </Text>
            </View>
          </View>

          {error && (
            <View style={styles.errorBanner}>
              <Text style={styles.errorText}>{error}</Text>
            </View>
          )}

          {
            <AudioLibraryManager
              subtitleKinds={subtitleKinds}
              practices={practices}
              practice={selectedPractice}
              audio={selectedAudio}
              busy={!!aiStatus}
              status={aiStatus}
              onSelectPractice={(practice) => {
                void selectLibraryItem(practice, practice.audios[0]);
              }}
              onSelectAudio={(audio) => {
                if (selectedPractice) void selectLibraryItem(selectedPractice, audio);
              }}
              onStart={
                selectedPractice && selectedAudio?.audio_uri
                  ? () => onStartStudy(selectedPractice.id, selectedAudio.id)
                  : undefined
              }
              onCreate={handleCreatePractice}
              onAdd={handleAddAudio}
              onPracticeMenu={showPracticeMenu}
              onAudioMenu={showAudioMenu}
              onOpenRelease={selectedAudio?.released_locally ? () => setLibraryMenu('restore') : undefined}
              onBatch={toggleBatchAudioMode}
              onGenerate={handleAiSubtitle}
              onView={() => {
                void openSubtitleViewer();
              }}
              onTranslate={handleTranslateSubtitle}
              translationTarget={subtitleTarget}
              onUploadSubtitle={() => chooseSubtitleImport(subtitleTarget, mode => void handleUploadSubtitle(mode, subtitleTarget))}
              advanced={
                <View style={{ gap: 10 }}>
                  {!!activeAsrModel && (
                    <Text style={styles.toolRowCaption}>当前模型：{activeAsrModel.split(/[\\/]/).pop()}</Text>
                  )}
                  {
                    <Pressable
                      accessibilityRole="button"
                      accessibilityState={{ expanded: showEnginePicker }}
                      disabled={!!aiStatus || asrEnginesLoading}
                      style={[styles.toolRow, (!!aiStatus || asrEnginesLoading) && styles.toolBtnDisabled]}
                      onPress={() => {
                        setShowEnginePicker((value) => !value);
                        if (!showEnginePicker) void loadAsrEngines();
                      }}>
                      <Text style={styles.toolRowTitle}>转写引擎</Text>
                      <Text style={styles.toolRowCaption}>
                        {asrEnginesLoading ? '读取中…' : (ASR_ENGINE_LABELS[activeAsrBackend ?? ''] ?? '选择引擎')}
                      </Text>
                    </Pressable>
                  }
                  {/* 转写 API 状态：模型与地址在设置中配置。 */}
                  {showEnginePicker && (
                    <View style={styles.dropdown}>
                      {asrEngines.map((engine) => (
                        <Pressable
                          key={engine.backend}
                          style={[
                            styles.dropdownItem,
                            engine.backend === activeAsrBackend && styles.dropdownItemActive,
                            !engine.available && styles.toolBtnDisabled,
                          ]}
                          onPress={() => {
                            void selectAsrEngine(engine);
                            setShowEnginePicker(false);
                          }}>
                          <Text
                            style={[
                              styles.dropdownItemText,
                              engine.backend === activeAsrBackend && styles.dropdownItemTextActive,
                            ]}>
                            {engine.label || engine.backend}
                            {engine.backend === activeAsrBackend ? ' ✓' : ''}
                          </Text>
                          <Text style={styles.dropdownEngineMeta}>
                            {engine.available
                              ? `${engine.model}（${engine.device}）`
                              : engine.reason || '当前环境不可用'}
                          </Text>
                        </Pressable>
                      ))}
                      {asrEngines.length === 0 && (
                        <Text style={styles.dropdownEmpty}>{asrEnginesLoading ? '读取中…' : '暂无可用的转写引擎'}</Text>
                      )}
                    </View>
                  )}
                </View>
              }
            />
          }

          {/* 字幕查看器：生成/导入的结果就地翻看，点空白处关闭。 */}
          {subtitleViewerVisible && (
            <Pressable style={styles.subtitleViewerScrim} onPress={() => setSubtitleViewerVisible(false)}>
              <Pressable style={styles.subtitleViewerPanel} onPress={() => {}}>
                <View style={styles.subtitleViewerHeader}>
                  <Text style={styles.subtitleViewerTitle} numberOfLines={1}>
                    字幕内容{selectedAudio ? ` · ${selectedAudio.name}` : ''}
                  </Text>
                  <View style={styles.subtitleViewerActions}>
                    <Pressable style={styles.subtitleViewerBtn} onPress={copySubtitleViewerText}>
                      <Text style={styles.subtitleViewerBtnText}>复制</Text>
                    </Pressable>
                    <Pressable style={styles.subtitleViewerBtn} onPress={() => setSubtitleViewerVisible(false)}>
                      <Text style={styles.subtitleViewerBtnText}>关闭</Text>
                    </Pressable>
                  </View>
                </View>
                {subtitleViewerLoading ? (
                  <Text style={styles.subtitleViewerLoading}>加载中…</Text>
                ) : (
                  <ScrollView style={styles.subtitleViewerScroll} nestedScrollEnabled>
                    {subtitleViewerCues.map((cue, index) => (
                      <View key={`${index}-${cue.start}`} style={styles.subtitleViewerCue}>
                        <Text style={styles.subtitleViewerTime}>
                          {formatTime(cue.start)} → {formatTime(cue.end)}
                        </Text>
                        <Text style={styles.subtitleViewerText}>{cue.text}</Text>
                      </View>
                    ))}
                    {subtitleViewerCues.length === 0 && <Text style={styles.subtitleViewerLoading}>字幕内容为空</Text>}
                  </ScrollView>
                )}
              </Pressable>
            </Pressable>
          )}

          {/* Batch management overlay */}
          {batchMode && (
            <View style={styles.batchOverlay}>
              <View style={styles.batchBox}>
                <Text style={styles.batchTitle}>批量管理练习组</Text>
                <Text style={styles.batchSubtitle}>
                  共 {practices.length} 组 · 已选 {batchSelected.length} 组
                </Text>
                <ScrollView style={styles.batchList}>
                  {practices.map((p) => {
                    const checked = batchSelected.includes(p.id);
                    return (
                      <Pressable key={p.id} style={styles.batchItem} onPress={() => toggleBatchItem(p.id)}>
                        <View style={[styles.batchCheckbox, checked && styles.batchCheckboxChecked]}>
                          {checked ? <Text style={styles.batchCheckMark}>✓</Text> : null}
                        </View>
                        <Text style={styles.batchItemName} numberOfLines={1}>
                          {p.name}
                        </Text>
                        <Text style={styles.batchItemCount}>{p.audios.length} 音频</Text>
                      </Pressable>
                    );
                  })}
                  {practices.length === 0 && <Text style={styles.dropdownEmpty}>暂无练习组</Text>}
                </ScrollView>
                <View style={styles.batchActions}>
                  <Pressable style={styles.batchBtnGhost} onPress={toggleBatchAll}>
                    <Text style={styles.batchBtnGhostText}>{allBatchSelected ? '全不选' : '全选'}</Text>
                  </Pressable>
                  <Pressable
                    style={[styles.batchBtnDanger, batchSelected.length === 0 && styles.batchBtnDisabled]}
                    onPress={handleBatchDelete}
                    disabled={batchSelected.length === 0}>
                    <Text style={styles.batchBtnDangerText}>删除所选</Text>
                  </Pressable>
                  <Pressable style={styles.batchBtnPrimary} onPress={toggleBatchMode}>
                    <Text style={styles.batchBtnPrimaryText}>完成</Text>
                  </Pressable>
                </View>
              </View>
            </View>
          )}

          {/* Batch audio management overlay */}
          {batchAudioMode && selectedPractice && (
            <View style={styles.batchOverlay}>
              <View style={styles.batchBox}>
                <Text style={styles.batchTitle}>批量管理音频</Text>
                <Text style={styles.batchSubtitle}>
                  「{selectedPractice.name}」共 {selectedPractice.audios.length} 个 · 已选 {batchAudioSelected.length}{' '}
                  个
                </Text>
                <ScrollView style={styles.batchList}>
                  {selectedPractice.audios.map((audio) => {
                    const checked = batchAudioSelected.includes(audio.id);
                    return (
                      <Pressable key={audio.id} style={styles.batchItem} onPress={() => toggleBatchAudioItem(audio.id)}>
                        <View style={[styles.batchCheckbox, checked && styles.batchCheckboxChecked]}>
                          {checked ? <Text style={styles.batchCheckMark}>✓</Text> : null}
                        </View>
                        <Text style={styles.batchItemName} numberOfLines={1}>
                          {audio.name}
                        </Text>
                        <Text style={styles.batchItemCount}>{audio.subtitle_uri ? '有字幕' : '无字幕'}</Text>
                      </Pressable>
                    );
                  })}
                  {selectedPractice.audios.length === 0 && <Text style={styles.dropdownEmpty}>该组暂无音频</Text>}
                </ScrollView>
                <View style={styles.batchActions}>
                  <Pressable style={styles.batchBtnGhost} onPress={toggleBatchAudioAll}>
                    <Text style={styles.batchBtnGhostText}>{allBatchAudioSelected ? '全不选' : '全选'}</Text>
                  </Pressable>
                  {Platform.OS === 'macos' && (
                    <Pressable
                      style={[
                        styles.batchBtnPrimary,
                        (batchAudioSelected.length < 2 || mergingAudios) && styles.batchBtnDisabled,
                      ]}
                      onPress={handleBatchAudioMerge}
                      disabled={batchAudioSelected.length < 2 || mergingAudios}>
                      <Text style={styles.batchBtnPrimaryText}>{mergingAudios ? '合并中…' : '合并所选'}</Text>
                    </Pressable>
                  )}
                  <Pressable
                    style={[styles.batchBtnDanger, batchAudioSelected.length === 0 && styles.batchBtnDisabled]}
                    onPress={handleBatchAudioDelete}
                    disabled={batchAudioSelected.length === 0}>
                    <Text style={styles.batchBtnDangerText}>删除所选</Text>
                  </Pressable>
                  <Pressable style={styles.batchBtnPrimary} onPress={toggleBatchAudioMode}>
                    <Text style={styles.batchBtnPrimaryText}>完成</Text>
                  </Pressable>
                </View>
              </View>
            </View>
          )}

          {libraryMenu && (
            <LibraryActionMenu
              key={libraryMenu}
              kind={libraryMenu === 'practice' ? 'practice' : 'audio'}
              name={(libraryMenu === 'practice' ? selectedPractice?.name : selectedAudio?.name) || ''}
              onClose={() => setLibraryMenu(null)}
              onRename={libraryMenu === 'practice' ? handleRenamePractice : handleRenameAudio}
              onDelete={libraryMenu === 'practice' ? handleDeletePractice : handleDeleteAudio}
              onBatch={libraryMenu === 'practice' ? toggleBatchMode : toggleBatchAudioMode}
              showReleaseOnOpen={libraryMenu === 'restore'}
              onInspectMedia={libraryMenu !== 'practice' && selectedAudio ? signal => subtitleTaskRef.current
                ? Promise.resolve({ state: 'playing' })
                : previewMediaRelease(selectedAudio.id, signal) : undefined}
              onReleaseMedia={async proof => {
                if (subtitleTaskRef.current || proof.id !== selectedAudio?.id) throw new Error(t('音频正在使用或已切换', 'El audio está en uso o ha cambiado'));
                const bytes = await releaseLocalMedia(proof);
                await refreshPractices();
                const size = formatMediaBytes(bytes);
                showToast(t(`已释放 ${size}`, `${size} liberados`));
              }}
              onRestoreMedia={selectedAudio ? async () => {
                await restoreReleasedMedia(selectedAudio.id);
                await refreshPractices();
                showToast(t('音频已恢复', 'Audio recuperado'));
              } : undefined}
              releasedLocally={!!selectedAudio?.released_locally}
              onOpenBackup={onOpenBackup}
            />
          )}

          {/* Prompt */}
          {promptVisible && (
            <View style={styles.modalOverlay}>
              <Pressable style={styles.modalDismissArea} onPress={handlePromptCancel} />
              <View style={styles.modalBox}>
                <Text style={styles.modalTitle}>{promptTitle}</Text>
                <TextInput
                  style={styles.modalInput}
                  value={promptValue}
                  onChangeText={setPromptValue}
                  onSubmitEditing={handlePromptConfirm}
                  placeholderTextColor={theme.textSecondary}
                />
                <View style={styles.modalActions}>
                  <Pressable style={styles.modalBtnPrimary} onPress={handlePromptConfirm}>
                    <Text style={styles.modalBtnPrimaryText}>确定</Text>
                  </Pressable>
                  <Pressable style={styles.modalBtnGhost} onPress={handlePromptCancel}>
                    <Text style={styles.modalBtnGhostText}>取消</Text>
                  </Pressable>
                </View>
              </View>
            </View>
          )}

          {/* Toast */}
          {toast && (
            <View style={styles.toast}>
              <Text style={styles.toastText}>{toast}</Text>
            </View>
          )}
        </View>
      </View>
    </View>
  );
}
