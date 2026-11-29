import { useCallback, useRef, useState } from 'react';
import { type ListeningAudio, updateAudioSubtitle } from '../data/database';
import type { TargetLang } from '../data/language';
import { uiText as t } from '../data/uiLanguage';
import { getTranslationTargetLang } from '../data/languageSettings';
import { mergeSubtitleLanguage, serializeSubtitleCues, parseSubtitleCues, type SubtitleCue, type SubtitleImport } from '../data/subtitles';
import { DocumentPicker, FileSystem } from '../services/platform';
import {
  transcribeAudio,
  waitForSubtitles,
  translateSubtitlesFile,
  waitForTranslation,
  deleteJob,
  getActiveAsrEngine,
} from '../services/ai';

export const ASR_ENGINE_LABELS: Record<string, string> = {
  local: '端侧转写',
  compatible: '自定义转写 API',
  qwen3_asr: 'Qwen3-ASR',
  moss: 'MOSS',
  sensevoice: 'SenseVoice',
  faster_whisper: 'Whisper',
};

export function getFileNameFromUri(uri: string): string {
  const parts = uri.split(/[\\/]/);
  const name = parts[parts.length - 1] || uri;
  return decodeURIComponent(name);
}

type SubtitleActions = {
  selectedAudio: ListeningAudio | null;
  refreshPractices: () => Promise<void>;
  showToast: (message: string) => void;
  setError: (message: string | null) => void;
  onSaved?: (audio: ListeningAudio) => Promise<void>;
  onPreview?: (cues: SubtitleCue[]) => void;
};

