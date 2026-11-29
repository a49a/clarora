import { useEffect, useRef, useState } from 'react';
import { Platform, Pressable, ScrollView, StyleSheet, Switch, Text, TextInput, View } from 'react-native';
import { Details } from '../ui/Details';
import { SecretInput } from '../ui/SecretInput';
import { useAppTheme } from '../ui/ThemeContext';
import { getSetting, setSetting } from '../data/database';
import { targetLabel, type TargetLang } from '../data/language';
import { getTranslationTargetLang, setTranslationTargetLang } from '../data/languageSettings';
import { useUiLang, setUiLanguage, uiText as t } from '../data/uiLanguage';
import { loadStorageConfig, saveStorageConfig, DEFAULT_STORAGE, type StorageConfig } from '../services/objectStorage';
import { listBackups, uploadLibrary, type BackupInfo } from '../services/librarySync';
import { hasRestorePoint, inspectBackup, runRestore, resumePendingRestore, restoreFromCheckpoint, type RestorePreview } from '../services/restoreCoordinator';
import { loadAiConfig, saveAiConfig, DEFAULT_AI, LOCAL_ASR_MODELS, AI_PROVIDERS, downloadLocalModel, deleteLocalModel, localModelDownloaded, type AiConfig, type AiProvider } from '../services/ai';
import { loadClipboardMode, saveClipboardMode, type ClipboardImportMode } from '../services/videoImportSettings';

