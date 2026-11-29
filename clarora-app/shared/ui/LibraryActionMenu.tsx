import { useEffect, useRef, useState } from 'react';
import { BackHandler, KeyboardAvoidingView, Platform, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import { useAppTheme } from './ThemeContext';
import { learningDesign } from './learningDesign';
import { uiText as t } from '../data/uiLanguage';
import { formatMediaBytes, type MediaReleasePreview } from '../services/localMediaRelease';

type Props = {
  name: string;
  kind: 'audio' | 'practice';
  onClose: () => void;
  onRename: (name: string) => Promise<void>;
  onDelete: () => Promise<void>;
  onBatch: () => void;
  onInspectMedia?: (signal: AbortSignal) => Promise<MediaReleasePreview>;
  onReleaseMedia?: (proof: Extract<MediaReleasePreview, { state: 'eligible' }>['proof']) => Promise<void>;
  onRestoreMedia?: () => Promise<void>;
  onOpenBackup?: () => void;
  releasedLocally?: boolean;
  showReleaseOnOpen?: boolean;
};

export function LibraryActionMenu({
  name,
  kind,
  onClose,
  onRename,
  onDelete,
  onBatch,
  onInspectMedia,
  onReleaseMedia,
  onRestoreMedia,
  onOpenBackup,
  releasedLocally = false,
  showReleaseOnOpen = false,
}: Props) {
  const { theme } = useAppTheme();
  const ui = learningDesign(theme);
  const [step, setStep] = useState<'menu' | 'rename' | 'release' | 'delete'>(showReleaseOnOpen ? 'release' : 'menu');
  const [draft, setDraft] = useState(name);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [media, setMedia] = useState<MediaReleasePreview>();
  const [inspecting, setInspecting] = useState(false);
  const scan = useRef<AbortController | null>(null);
  useEffect(() => () => scan.current?.abort(), []);
  const locked = useRef(false);
  const label = kind === 'audio' ? '音频' : '练习组';
  const invalidRename = step === 'rename' && (!draft.trim() || draft.trim() === name);
  const back = () => {
    if (locked.current) return;
    scan.current?.abort();
    scan.current = null;
    setInspecting(false);
    setError('');
    if (step === 'menu') onClose();
    else { setStep('menu'); setMedia(undefined); }
  };
  useEffect(() => {
    const handler = BackHandler.addEventListener('hardwareBackPress', () => { back(); return true; });
    return () => handler.remove();
  }, [step, onClose]);
  const run = async (action: () => Promise<void>) => {
    if (locked.current) return;
    locked.current = true; setBusy(true); setError('');
    try { await action(); onClose(); }
    catch (e: any) { setError(e?.message ?? '操作失败，请重试。'); }
    finally { locked.current = false; setBusy(false); }
  };
  const inspect = async () => {
    if (!onInspectMedia || locked.current || scan.current) return;
    const controller = new AbortController();
    scan.current = controller;
    setStep('release'); setError(''); setMedia(undefined); setInspecting(true);
    try {
      const result = await onInspectMedia(controller.signal);
      if (!controller.signal.aborted) setMedia(result);
    } catch (error) {
      if (!controller.signal.aborted) setError((error as Error).message);
    } finally {
      if (scan.current === controller) {
        scan.current = null;
        if (!controller.signal.aborted) setInspecting(false);
      }
    }
  };
  const openRecovery = useRef(showReleaseOnOpen);
  useEffect(() => {
    if (!openRecovery.current) return;
    openRecovery.current = false;
    void inspect();
  }, [inspect]);
  const date = media?.state === 'eligible' ? media.proof.date : media?.state === 'released' ? media.date : undefined;
  const displayDate = date && !Number.isNaN(Date.parse(date)) ? new Date(date).toLocaleString() : date;
  const size = media?.state === 'eligible' ? formatMediaBytes(media.proof.bytes) : '';
  const messages = {
    eligible: t('释放后可从此备份恢复音频。字幕和学习记录会保留。', 'Puedes recuperar el audio desde esta copia. Se conservan los subtítulos y el progreso.'),
    released: t('已释放本机副本。恢复后可在原条目播放。', 'La copia local se ha liberado. Puedes recuperar el audio y reproducirlo aquí.'),
    unbacked: t('这段音频的当前版本尚无可验证的备份。', 'Aún no hay una copia verificable de esta versión del audio.'),
    cannotPin: t('当前存储不支持安全锁定备份版本，本机文件已保留。', 'El almacenamiento no permite bloquear la copia. Se conserva el archivo local.'),
    unverified: t('暂时无法验证备份，本机文件已保留。', 'No se pudo comprobar la copia. Se conserva el archivo local.'),
    missing: t('本机文件缺失。可在备份中查找此音频。', 'Falta el archivo local. Puedes buscar este audio en las copias.'),
    playing: t('音频正在使用，请先结束播放或转写。', 'El audio está en uso. Detén la reproducción o transcripción.'),
    protected: t('这是受保护的文件，或仍被其他条目使用。', 'El archivo está protegido o se utiliza en otros elementos.'),
  };
  const primary = step === 'release'
    ? media?.state === 'eligible' && onReleaseMedia ? () => run(() => onReleaseMedia(media.proof))
      : media?.state === 'released' && onRestoreMedia ? () => run(onRestoreMedia)
        : (media?.state === 'unbacked' || media?.state === 'missing') && onOpenBackup ? onOpenBackup
          : !media || media.state === 'unverified' ? () => void inspect() : undefined
    : step === 'delete' ? () => run(onDelete) : () => run(() => onRename(draft.trim()));
  const primaryLabel = step === 'release'
    ? media?.state === 'eligible' ? t(`释放 ${size}`, `Liberar ${size}`)
      : media?.state === 'released' ? t('从备份恢复', 'Recuperar desde la copia')
        : media?.state === 'unbacked' || media?.state === 'missing' ? t('前往备份', 'Ir a copias de seguridad') : t('重试', 'Reintentar')
    : step === 'delete' ? '确认删除' : '保存名称';
  const actionRow = (title: string, detail: string, action: () => void, danger = false) => (
    <Pressable accessibilityRole="button" accessibilityLabel={title} onPress={action}
      style={({ pressed }) => [ui.row, { flexDirection: 'row', alignItems: 'center', padding: 16, gap: 12, backgroundColor: pressed ? theme.surfaceHover : theme.bg }]}>
      <View style={{ flex: 1, gap: 5 }}>
        <Text style={{ color: danger ? theme.danger : theme.text, fontSize: 16, fontWeight: '600' }}>{title}</Text>
        <Text style={{ color: theme.textMuted, fontSize: 13, lineHeight: 20 }}>{detail}</Text>
      </View>
      <Text style={{ color: theme.textMuted, fontSize: 20 }}>›</Text>
    </Pressable>
  );
  return <KeyboardAvoidingView behavior={Platform.OS === 'ios' ? 'padding' : undefined}
    style={[StyleSheet.absoluteFillObject, { zIndex: 80, backgroundColor: 'rgba(0,0,0,0.3)', justifyContent: 'center', alignItems: 'center', padding: 18 }]}>
    <Pressable accessibilityLabel="关闭操作面板" accessibilityRole="button" disabled={busy} onPress={onClose} style={StyleSheet.absoluteFillObject} />
    <View accessibilityViewIsModal style={[ui.panel, { width: '100%', maxWidth: 440, maxHeight: '90%', gap: 20 }]}>
      <View style={{ flexDirection: 'row', alignItems: 'center', gap: 12 }}>
        <Text style={{ flex: 1, color: theme.text, fontSize: 22, fontWeight: '700' }}>{step === 'menu' ? `${label}操作` : step === 'rename' ? `重命名${label}` : step === 'release' ? t('释放本机空间', 'Liberar espacio local') : `删除${label}？`}</Text>
        <Pressable accessibilityRole="button" disabled={busy} onPress={onClose} hitSlop={8}><Text style={{ color: theme.textSecondary, fontSize: 14 }}>关闭</Text></Pressable>
      </View>
      <ScrollView style={{ flexShrink: 1 }} keyboardShouldPersistTaps="handled" contentContainerStyle={{ gap: 16 }}>
        <Text selectable style={{ color: theme.textSecondary, fontSize: 15, lineHeight: 23 }}>{name}</Text>
        {step === 'menu' ? <View style={{ gap: 10 }}>
          {actionRow('重命名', `修改${label}的显示名称`, () => setStep('rename'))}
          {actionRow('批量管理', kind === 'audio' ? '选择多个音频，一起整理或删除' : '选择多个练习组，一起整理或删除', () => { onClose(); onBatch(); })}
          {kind === 'audio' && onInspectMedia && actionRow(
            releasedLocally ? t('已释放本机副本', 'Copia local liberada') : t('检查本机副本', 'Comprobar copia local'),
            releasedLocally ? t('查看恢复选项', 'Ver opciones de recuperación') : t('检查备份和可释放空间', 'Comprobar la copia de seguridad y el espacio disponible'),
            () => void inspect(),
          )}
          <View style={{ height: 1, backgroundColor: theme.border, marginVertical: 4 }} />
          {actionRow(`删除${label}`, '移除前需要再次确认', () => setStep('delete'), true)}
        </View> : step === 'rename' ? <View style={{ gap: 8 }}>
          <Text style={ui.label}>新名称</Text>
          <TextInput accessibilityLabel="新名称" value={draft} onChangeText={setDraft} editable={!busy}
            onSubmitEditing={() => { if (draft.trim() && draft.trim() !== name) void run(() => onRename(draft.trim())); }}
            style={[ui.input, { borderWidth: 1, color: theme.text, fontSize: 16 }]} />
          <Text style={{ color: theme.textMuted, fontSize: 13 }}>仅修改名称，不改变学习内容。</Text>
        </View> : step === 'release' ? <View style={{ gap: 8 }}>
          <Text style={{ color: theme.textSecondary, lineHeight: 22 }}>
            {media ? messages[media.state] : inspecting ? t('正在验证备份…', 'Comprobando la copia…') : ''}
          </Text>
          {!!displayDate && <Text style={{ color: theme.textMuted }}>{t(`备份版本 ${displayDate}`, `Copia de ${displayDate}`)}</Text>}
        </View> : <Text style={{ color: theme.textSecondary, fontSize: 14, lineHeight: 22 }}>
          {kind === 'audio' ? '将从资料库移除此音频，并清理 App 内保存的音频及字幕文件。此操作无法撤销。' : '将删除此练习组及组内音频，并清理 App 内保存的相关文件。此操作无法撤销。'}
        </Text>}
        {!!error && <Text accessibilityRole="alert" style={{ color: theme.danger, lineHeight: 22 }}>{error}</Text>}
      </ScrollView>
      {step !== 'menu' && <View style={{ flexDirection: 'row', justifyContent: 'flex-end', gap: 10 }}>
        <Pressable accessibilityRole="button" disabled={busy} onPress={back} style={[ui.button, { paddingHorizontal: 18, backgroundColor: theme.surfaceHover }]}><Text style={{ color: theme.textSecondary }}>返回</Text></Pressable>
        {primary && !inspecting && <Pressable accessibilityRole="button" disabled={busy || invalidRename}
          onPress={() => void primary()}
          style={[ui.button, { paddingHorizontal: 20, backgroundColor: step === 'delete' ? theme.danger : theme.accent, opacity: busy || invalidRename ? 0.5 : 1 }]}>
          <Text style={{ color: '#fff', fontWeight: '600' }}>{busy ? t('处理中…', 'Procesando…') : primaryLabel}</Text>
        </Pressable>}
      </View>}
    </View>
  </KeyboardAvoidingView>;
}