export function useListeningSubtitles({
  selectedAudio,
  refreshPractices,
  showToast,
  setError,
  onSaved,
  onPreview,
}: SubtitleActions) {
  const [aiStatus, setAiStatus] = useState<string | null>(null);
  const subtitleTaskRef = useRef(false);
  const handleUploadSubtitle = useCallback(
    async (mode: SubtitleImport, lang: TargetLang) => {
      if (!selectedAudio || subtitleTaskRef.current) return;
      subtitleTaskRef.current = true;
      setError(null);
      setAiStatus(t('请选择字幕文件…', 'Selecciona un archivo de subtítulos…'));
      try {
        const result = await DocumentPicker.getDocumentAsync({ type: 'text/*', copyToCacheDirectory: true });
        if (result.canceled || !result.assets?.length) return;
        setAiStatus(t('正在导入字幕…', 'Importando subtítulos…'));
        const content = await FileSystem.readAsStringAsync(result.assets[0].uri);
        const imported = parseSubtitleCues(content);
        if (!imported.length) throw new Error(t('没有找到带时间轴的字幕，请选择 SRT 或 VTT 文件。', 'Selecciona un SRT o VTT con marcas de tiempo.'));
        const existing = selectedAudio.subtitle_uri && mode !== 'bilingual'
          ? parseSubtitleCues(await FileSystem.readAsStringAsync(selectedAudio.subtitle_uri))
          : [];
        const cues = mergeSubtitleLanguage(existing, imported, mode === 'english' ? 'en' : lang, mode === 'bilingual' ? 'bilingual' : 'translation');
        const dir = (await FileSystem.getDocumentDirectoryAsync()) + 'listening/';
        await FileSystem.makeDirectoryAsync(dir);
        const marker = cues.find(cue => cue.track)?.track?.language ?? 'en';
        const uri = `${dir}${Date.now()}_${marker}.srt`;
        await FileSystem.writeFileAsync(uri, serializeSubtitleCues(cues));
        await updateAudioSubtitle(selectedAudio.id, uri);
        await onSaved?.({ ...selectedAudio, subtitle_uri: uri });
        await refreshPractices();
        showToast(t('字幕已导入', 'Subtítulos importados'));
      } catch (e: any) {
        setError(t(`添加字幕失败：${e?.message ?? e}`, `No se pudieron importar los subtítulos: ${e?.message ?? e}`));
      } finally {
        subtitleTaskRef.current = false;
        setAiStatus(null);
      }
    },
    [selectedAudio, onSaved, refreshPractices, showToast, setError],
  );

  // Generate subtitles directly through the configured transcription API.
  const handleAiSubtitle = useCallback(async () => {
    if (!selectedAudio || subtitleTaskRef.current) return;
    if (!selectedAudio.audio_uri) {
      setError(t('本地音频文件已清理，请先从云端备份恢复。', 'El archivo de audio local se eliminó. Restaura una copia para usarlo.'));
      return;
    }
    subtitleTaskRef.current = true;
    setError(null);
    const jobIdRef: { current: string | null } = { current: null };
    try {
      const ext = (selectedAudio.audio_uri.split('.').pop() ?? 'mp3').toLowerCase();
      const fileName = `${selectedAudio.name}.${ext}`;
      setAiStatus(t('正在准备转写…', 'Preparando la transcripción…'));
      const { jobId } = await transcribeAudio(selectedAudio.audio_uri, fileName);
      jobIdRef.current = jobId;
      const engine = await getActiveAsrEngine();
      const engineLabel = engine ? `${ASR_ENGINE_LABELS[engine.backend] ?? engine.backend} ${engine.model}`.trim() : '';
      setAiStatus(engineLabel ? t(`正在转写（${engineLabel}）…`, `Transcribiendo (${engineLabel})…`) : t('正在转写…', 'Transcribiendo…'));
      const srt = await waitForSubtitles(jobId, (progress) => {
        setAiStatus(t(`正在转写（${engineLabel}）… ${Math.round(progress * 100)}%`, `Transcribiendo (${engineLabel})… ${Math.round(progress * 100)}%`));
      });
      const dir = (await FileSystem.getDocumentDirectoryAsync()) + 'listening/';
      await FileSystem.makeDirectoryAsync(dir);
      const srtUri = `${dir}${Date.now()}_ai.srt`;
      await FileSystem.writeFileAsync(srtUri, srt);
      await updateAudioSubtitle(selectedAudio.id, srtUri);
      await onSaved?.({ ...selectedAudio, subtitle_uri: srtUri });
      await refreshPractices();
      setAiStatus(null);
      showToast(t('字幕已生成', 'Subtítulos generados'));
      // 生成完直接把结果摆到用户面前。
      onPreview?.(parseSubtitleCues(srt));
    } catch (e: any) {
      setAiStatus(null);
      setError(t(`AI 生成字幕失败：${e?.message ?? e}`, `No se pudieron generar los subtítulos: ${e?.message ?? e}`));
    } finally {
      subtitleTaskRef.current = false;
      if (jobIdRef.current) {
        deleteJob(jobIdRef.current);
      }
    }
  }, [selectedAudio, onSaved, onPreview, refreshPractices, showToast, setError]);

  // Actually run the translate-then-swap flow.
  const runTranslate = useCallback(async (target?: TargetLang) => {
    if (!selectedAudio || subtitleTaskRef.current) return;
    subtitleTaskRef.current = true;
    setError(null);
    const jobIdRef: { current: string | null } = { current: null };
    try {
      const fileName = getFileNameFromUri(selectedAudio.subtitle_uri ?? '');
      const lang = target ?? await getTranslationTargetLang();
      setAiStatus(t('正在上传字幕…', 'Preparando la traducción…'));
      const { jobId } = await translateSubtitlesFile(selectedAudio.subtitle_uri, fileName, {
        lang,
        mode: 'bilingual',
      });
      jobIdRef.current = jobId;
      const srt = await waitForTranslation(jobId, (message) => setAiStatus(message));
      const dir = (await FileSystem.getDocumentDirectoryAsync()) + 'listening/';
      await FileSystem.makeDirectoryAsync(dir);
      const srtUri = `${dir}${Date.now()}_${lang}.srt`;
      await FileSystem.writeFileAsync(srtUri, srt);
      await updateAudioSubtitle(selectedAudio.id, srtUri);
      await onSaved?.({ ...selectedAudio, subtitle_uri: srtUri });
      await refreshPractices();
      setAiStatus(null);
      showToast(t(lang === 'es' ? '已生成英西双语字幕' : '已生成中英双语字幕', 'Subtítulos bilingües generados'));
      onPreview?.(parseSubtitleCues(srt));
    } catch (e: any) {
      setAiStatus(null);
      setError(t(`翻译字幕失败：${e?.message ?? e}`, `No se pudieron traducir los subtítulos: ${e?.message ?? e}`));
    } finally {
      subtitleTaskRef.current = false;
      if (jobIdRef.current) {
        deleteJob(jobIdRef.current);
      }
    }
  }, [selectedAudio, onSaved, onPreview, refreshPractices, showToast, setError]);

  // 直接翻看当前音频的字幕转录结果（生成/导入后均可查看）。
  return { aiStatus, subtitleTaskRef, handleUploadSubtitle, handleAiSubtitle, runTranslate };
}
