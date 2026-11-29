import { Platform, Pressable, Text, View } from 'react-native';
import type { TargetLang } from '../data/language';
import { uiText as t, useUiLang } from '../data/uiLanguage';
import { useAppTheme } from './ThemeContext';
import { translationName } from './subtitleImport';

export function StudySubtitleToolbar({
  hasSource, hasTranslation, hasSubtitles, busy, status, onImport, onTranslate, onGenerate, target,
}: {
  hasSource: boolean; hasTranslation: boolean; hasSubtitles: boolean;
  busy: boolean; status: string | null; target: TargetLang;
  onImport: () => void; onTranslate: () => void; onGenerate: () => void;
}) {
  const { theme } = useAppTheme();
  useUiLang();
  const name = translationName(target);
  const subtitleStatus = !hasSubtitles ? t('暂无字幕', 'Sin subtítulos')
    : !hasSource ? t('缺少英文原文', 'Faltan los subtítulos en inglés')
      : hasTranslation ? t('双语字幕已就绪', 'Subtítulos bilingües disponibles')
        : t(`已有英文 · 缺少${name}`, `Inglés disponible · Falta la traducción al ${name}`);
  const button = (label: string, action: () => void, primary = false) => <Pressable accessibilityRole="button" disabled={busy} onPress={action}
    style={({ pressed }) => ({ minHeight: Platform.OS === 'android' ? 48 : Platform.OS === 'ios' ? 44 : 36, justifyContent: 'center', borderRadius: 12, paddingHorizontal: 12, paddingVertical: 8, backgroundColor: primary ? theme.accent : theme.surfaceHover, opacity: busy ? .45 : pressed ? .7 : 1 })}>
    <Text style={{ color: primary ? '#fff' : theme.accent, fontSize: 13, fontWeight: '600' }}>{label}</Text>
  </Pressable>;
  return <View style={{ gap: 8, marginBottom: 10 }}>
    <View style={{ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: 8 }}>
      <Text style={{ color: theme.textSecondary, fontSize: 13, marginRight: 8, flexShrink: 1 }}>{subtitleStatus}</Text>
      {hasSource && !hasTranslation && button(t(`生成${name}字幕`, `Traducir al ${name}`), onTranslate, true)}
      {!hasSubtitles && button(t('AI 生成字幕', 'Generar subtítulos con IA'), onGenerate, true)}
      {button(t('导入字幕', 'Importar subtítulos'), onImport)}
    </View>
    {!!status && <Text accessibilityLiveRegion="polite" style={{ color: theme.accent, fontSize: 13 }}>{status}</Text>}
    {!hasSubtitles && !status && <Text style={{ color: theme.textMuted, fontSize: 12 }}>{t(
      '可导入 SRT / VTT，或先生成原文，再生成译文。单语轨道会按时间轴合并。',
      'Importa un SRT o VTT, o genera el original y después la traducción. Las pistas individuales se sincronizan por tiempo.',
    )}</Text>}
  </View>;
}