export default function SettingsScreen() {
  const { theme } = useAppTheme();
  const styles = StyleSheet.create({
    page: { flex: 1, backgroundColor: theme.bg }, content: { padding: 24, gap: 18, width: '100%', maxWidth: 920, alignSelf: 'center' },
    title: { fontSize: 30, fontWeight: '700', color: theme.text }, label: { fontSize: 15, fontWeight: '600', color: theme.text },
    hint: { color: theme.textSecondary, lineHeight: 22 }, section: { padding: 18, gap: 12, backgroundColor: theme.surface, borderRadius: 16 },
    row: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: 10 },
    input: { borderWidth: 1, borderColor: theme.border, borderRadius: 9, padding: 12, color: theme.text, backgroundColor: theme.bg, minHeight: 44 },
    button: { paddingHorizontal: 16, paddingVertical: 12, borderRadius: 10, backgroundColor: theme.surfaceHover },
    selected: { borderWidth: 1, borderColor: theme.accent }, status: { color: theme.accent, lineHeight: 22 },
  });
  const [storage, setStorage] = useState<StorageConfig>({ ...DEFAULT_STORAGE });
  const [ai, setAi] = useState<AiConfig>({ ...DEFAULT_AI });
  const [backups, setBackups] = useState<BackupInfo[]>([]);
  const [selectedBackup, setSelectedBackup] = useState('');
  const [restorePreview, setRestorePreview] = useState<RestorePreview | null>(null);
  const [canRollback, setCanRollback] = useState(false);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [ready, setReady] = useState(false);
  const [status, setStatus] = useState('');
  const [aiStatus, setAiStatus] = useState('');
  const [savedAiKey, setSavedAiKey] = useState(false);
  const [translationLang, setTranslationLang] = useState<TargetLang>('zh');
  const uiLang = useUiLang();
  const [fontSize, setFontSize] = useState(24);
  const [scrollSpeed, setScrollSpeed] = useState('normal');
  const [localReady, setLocalReady] = useState<Record<string, boolean>>({});
  const [clipboardMode, setClipboardMode] = useState<ClipboardImportMode>('hint');
  useEffect(() => {
    let mounted = true;
    if (Platform.OS === 'macos' || Platform.OS === 'windows') {
      (async () => {
        const entries = await Promise.all(LOCAL_ASR_MODELS.map(async model => [model.id, await localModelDownloaded(model.id)] as const));
        if (mounted) setLocalReady(Object.fromEntries(entries));
      })().catch(() => {});
    }
    return () => { mounted = false; };
  }, []);
  useEffect(() => {
    let mounted = true;
    hasRestorePoint().then(value => { if (mounted) setCanRollback(value); }).catch(() => {});
    return () => { mounted = false; };
  }, []);
  const refreshLocalModels = async () => {
    const entries = await Promise.all(LOCAL_ASR_MODELS.map(async model => [model.id, await localModelDownloaded(model.id)] as const));
    setLocalReady(Object.fromEntries(entries));
  };
  useEffect(() => {
    let mounted = true;
    Promise.all([loadStorageConfig(), loadAiConfig().catch((error: Error) => { if (mounted) setAiStatus(error.message); return loadAiConfig({ includeSecrets: false }); }), getSetting('flashcard_font_size'), getSetting('scroll_speed'), getTranslationTargetLang(), loadClipboardMode()]).then(([s, a, f, speed, lang, clipboard]) => {
      if (!mounted) return;
      setStorage(s); setAi(a); setSavedAiKey(!!a.apiKey); setFontSize(Number(f) || 24); setScrollSpeed(speed || 'normal'); setTranslationLang(lang); setClipboardMode(clipboard); setReady(true);
    }).catch(() => { if (mounted) setStatus(t("设置读取失败，请重新打开设置页", "No se pudieron cargar los ajustes. Abre la pantalla de nuevo.")); });
    return () => { mounted = false; };
  }, []);
  const run = async (action: () => Promise<string>) => {
    if (busyRef.current) return;
    busyRef.current = true; setBusy(true); setStatus(t("正在处理…", "Procesando…"));
    try { setStatus(await action()); } catch (error) { setStatus((error as Error).message || t("操作失败", "No se pudo completar la operación")); }
    finally { busyRef.current = false; setBusy(false); }
  };
  const saveAi = async () => {
    if (busyRef.current) return;
    busyRef.current = true; setBusy(true); setAiStatus(t("正在保存…", "Guardando…"));
    try {
      const saved = await saveAiConfig(ai, t);
      setAi(saved);
      setSavedAiKey(!!saved.apiKey);
      setAiStatus(saved.apiKey ? t("AI 配置已保存，API Key 已保存（尚未验证服务端授权）", "Configuración de IA y clave guardadas. Permisos pendientes de verificar.") : t("AI 配置已保存；未填写 API Key，远程 AI 服务无法使用", "Configuración de IA guardada. Añade una clave para usar el servicio remoto."));
    } catch (error) {
      const detail = (error as Error).message || t("请重试", "Vuelve a intentarlo");
      setAiStatus(t(`保存失败：${detail}；输入内容已保留`, `No se pudo guardar. Se conservó lo que escribiste.\n${detail}`));
    } finally { busyRef.current = false; setBusy(false); }
  };
  const button = (label: string, onPress: () => void, selected = false) => <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy || !ready, selected }} disabled={busy || !ready} onPress={onPress}
    style={[styles.button, selected && styles.selected, (busy || !ready) && { opacity: 0.45 }]}><Text style={styles.label}>{label}</Text></Pressable>;
  const field = (label: string, value: string, onChange: (s: string) => void, placeholder = '', secret = false) => <View style={{ gap: 6 }}>
    <Text style={styles.label}>{label}</Text>{secret ? <View style={styles.input}>
      <SecretInput accessibilityLabel={label} value={value} textColor={theme.text}
        onChangeText={text => { if (!busyRef.current) onChange(text); }}
        placeholder={placeholder} autoCorrect={false} autoCapitalize="none" editable={ready} />
    </View> : <TextInput accessibilityLabel={label} style={styles.input} value={value}
      onChangeText={text => { if (!busyRef.current) onChange(text); }}
      placeholder={placeholder} placeholderTextColor={theme.textMuted} autoCorrect={false} autoCapitalize="none" editable={ready && !busy} />}
  </View>;
  const storageField = (key: keyof StorageConfig, label: string, placeholder = '', secret = false) => field(label, String(storage[key]), value => { setStorage(s => ({ ...s, [key]: value })); setBackups([]); setSelectedBackup(''); }, placeholder, secret);
  const aiField = (key: keyof AiConfig, label: string, placeholder = '', secret = false) => field(label, String(ai[key] ?? ''), value => { setAi(s => ({ ...s, [key]: value })); setAiStatus(t("有未保存的更改", "Hay cambios sin guardar")); if (key === 'apiKey') setSavedAiKey(false); }, placeholder, secret);
  const selectStorageProvider = (provider: StorageConfig['provider']) => {
    setStorage(current => {
      const next = { ...current, provider };
      if (provider === 'oss') {
        if (!next.endpoint || next.endpoint.includes('amazonaws.com')) next.endpoint = 'https://oss-cn-hangzhou.aliyuncs.com';
        if (!next.region || next.region === 'ap-southeast-1') next.region = 'cn-hangzhou';
        next.pathStyle = false;
      } else if (next.endpoint.includes('aliyuncs.com')) {
        next.endpoint = '';
        if (next.region === 'cn-hangzhou') next.region = '';
      }
      return next;
    });
    setBackups([]); setSelectedBackup(''); setRestorePreview(null);
  };
  const selectAiProvider = (provider: AiProvider) => {
    const preset = AI_PROVIDERS.find(item => item.id === provider);
    const changed = ai.provider !== provider;
    setAi(current => ({
      ...current,
      provider,
      baseUrl: provider === 'custom' ? (current.provider === 'custom' ? current.baseUrl : '') : (preset?.baseUrl || ''),
      model: current.provider === provider ? current.model : (preset?.defaultModel || current.model),
      apiKey: changed ? '' : current.apiKey,
      asrApiKey: changed ? '' : current.asrApiKey,
    }));
    if (changed) setSavedAiKey(false);
    setAiStatus(changed ? t("已切换服务类型，请填写对应的 API Key 后保存", "Tipo de servicio cambiado. Introduce la clave de API y guarda los cambios.") : t("有未保存的更改", "Hay cambios sin guardar"));
  };
  const refreshBackups = async () => { const list = await listBackups(); setBackups(list); setSelectedBackup(list[0]?.key || ''); setRestorePreview(null); return list; };
  const backupLabel = (backup: BackupInfo) => {
    const timestamp = backup.createdAt ? Date.parse(backup.createdAt) : parseInt(backup.id.split('-')[0], 36);
    const date = new Date(timestamp);
    return `${Number.isNaN(date.getTime()) ? t("备份", "Copia de seguridad") : date.toLocaleString()} · ${backup.id.slice(-6)}`;
  };
  // 处理上次未完成的备份恢复:已提交的幂等清理,提交前的撤销。
  useEffect(() => { void resumePendingRestore().catch(() => {}); }, []);
  return <View style={styles.page}><ScrollView contentContainerStyle={styles.content} keyboardShouldPersistTaps="handled">
    <Text style={styles.title}>{t("设置", "Ajustes")}</Text>
    <Text style={styles.hint}>{t("资料保存在本机。所有客户端功能开放，无需 Clarora 账号。", "Los datos se guardan en este dispositivo. Todas las funciones están disponibles sin cuenta de Clarora.")}</Text>
    <View accessibilityLiveRegion="polite"><Text style={styles.status}>{status}</Text></View>
    <View style={styles.section}>
      <Text style={styles.label}>{t("外观", "Apariencia")}</Text>
      <Text style={styles.hint}>{t("与桌面客户端使用同一套深林配色，明暗跟随系统外观。", "La aplicación comparte los colores de escritorio y sigue el tema del sistema.")}</Text>
    </View>
    <View style={styles.section}>
      <Text style={styles.label}>{t("视频导入 · 剪贴板链接识别", "Importar vídeo · Enlaces del portapapeles")}</Text>
      <Text style={styles.hint}>{t("在 B 站复制分享链接后回到 Clarora：优先使用 B 站「分享 → 更多 → Clarora」最稳定。这里决定剪贴板链接的提示方式。", "Comparte un enlace de Bilibili mediante Compartir → Más → Clarora o copia el enlace y vuelve aquí. Configura qué hacer con los enlaces copiados.")}</Text>
      <View style={styles.row}>
        {([
          ['hint', t("仅提示条（推荐）", "Mostrar aviso (recomendado)")],
          ['auto', t("识别到 B 站链接自动弹出", "Abrir al detectar un enlace de Bilibili")],
          ['off', t("关闭", "Cerrar")],
        ] as const).map(([mode, label]) => (
          <View key={mode}>{button(label, () => { void run(async () => { await saveClipboardMode(mode); setClipboardMode(mode); return mode === 'auto' ? t("已开启自动弹出；iOS 首次读取剪贴板可能显示系统粘贴确认", "Apertura automática activada. iOS puede pedir permiso para pegar.") : mode === 'off' ? t("已关闭剪贴板链接识别", "Detección de enlaces del portapapeles desactivada") : t("已切换为仅提示条", "Aviso del portapapeles activado"); }); }, clipboardMode === mode)}</View>
        ))}
      </View>
      {clipboardMode === 'auto' ? <Text style={styles.hint}>{t("自动弹出只在检测到新的剪贴板链接时触发一次；iOS 可能显示系统粘贴确认，Android 12+ 会显示系统粘贴提示。", "La apertura automática se activa una vez por enlace nuevo. El sistema puede mostrar un aviso o pedir permiso para pegar.")}</Text> : null}
    </View>
    <View style={styles.section}><Text style={styles.label}>{t("卡片文字大小", "Tamaño de texto")} · {fontSize}</Text><View style={styles.row}>
      {[-2, 2].map(delta => <View key={delta}>{button(delta < 0 ? 'A−' : 'A+', () => { const size = Math.max(16, Math.min(34, fontSize + delta)); void run(async () => { await setSetting('flashcard_font_size', String(size)); setFontSize(size); return t("文字大小已保存", "Tamaño de texto guardado"); }); })}</View>)}
    </View></View>
    <View style={styles.section}>
      <Text style={styles.label}>{t("界面语言", "Idioma de la interfaz")}</Text>
      <Text style={styles.hint}>{t("界面语言与字幕和 AI 的翻译语言可分别设置。", "Puedes elegir por separado el idioma de los subtítulos y de la IA.")}</Text>
      <View style={styles.row}>
        {(['zh', 'es'] as const).map(lang => <View key={lang}>{button(lang === 'es' ? 'Español' : '中文 (简体)', () => { void run(async () => { await setUiLanguage(lang); return t('界面语言已切换为中文', 'Idioma cambiado a español'); }); }, uiLang === lang)}</View>)}
      </View>
    </View>
    <View style={styles.section}>
      <Text style={styles.label}>{t("翻译与 AI 语言", "Idioma de traducción e IA")}</Text>
      <Text style={styles.hint}>{t("切换到 Español 后，英文字幕会翻译成西班牙语；已有字幕文件不会被覆盖。", "Este ajuste se aplica a las nuevas traducciones de subtítulos y a las respuestas de IA.")}</Text>
      <View style={styles.row}>
        {(['zh', 'es'] as const).map(lang => <View key={lang}>{button(targetLabel(lang), () => { void run(async () => { await setTranslationTargetLang(lang); setTranslationLang(lang); return t(`翻译语言已切换为 ${targetLabel(lang)}`, `Idioma de traducción cambiado a ${targetLabel(lang)}`); }); }, translationLang === lang)}</View>)}
      </View>
    </View>
    <Details title={t("同步与备份 · 自有存储", "Sincronización y copias · Almacenamiento propio")} initialOpen><View style={styles.section}>
      <Text style={styles.hint}>{t("在各设备配置相同的 Bucket 和资料库前缀。先在一台设备备份，再在另一台选择版本合并。每次备份保留独立版本。", "Usa el mismo bucket y prefijo en todos los dispositivos. Crea una copia en uno y selecciona la versión que quieras combinar en el otro.")}</Text>
      <View style={styles.row}>{(['s3', 'oss'] as const).map(provider => <View key={provider}>{button(provider === 's3' ? t("S3 兼容存储", "Almacenamiento compatible con S3") : t("阿里云 OSS", "Alibaba Cloud OSS"), () => selectStorageProvider(provider), storage.provider === provider)}</View>)}</View>
      <Text style={styles.hint}>{t("可直接粘贴 Bucket 域名或阿里云 OSS 的 Endpoint；保存时会自动整理 Bucket 前缀、Region 和地址。凭证请使用只允许访问该资料库的专用密钥。", "Pega el dominio del bucket o el endpoint de Alibaba Cloud OSS. Al guardar se normalizan el prefijo, la región y la dirección. Usa credenciales con acceso limitado a esta biblioteca.")}</Text>
      {storageField('endpoint', t("Endpoint（服务域名，不含 Bucket）", "Endpoint (dominio del servicio, sin el bucket)"), storage.provider === 'oss' ? 'https://oss-cn-hangzhou.aliyuncs.com' : 'https://s3.ap-southeast-1.amazonaws.com')}
      {storageField('region', 'Region', storage.provider === 'oss' ? 'cn-hangzhou' : 'ap-southeast-1')}
      {storageField('bucket', 'Bucket')}{storageField('prefix', t("资料库前缀", "Prefijo de la biblioteca"), 'clarora')}
      {storageField('accessKeyId', 'Access Key ID')}{storageField('secretAccessKey', 'Secret Access Key', '', true)}
      {storageField('sessionToken', t("临时凭证 Token（可选）", "Token de sesión (opcional)"), '', true)}
      {storage.provider === 's3' && <View style={styles.row}><Switch accessibilityLabel={t("Path-style 地址", "Dirección de tipo path-style")} disabled={busy || !ready} value={storage.pathStyle} onValueChange={pathStyle => { setStorage(s => ({ ...s, pathStyle })); setBackups([]); setSelectedBackup(''); }} /><Text style={styles.hint}>{t("Path-style（按存储商要求启用）", "Path-style (si lo exige el proveedor)")}</Text></View>}
      <Text style={styles.hint}>{t("凭证保存在本机：正式版存入系统凭证保险库（macOS 钥匙串 / Windows 凭证管理器），开发版与移动端存应用数据库；均不进入云备份。请使用仅可访问该资料库的专用密钥。备份通过 HTTPS 传输，未提供端到端加密。", "Las credenciales se guardan localmente, en el almacén del sistema en las versiones de escritorio distribuidas y en la base de datos en desarrollo y en móvil. Las copias se transfieren por HTTPS sin cifrado de extremo a extremo y excluyen las credenciales.")}</Text>
      <View style={styles.row}>
        {button(t("保存并读取备份", "Guardar y buscar copias"), () => { void run(async () => { const saved = await saveStorageConfig(storage); setStorage(saved); const list = await refreshBackups(); return t(`连接成功，找到 ${list.length} 个备份（已验证读取权限）`, `Conexión correcta. ${list.length} copias disponibles.`); }); })}
        {button(t("备份本机资料", "Crear copia de los datos locales"), () => { void run(async () => { const saved = await saveStorageConfig(storage); setStorage(saved); const result = await uploadLibrary(setStatus); await refreshBackups(); return t(`备份完成：${result.words} 个单词，${result.sentenceCards} 张句子卡，${result.audios} 个音频，${result.files} 个附件`, `Copia completada. ${result.words} palabras, ${result.sentenceCards} tarjetas, ${result.audios} audios y ${result.files} adjuntos.`); }); })}
      </View>
      <Text style={styles.hint}>{t("合并保留本机已有内容，补入缺少的记录；复习进度采用较晚评分。不会传播删除，也不会自动覆盖本机编辑。同日统计取较大值，不累加多设备时长。", "La combinación añade los registros que faltan y conserva los cambios locales. Usa la última calificación de repaso y el mayor valor de las estadísticas de cada día.")}</Text>
      {backups.length > 0 && <>
        <Text style={styles.label}>{t("选择要合并的版本", "Elige la versión a combinar")}</Text>
        <ScrollView style={{ maxHeight: 220 }} nestedScrollEnabled>{backups.map(backup => <View key={backup.key} style={{ marginBottom: 6 }}>
          {button(backupLabel(backup), () => { setSelectedBackup(backup.key); void run(async () => { const preview = await inspectBackup(backup.key); setRestorePreview({ operation_id: preview.operation_id, summary: preview.summary, attachments: preview.attachments, local_fingerprint: preview.local_fingerprint, backup_fingerprint: preview.backup_fingerprint, words: preview.summary.words, aiCards: preview.summary.aiCards }); return t(`预览就绪：${preview.summary.words} 个单词、${preview.summary.sentenceCards} 张句子卡、${preview.summary.aiCards} 张问答卡、${preview.attachments} 个附件`, `Previsualización lista. ${preview.summary.words} palabras, ${preview.summary.sentenceCards} tarjetas de frases, ${preview.summary.aiCards} tarjetas de preguntas y ${preview.attachments} adjuntos.`); }); }, selectedBackup === backup.key)}
        </View>)}</ScrollView>
        {restorePreview && <Text style={styles.hint}>{t(`将合并 ${restorePreview.words} 个单词、${restorePreview.aiCards} 张问答卡与 ${restorePreview.attachments} 个附件；合并前自动创建本机恢复点。`, `Se combinarán ${restorePreview.words} palabras, ${restorePreview.aiCards} tarjetas de preguntas y ${restorePreview.attachments} adjuntos. Se creará un punto de restauración local.`)}</Text>}
        {button(t("确认合并到本机", "Confirmar combinación local"), () => { if (!selectedBackup || !restorePreview) return; void run(async () => { const { operation_id } = await runRestore(selectedBackup, restorePreview, message => setStatus(message)); setRestorePreview(null); void resumePendingRestore(); setCanRollback(true); return t(`合并完成（操作 ${operation_id}）。`, `Combinación completada (operación ${operation_id}).`); }); })}
        <Text style={styles.hint}>{t("选择版本后会先预览内容数量；确认合并前自动创建本机恢复点，可回退。", "Selecciona una versión para ver su contenido. Antes de combinar se creará un punto de restauración.")}</Text>
      </>}
      {canRollback && button(t("从恢复点回退到合并前", "Volver al punto de restauración"), () => { void run(async () => { await restoreFromCheckpoint(); setCanRollback(false); return t("已回退到合并前的学习资料。", "Se restauraron los datos anteriores a la combinación."); }); })}
    </View></Details>
    {(Platform.OS === 'macos' || Platform.OS === 'windows') && <Details title={t("字幕转写引擎", "Motor de transcripción")}><View style={styles.section}>
      <Text style={styles.hint}>{t("「端侧模型」在本机离线生成字幕，音频不上传、不消耗转写 API；英文字幕的翻译仍使用「AI 服务」中的聊天模型。macOS 依赖 whisper.cpp 与 sherpa-onnx 本机库，Windows 依赖 clarora_asr.dll（安装与构建见平台文档），模型首次使用前需在本区块下载。", "El modelo local transcribe sin conexión. La traducción usa el modelo de chat de los ajustes de IA. Descarga el modelo antes de usarlo. macOS requiere whisper.cpp y sherpa-onnx, y Windows requiere clarora_asr.dll.")}</Text>
      <View style={styles.row}>
        {button(t("端侧模型（离线）", "Modelo local (sin conexión)"), () => { void run(async () => { await saveAiConfig({ ...ai, asrEngine: 'local' }); setAi(s => ({ ...s, asrEngine: 'local' })); return t("已选择端侧模型转写", "Transcripción local seleccionada"); }); }, ai.asrEngine === 'local')}
        {button(t("自定义转写 API", "API de transcripción personalizada"), () => { void run(async () => { await saveAiConfig({ ...ai, asrEngine: 'compatible' }); setAi(s => ({ ...s, asrEngine: 'compatible' })); return t("已选择自定义转写 API", "API de transcripción personalizada seleccionada"); }); }, ai.asrEngine === 'compatible')}
      </View>
      {ai.asrEngine === 'local' && <>
        <Text style={styles.label}>{t("端侧模型", "Modelo en el dispositivo")}</Text>
        <View style={{ gap: 8 }}>
          {LOCAL_ASR_MODELS.map(model => <View key={model.id} style={styles.row}>
            {button(`${model.label} · ${model.size}`, () => { void run(async () => { await saveAiConfig({ ...ai, localModel: model.id, asrEngine: 'local' }); setAi(s => ({ ...s, localModel: model.id, asrEngine: 'local' })); return localReady[model.id] ? `已选择 ${model.label}` : `已选择 ${model.label}，请先下载`; }); }, ai.localModel === model.id)}
            {localReady[model.id]
              ? <Text style={styles.hint}>{t("已下载", "Descargado")}</Text>
              : button(t("下载", "Descargar"), () => { void run(async () => { const message = await downloadLocalModel(model.id); await refreshLocalModels(); return message; }); })}
            {localReady[model.id] && ai.localModel !== model.id && button(t("删除", "Eliminar"), () => { void run(async () => { const message = await deleteLocalModel(model.id); await refreshLocalModels(); return message; }); })}
          </View>)}
        </View>
        <Text style={styles.hint}>{t("中文内容选 SenseVoice（支持中英日韩粤，自动检测语言）；纯英文内容选 Whisper .en 模型（更小更准）。英文字幕的中文翻译都由「AI 服务」的聊天模型完成。", "Usa SenseVoice para chino, inglés, japonés, coreano o cantonés. Para audio en inglés también puedes elegir un modelo Whisper .en. Las traducciones usan el modelo de chat configurado.")}</Text>
      </>}
    </View></Details>}
    <Details title={t("AI 服务", "Servicio de IA")}><View style={styles.section}>
      <Text style={styles.hint}>{t("选择服务类型后填写模型和密钥。OpenAI 兼容可直接使用 OpenAI、其他兼容服务或本机服务；OpenCode Go 与 DeepSeek 使用固定官方地址。聊天、翻译、OCR 和转写按需发送当前材料；未配置时仍可使用本地学习。", "Selecciona un proveedor y configura el modelo y la clave. OpenAI compatible admite OpenAI y servidores compatibles o locales. OpenCode Go y DeepSeek usan su URL oficial. La IA envía el material necesario para cada solicitud.")}</Text>
      <Text style={styles.label}>{t("服务类型", "Tipo de servicio")}</Text>
      <View style={styles.row}>{AI_PROVIDERS.map(provider => <View key={provider.id}>{button(provider.label, () => selectAiProvider(provider.id), ai.provider === provider.id)}</View>)}</View>
      {ai.provider === 'custom'
        ? aiField('baseUrl', 'API Base URL', 'https://your-provider.example/v1')
        : <Text style={styles.hint}>{t("固定使用官方 Base URL：", "URL base oficial: ")}{AI_PROVIDERS.find(provider => provider.id === ai.provider)?.baseUrl}</Text>}
      {ai.provider === 'opencode_go' && <Text style={styles.hint}>{t("保存后自动发送会话标识和 Clarora User-Agent；仅支持 Chat Completions 模型。", "Las solicitudes incluyen un identificador de sesión y el User-Agent de Clarora. Usa un modelo de Chat Completions.")}</Text>}
      {aiField('apiKey', t("API Key（本机服务可留空）", "Clave API (opcional para servicios locales)"), '', true)}
      {aiField('model', t("聊天模型", "Modelo de chat"))}{aiField('visionModel', t("视觉模型（OCR）", "Modelo visual (OCR)"))}
      {ai.asrEngine === 'local' && <Text style={styles.hint}>{t("当前转写引擎为端侧模型，下方转写配置仅在切换到「自定义转写 API」引擎时生效。", "La transcripción usa un modelo local. Los ajustes siguientes se aplican al elegir una API personalizada.")}</Text>}
      {aiField('asrBaseUrl', t("转写 Base URL（留空沿用上方）", "URL base de transcripción (opcional)"))}{aiField('asrApiKey', t("转写 API Key（留空沿用上方）", "Clave API de transcripción (opcional)"), '', true)}{aiField('asrModel', t("转写模型", "Modelo de transcripción"))}
      <Text style={styles.hint}>{t("转写使用 /audio/transcriptions，模型须支持 verbose_json 与 segments 时间轴。OpenCode Go 和 DeepSeek 仅支持聊天，远端转写请选择本机模型或自定义兼容服务。", "La transcripción usa /audio/transcriptions y requiere verbose_json con segmentos. Para transcribir con OpenCode Go o DeepSeek como proveedor de chat, usa un modelo local o una API compatible.")}</Text>
      <Text style={styles.hint}>{savedAiKey ? t("API Key：已保存（掩码显示）", "Clave API guardada (oculta)") : ai.apiKey ? t("API Key：已填写，待保存", "Clave API pendiente de guardar") : t("API Key：未配置", "Clave API sin configurar")}</Text>
      {button(busy ? t("正在处理…", "Procesando…") : t("保存 AI 配置", "Guardar configuración de IA"), () => { void saveAi(); })}
      <View accessibilityLiveRegion="polite"><Text style={styles.status}>{aiStatus}</Text></View>
    </View></Details>
    <Details title={t("闪卡滚动速度与快捷键", "Velocidad de desplazamiento y atajos de tarjetas")}><View style={styles.section}><View style={styles.row}>
      {(['slow', 'normal', 'fast'] as const).map((speed, i) => <View key={speed}>{button([t("慢", "Lenta"), t("标准", "Normal"), t("快", "Rápida")][i], () => { void run(async () => { await setSetting('scroll_speed', speed); setScrollSpeed(speed); return t("滚动速度已保存", "Velocidad guardada"); }); }, scrollSpeed === speed)}</View>)}
    </View><Text style={styles.hint}>{t("空格：播放 / 暂停 / 翻面；Enter：显示答案；← / →：切换卡片；↑ / ↓：滚动卡片。", "Espacio: reproducir, pausar o voltear. Intro: mostrar respuesta. ← / →: cambiar de tarjeta. ↑ / ↓: desplazar.")}</Text></View></Details>
    <View accessibilityLiveRegion="polite"><Text style={styles.status}>{status}</Text></View>
  </ScrollView></View>;
}
