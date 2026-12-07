import { AIChatProvider } from "./shared/ui/AIChatProvider";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { Image, Platform, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import { SafeAreaProvider, SafeAreaView as SafeAreaContextView } from "react-native-safe-area-context";
import HomeScreen from "./shared/screens/index";
import DiscoverScreen from "./shared/screens/discover";
import ListeningScreen from "./shared/screens/listening";
import AudioManagerScreen from "./shared/screens/audioManager";
import GraphScreen from "./shared/screens/graph";
import MeditationScreen from "./shared/screens/meditation";
import ProfileScreen from "./shared/screens/profile";
import OcrScreen from "./shared/screens/ocr";
import PdfScreen from "./shared/screens/pdf";
import SpeakingScreen from "./shared/screens/speaking";
import SentenceSearchScreen from "./shared/screens/sentences";
import StatsScreen from "./shared/screens/stats";
import SettingsScreen from "./shared/screens/settings";
import VideoLearningScreen from "./shared/screens/videoMobile";
import { type Theme } from "./shared/ui/theme";
import VideoImportSheet from "./shared/ui/VideoImportSheet";
import { useVideoImportInbox } from "./shared/ui/useVideoImportInbox";
import { ThemeProvider, useAppTheme } from "./shared/ui/ThemeContext";
import { getSetting, setSetting } from "./shared/data/database";
import { PomodoroProvider, formatPomodoroClock, usePomodoro } from "./shared/ui/PomodoroContext";
import { useAIChat } from "./shared/ui/AIChatProvider";
import { uiText as t, useUiLang } from "./shared/data/uiLanguage";

const screens = [
  { key: "discover", label: "随便学学", detail: "Discover" },
  { key: "flashcard", label: "闪卡复习", detail: "Words" },
  { key: "listening", label: "音频学习", detail: "Focus" },
  { key: "speaking", label: "口语跟读", detail: "Speaking" },
  { key: "video", label: "视频学习", detail: "Video" },
  { key: "ocr", label: "拍照识字", detail: "OCR" },
  { key: "pdf", label: "文档阅读", detail: "PDF" },
  { key: "audio-manager", label: "音频管理", detail: "Library" },
  { key: "graph", label: "词汇表", detail: "Vocabulary" },
  { key: "stats", label: "学习统计", detail: "Stats" },
  { key: "meditation", label: "冥想放松", detail: "Mindfulness" },
  { key: "settings", label: "设置", detail: "Settings" },
  { key: "profile", label: "我的", detail: "Profile" },
] as const;

// Mobile clients keep only the learning surfaces; the PDF reader and vocabulary
// stay desktop-only. Discover and Speaking are hidden on phones for now while
// their mobile experience is reworked. Screens and desktop entries remain, so
// narrowing the mobile scope never deletes code.
const mobileHiddenScreens = new Set([
  "pdf",
  "discover",
  "speaking",
  "graph",
]);

type ScreenKey = (typeof screens)[number]["key"];

// Four fixed bottom tabs: the global AI assistant, audio and flashcards,
// plus a profile hub for video, library tools and settings.
// Icons are text glyphs so they follow the theme colour without an icon font.
type MobileTabKey = ScreenKey | "assistant";
const mobileTabs: Array<{ key: MobileTabKey; label: string; icon: string; accessibilityLabel: string }> = [
  { key: "assistant", label: "AI助手", icon: "✦", accessibilityLabel: "AI 学习助手" },
  { key: "listening", label: "音频", icon: "♫", accessibilityLabel: "音频学习" },
  { key: "flashcard", label: "闪卡", icon: "▤", accessibilityLabel: "闪卡复习" },
  { key: "profile", label: "我的", icon: "☰", accessibilityLabel: "我的" },
];
const mobileProfileKeys: ScreenKey[] = ["video", "audio-manager", "stats", "ocr", "meditation", "settings"];
const primaryKeys: ScreenKey[] = ["discover", "flashcard", "listening"];
const navigationGroups: Array<{ key: string; label: string; screens: ScreenKey[] }> = [
  { key: "practice", label: "专项练习", screens: ["speaking", "video"] },
  { key: "library", label: "资料库", screens: ["audio-manager", "pdf", "graph", "ocr"] },
  { key: "tools", label: "学习工具", screens: ["stats", "meditation"] },
];
const screenLabelsEs: Partial<Record<ScreenKey, string>> = {
  discover: "Aprender libremente",
  flashcard: "Repaso de tarjetas",
  listening: "Audio",
  speaking: "Práctica oral",
  video: "Vídeo",
  ocr: "Texto desde imagen",
  pdf: "Documentos",
  "audio-manager": "Gestión de audio",
  graph: "Vocabulario",
  stats: "Estadísticas",
  meditation: "Meditación",
  settings: "Ajustes",
  profile: "Mi espacio",
};
const tabLabelsEs: Partial<Record<MobileTabKey, string>> = {
  assistant: "IA",
  listening: "Audio",
  flashcard: "Tarjetas",
  profile: "Mi espacio",
};
const groupLabelsEs: Record<string, string> = {
  practice: "Práctica",
  library: "Biblioteca",
  tools: "Herramientas",
};

type ListeningSelection = {
  practiceId: string | null;
  audioId: string | null;
  /** One-shot cue position opened from sentence search. */
  positionMs: number | null;
};

const LAST_ACTIVE_SCREEN_SETTING = "last_active_screen";

function Shell() {
  const { theme } = useAppTheme();
  const uiLang = useUiLang();
  const pomodoro = usePomodoro();
  const assistant = useAIChat();
  const isMobile = Platform.OS === "android" || Platform.OS === "ios";
  const videoImport = useVideoImportInbox(isMobile);
  const RootView = isMobile ? SafeAreaContextView : View;
  const [activeKey, setActiveKey] = useState<ScreenKey>(isMobile ? "profile" : "flashcard");
  const [navigationRestored, setNavigationRestored] = useState(false);
  const [listeningSelection, setListeningSelection] = useState<ListeningSelection>({
    practiceId: null,
    audioId: null,
    positionMs: null,
  });
  const [videoSelection, setVideoSelection] = useState<{ id: string; positionMs: number } | null>(null);
  const [videoRefreshToken, setVideoRefreshToken] = useState(0);
  const [sentenceOpen, setSentenceOpen] = useState(false);
  const styles = makeStyles(theme);
  const [customFocusInput, setCustomFocusInput] = useState("");
  const [expandedGroup, setExpandedGroup] = useState<string | null>(null);
  const [timerExpanded, setTimerExpanded] = useState(false);
  useEffect(() => {
    // Restoring a page or exiting focused listening reveals its location.
    setExpandedGroup(navigationGroups.find(group => group.screens.includes(activeKey))?.key ?? null);
  }, [activeKey]);
  const pomodoroStatus = pomodoro.paused
    ? t("已暂停", "En pausa")
    : pomodoro.phase === "focus" ? t("专注中", "Enfoque") : t("休息中", "Descanso");

  // Restore the last workspace as well as its audio selection. This keeps a
  // relaunch in focused listening study rather than dropping the learner back
  // onto the flashcard home screen.
  useEffect(() => {
    let cancelled = false;
    void getSetting(LAST_ACTIVE_SCREEN_SETTING)
      .then((saved) => {
        if (cancelled || !saved) return;
        // Never restore a screen the current platform does not show.
        if (isMobile && mobileHiddenScreens.has(saved)) return;
        if (screens.some((screen) => screen.key === saved)) {
          setActiveKey(saved as ScreenKey);
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setNavigationRestored(true);
      });
    return () => {
      cancelled = true;
    };
  }, [isMobile]);

  useEffect(() => {
    if (!navigationRestored) return;
    void setSetting(LAST_ACTIVE_SCREEN_SETTING, activeKey).catch(() => {});
  }, [activeKey, navigationRestored]);


  useEffect(() => {
    if (isMobile && mobileHiddenScreens.has(activeKey)) setActiveKey("flashcard");
  }, [activeKey, isMobile]);


  const rememberListeningSelection = useCallback(
    (practiceId: string | null, audioId: string | null) => {
      setListeningSelection((current) =>
        current.practiceId === practiceId && current.audioId === audioId
          ? current
          : { practiceId, audioId, positionMs: null }
      );
    },
    []
  );

  // Normal navigation clears one-shot cue positions; only sentence search and
  // deep links set them.
  const openScreen = useCallback((key: ScreenKey) => {
    setListeningSelection((current) =>
      current.positionMs == null ? current : { ...current, positionMs: null }
    );
    setVideoSelection(null);
    setActiveKey(key);
  }, []);

  const startListeningStudy = useCallback((practiceId: string, audioId: string) => {
    setListeningSelection({ practiceId, audioId, positionMs: null });
    setActiveKey("listening");
  }, []);

  // Opening search unmounts the current media screen. Drop the one-shot cue so
  // closing the search cannot replay the sentence position on remount.
  const openSentenceSearch = useCallback(() => {
    setListeningSelection((current) =>
      current.positionMs == null ? current : { ...current, positionMs: null }
    );
    setVideoSelection(null);
    setSentenceOpen(true);
  }, []);

  const handleImportedVideo = useCallback((video: { id: string }) => {
    setSentenceOpen(false);
    setListeningSelection((current) =>
      current.positionMs == null ? current : { ...current, positionMs: null }
    );
    setVideoSelection({ id: video.id, positionMs: 0 });
    setVideoRefreshToken((value) => value + 1);
    setActiveKey("video");
  }, []);

  const handlePendingVideo = useCallback(() => {
    setSentenceOpen(false);
    setVideoSelection(null);
    setVideoRefreshToken((value) => value + 1);
    setActiveKey("video");
  }, []);

  const importSheet = isMobile ? (
    <VideoImportSheet
      request={videoImport.request}
      onClose={videoImport.close}
      onImported={handleImportedVideo}
      onPendingSaved={handlePendingVideo}
      onClipboardUsed={videoImport.noteClipboardUsed}
    />
  ) : null;

  if (sentenceOpen) {
    return (
      <RootView style={styles.focusRoot}>
        <SentenceSearchScreen
          onClose={() => setSentenceOpen(false)}
          onOpenAudio={(practiceId, audioId, positionMs) => {
            setSentenceOpen(false);
            setVideoSelection(null);
            setListeningSelection({ practiceId, audioId, positionMs });
            setActiveKey("listening");
          }}
          onOpenVideo={(id, positionMs) => {
            setSentenceOpen(false);
            setListeningSelection((current) =>
              current.positionMs == null ? current : { ...current, positionMs: null }
            );
            setVideoSelection({ id, positionMs });
            setActiveKey("video");
          }}
        />
        {importSheet}
      </RootView>
    );
  }

  // Audio study is intentionally immersive: the global sidebar disappears
  // until the learner explicitly exits the session.
  if (activeKey === "listening") {
    return (
      <RootView style={styles.focusRoot}>
        <ListeningScreen
          key="listening-study"
          initialPracticeId={listeningSelection.practiceId}
          initialAudioId={listeningSelection.audioId}
          onSelectionChange={rememberListeningSelection}
          initialPositionMs={listeningSelection.positionMs}
          onOpenSentenceSearch={openSentenceSearch}
          onExitStudy={() => openScreen(isMobile ? "profile" : "audio-manager")}
          studySidebarStatus={pomodoro.running ? (
            <Text style={{ color: theme.textMuted, fontSize: 12, fontVariant: ['tabular-nums'] }}>
              {pomodoroStatus} · {formatPomodoroClock(pomodoro.remainingSec)}
            </Text>
          ) : null}
        />
        {importSheet}
      </RootView>
    );
  }

  let activeContent: ReactNode;
  switch (activeKey) {
    case "discover":
      activeContent = <DiscoverScreen onManageAudio={isMobile ? undefined : (practiceId, audioId) => {
        setListeningSelection({ practiceId, audioId, positionMs: null });
        setActiveKey("audio-manager");
      }} />;
      break;
    case "audio-manager":
      activeContent = (
        <AudioManagerScreen
          initialPracticeId={listeningSelection.practiceId}
          initialAudioId={listeningSelection.audioId}
          onSelectionChange={rememberListeningSelection}
          onStartStudy={startListeningStudy}
          onOpenBackup={() => openScreen("settings")}
        />
      );
      break;
    case "graph":
      activeContent = <GraphScreen />;
      break;
    case "stats":
      activeContent = <StatsScreen />;
      break;
    case "video":
      activeContent = (
        <VideoLearningScreen
          initialVideoId={videoSelection?.id ?? null}
          initialPositionMs={videoSelection?.positionMs ?? null}
          onOpenSentenceSearch={openSentenceSearch}
          onRequestImport={videoImport.openManual}
          refreshToken={videoRefreshToken}
        />
      );
      break;
    case "ocr":
      activeContent = <OcrScreen />;
      break;
    case "pdf":
      activeContent = <PdfScreen />;
      break;
    case "speaking":
      activeContent = <SpeakingScreen />;
      break;
    case "meditation":
      activeContent = <MeditationScreen />;
      break;
    case "settings":
      activeContent = <SettingsScreen />;
      break;
    case "profile":
      activeContent = (
        <ProfileScreen onOpen={openScreen} onOpenSentenceSearch={openSentenceSearch} />
      );
      break;
    default:
      activeContent = <HomeScreen />;
  }

  if (isMobile) {
    const mobileActiveTab: MobileTabKey = assistant.visible
      ? "assistant"
      : mobileProfileKeys.includes(activeKey) ? "profile" : activeKey;
    const clipboardHint = t("检测到剪贴板有链接", "Hay un enlace en el portapapeles");
    return (
      <RootView style={styles.mobileRoot}>
        <View style={styles.mobileContent}>{activeContent}</View>
        {videoImport.clipboardHint ? (
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              marginHorizontal: 16,
              marginBottom: 8,
              paddingHorizontal: 12,
              paddingVertical: 10,
              borderRadius: 12,
              borderWidth: 1,
              borderColor: theme.border,
              backgroundColor: theme.surface,
            }}
            accessibilityLabel={clipboardHint}
          >
            <Text style={{ flex: 1, color: theme.textSecondary, fontSize: 12 }}>
              {clipboardHint}
            </Text>
            <Pressable accessibilityRole="button" accessibilityLabel={t("粘贴剪贴板视频链接", "Pegar enlace de vídeo del portapapeles")} onPress={() => void videoImport.pasteClipboard()}>
              <Text style={{ color: theme.accent, fontWeight: "700", fontSize: 12 }}>{t("粘贴导入", "Pegar e importar")}</Text>
            </Pressable>
            <Pressable accessibilityRole="button" accessibilityLabel={t("忽略剪贴板提示", "Descartar aviso del portapapeles")} onPress={videoImport.dismissClipboard}>
              <Text style={{ color: theme.textMuted, fontSize: 12 }}>{t("忽略", "Descartar")}</Text>
            </Pressable>
          </View>
        ) : null}
        <View style={styles.mobileNavShell}>
          <View style={styles.mobileTimer}>
            {pomodoro.running ? (
              <View style={styles.mobileTimerRow}>
                <View style={styles.mobileTimerInfo}>
                  <Text style={styles.mobileTimerLabel}>{pomodoroStatus}</Text>
                  <Text style={styles.mobileTimerClock}>
                    {formatPomodoroClock(pomodoro.remainingSec)}
                  </Text>
                </View>
                <View style={styles.mobileTimerActions}>
                  <Pressable style={styles.mobileTimerActionBtn} onPress={pomodoro.togglePause}
                    accessibilityRole="button" accessibilityLabel={pomodoro.paused ? t("继续专注", "Reanudar concentración") : t("暂停专注", "Pausar concentración")}>
                    <Text style={styles.mobileTimerActionText}>{pomodoro.paused ? t("继续", "Continuar") : t("暂停", "Pausar")}</Text>
                  </Pressable>
                  <Pressable style={styles.mobileTimerActionBtn} onPress={pomodoro.reset}
                    accessibilityRole="button" accessibilityLabel={t("重置专注计时", "Reiniciar temporizador")}>
                    <Text style={styles.mobileTimerActionText}>{t("重置", "Reiniciar")}</Text>
                  </Pressable>
                </View>
              </View>
            ) : (
              <>
                <View style={styles.mobileTimerRow}>
                  <Pressable
                    accessibilityRole="button"
                    accessibilityLabel={`番茄钟，专注 ${pomodoro.focusMin} 分钟`}
                    accessibilityState={{ expanded: timerExpanded }}
                    onPress={() => setTimerExpanded((value) => !value)}
                    style={({ pressed }) => [styles.mobileTimerInfo, pressed && styles.pressedTab]}
                  >
                    <Text style={styles.mobileTimerLabel}>⏱ 专注 {pomodoro.focusMin} 分钟</Text>
                    <Text style={styles.mobileTimerChevron}>{timerExpanded ? "⌄" : "›"}</Text>
                  </Pressable>
                  <Pressable
                    accessibilityRole="button"
                    accessibilityLabel={t("开始专注", "Empezar a concentrarse")}
                    onPress={() => {
                      setTimerExpanded(false);
                      pomodoro.start();
                    }}
                    style={({ pressed }) => [styles.mobileTimerStart, pressed && styles.pressedTab]}
                  >
                    <Text style={styles.mobileTimerStartText}>{t("▶ 开始", "▶ Empezar")}</Text>
                  </Pressable>
                </View>
                {timerExpanded && (
                  <View style={styles.mobileTimerPresets}>
                    {[25, 45, 60].map((minutes) => (
                      <Pressable
                        key={minutes}
                        accessibilityRole="button"
                        accessibilityState={{ selected: pomodoro.focusMin === minutes }}
                        style={[styles.mobileTimerChip, pomodoro.focusMin === minutes && styles.mobileTimerChipActive]}
                        onPress={() => pomodoro.setFocusMin(minutes)}
                      >
                        <Text style={[styles.mobileTimerChipText, pomodoro.focusMin === minutes && styles.mobileTimerChipTextActive]}>
                          {minutes} 分
                        </Text>
                      </Pressable>
                    ))}
                  </View>
                )}
              </>
            )}
          </View>
          <View style={styles.mobileNav}>
            {mobileTabs.map((tab) => {
              const active = mobileActiveTab === tab.key;
              return (
                <Pressable
                  key={tab.key}
                  accessibilityRole="tab"
                  accessibilityLabel={uiLang === 'es' ? (tabLabelsEs[tab.key] ?? tab.label) : tab.accessibilityLabel}
                  accessibilityState={{ selected: active }}
                  onPress={() => {
                    if (tab.key === "assistant") assistant.launch();
                    else openScreen(tab.key);
                  }}
                  style={({ pressed }) => [styles.mobileTab, pressed && styles.pressedTab]}
                >
                  <Text style={[styles.mobileTabIcon, active && styles.mobileTabIconActive]}>
                    {tab.icon}
                  </Text>
                  <Text style={[styles.mobileTabText, active && styles.mobileTabTextActive]} numberOfLines={1}>
                    {uiLang === 'es' ? (tabLabelsEs[tab.key] ?? tab.label) : tab.label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
        </View>
        {importSheet}
      </RootView>
    );
  }

  const navigationItem = (key: ScreenKey, nested = false) => {
    const screen = screens.find(item => item.key === key)!;
    const active = activeKey === key;
    return <Pressable key={key} accessibilityRole="tab" accessibilityState={{ selected: active }}
      onPress={() => openScreen(key)}
      style={({ pressed }) => [styles.tab, nested && styles.nestedTab, active && styles.activeTab, pressed && styles.pressedTab]}>
      <View style={[styles.navMarker, active && styles.navMarkerActive]} />
      <Text style={[styles.tabText, active && styles.activeTabText]}>{uiLang === 'es' ? (screenLabelsEs[screen.key] ?? screen.label) : screen.label}</Text>
    </Pressable>;
  };

  return (
    <View style={styles.root}>
      <View style={styles.sidebar}>
        <ScrollView showsVerticalScrollIndicator={false} contentContainerStyle={styles.sidebarContent}>
        <View>
          <View style={styles.brandRow}>
            {/* eslint-disable-next-line @typescript-eslint/no-require-imports */}
            <Image source={require("./assets/clarora-mark.png")} style={styles.brandMark} />
            <View>
              <Text style={styles.brand}>Clarora</Text>
              <Text style={styles.brandDetail}>{t("给学习留一点空间", "Reserva tiempo para estudiar")}</Text>
            </View>
          </View>
          <Text style={styles.sectionLabel}>{t("开始学习", "Empezar a estudiar")}</Text>
          <View style={styles.navigation}>
            {primaryKeys.map(key => navigationItem(key))}
          </View>
          <View style={styles.groupList}>
            {navigationGroups.map(group => {
              const expanded = expandedGroup === group.key;
              const selected = group.screens.includes(activeKey);
              return <View key={group.key}>
                <Pressable accessibilityRole="button" accessibilityState={{ expanded }}
                  accessibilityLabel={`${uiLang === 'es' ? (groupLabelsEs[group.key] ?? group.label) : group.label}`}
                  onPress={() => setExpandedGroup(expanded ? null : group.key)}
                  style={({ pressed }) => [styles.groupHeading, pressed && styles.pressedTab]}>
                  <Text style={[styles.groupLabel, selected && styles.activeTabText]}>{uiLang === 'es' ? (groupLabelsEs[group.key] ?? group.label) : group.label}</Text>
                  <Text style={styles.groupChevron}>{expanded ? '⌄' : '›'}</Text>
                </Pressable>
                {expanded && <View style={styles.groupChildren}>{group.screens.map(key => navigationItem(key, true))}</View>}
                {!expanded && selected && <Text style={styles.collapsedLocation}>{(() => { const current = screens.find(screen => screen.key === activeKey); return current ? (uiLang === 'es' ? (screenLabelsEs[current.key] ?? current.label) : current.label) : ''; })()}</Text>}
              </View>;
            })}
          </View>
        </View>
        <View style={styles.sidebarFooter}>
          <View style={styles.sidebarPomodoro}>
            <Pressable accessibilityRole="button" accessibilityState={{ expanded: timerExpanded }}
              onPress={() => setTimerExpanded(value => !value)} style={styles.timerHeader}>
              <Text style={styles.groupLabel}>{t("专注计时", "Temporizador de concentración")}</Text>
              <Text style={styles.groupChevron}>{timerExpanded ? '⌄' : '›'}</Text>
            </Pressable>
            {pomodoro.running ? (
              <>
                <Text
                  style={[
                    styles.pomodoroStatusTitle,
                    pomodoro.phase === "break" && { color: theme.sidebarAccent },
                    pomodoro.paused && { color: theme.textMuted },
                  ]}
                >
                  {pomodoroStatus}
                </Text>
                <Text style={styles.pomodoroStatusClock}>{formatPomodoroClock(pomodoro.remainingSec)}</Text>
                <View style={styles.pomodoroTrack}>
                  <View style={[styles.pomodoroFill, { width: `${Math.min(100, (1 - pomodoro.remainingSec / pomodoro.totalSec) * 100)}%` }]} />
                </View>
                <View style={styles.pomodoroActions}>
                  <Pressable style={styles.pomodoroActionBtn} onPress={pomodoro.togglePause}>
                    <Text style={styles.pomodoroActionText}>{pomodoro.paused ? t("继续", "Continuar") : t("暂停", "Pausar")}</Text>
                  </Pressable>
                  {timerExpanded && <Pressable style={styles.pomodoroActionBtn} onPress={pomodoro.reset}>
                    <Text style={styles.pomodoroActionText}>{t("重置", "Reiniciar")}</Text>
                  </Pressable>}
                </View>
              </>
            ) : timerExpanded ? (
              <>
                <Text style={styles.pomodoroStatusTitle}>番茄钟 · 专注 {pomodoro.focusMin} 分钟</Text>
                <View style={styles.pomodoroPresetRow}>
                  {[25, 45, 60].map((minutes) => (
                    <Pressable
                      key={minutes}
                      style={[styles.pomodoroChip, pomodoro.focusMin === minutes && styles.pomodoroChipActive]}
                      onPress={() => pomodoro.setFocusMin(minutes)}
                    >
                      <Text
                        style={[
                          styles.pomodoroChipText,
                          pomodoro.focusMin === minutes && styles.pomodoroChipTextActive,
                        ]}
                      >
                        {minutes} 分
                      </Text>
                    </Pressable>
                  ))}
                </View>
                <View style={styles.pomodoroCustomRow}>
                  <TextInput
                    style={styles.pomodoroInput}
                    value={customFocusInput}
                    onChangeText={setCustomFocusInput}
                    placeholder={t("自定义", "Personalizado")}
                    placeholderTextColor={theme.textMuted}
                    keyboardType="number-pad"
                  />
                  <Text style={styles.pomodoroInputUnit}>{t("分钟", "minutos")}</Text>
                  <Pressable
                    style={styles.pomodoroStartBtn}
                    onPress={() => {
                      const minutes = Number.parseInt(customFocusInput, 10);
                      setCustomFocusInput("");
                      pomodoro.start(
                        Number.isFinite(minutes) && minutes > 0 ? Math.min(180, minutes) : undefined
                      );
                    }}
                  >
                    <Text style={styles.pomodoroStartText}>{t("开始专注", "Empezar a concentrarse")}</Text>
                  </Pressable>
                </View>
              </>
            ) : <Pressable accessibilityRole="button" onPress={() => pomodoro.start()} style={styles.quickTimer}>
              <Text style={styles.quickTimerText}>开始 {pomodoro.focusMin} 分钟</Text>
              <Text style={styles.quickTimerText}>▶</Text>
            </Pressable>}
          </View>
          {navigationItem('settings')}
        </View>
        </ScrollView>
      </View>
      <View style={styles.content}>
        {activeContent}
      </View>
    </View>
  );
}

function MobileSafeArea({ children }: { children: ReactNode }) {
  if (Platform.OS !== "android" && Platform.OS !== "ios") return <>{children}</>;
  return <SafeAreaProvider>{children}</SafeAreaProvider>;
}

export default function App() {
  return (
    <MobileSafeArea>
      <ThemeProvider>
        <PomodoroProvider>
          <AIChatProvider><Shell /></AIChatProvider>
        </PomodoroProvider>
      </ThemeProvider>
    </MobileSafeArea>
  );
}

function makeStyles(theme: Theme) {
  return StyleSheet.create({
    root: { flex: 1, flexDirection: "row", backgroundColor: theme.bg },
    focusRoot: { flex: 1, backgroundColor: theme.bg },
    mobileRoot: { flex: 1, backgroundColor: theme.bg },
    mobileContent: { flex: 1, minHeight: 0 },
    mobileNavShell: {
      borderTopWidth: 1,
      borderTopColor: theme.border,
      backgroundColor: theme.sidebar,
      paddingBottom: 8,
    },
    mobileTimer: {
      width: "100%",
      maxWidth: 640,
      alignSelf: "center",
      paddingTop: 6,
      paddingBottom: 2,
    },
    mobileTimerRow: {
      minHeight: 38,
      flexDirection: "row",
      alignItems: "center",
      gap: 10,
      paddingHorizontal: 14,
    },
    mobileTimerInfo: {
      flex: 1,
      minHeight: 34,
      flexDirection: "row",
      alignItems: "center",
      gap: 6,
    },
    mobileTimerLabel: { color: theme.accent, fontSize: 12, fontWeight: "700" },
    mobileTimerClock: {
      color: theme.sidebarText,
      fontSize: 16,
      fontWeight: "700",
      fontVariant: ["tabular-nums"],
    },
    mobileTimerChevron: { color: theme.sidebarTextMuted, fontSize: 16 },
    mobileTimerActions: { flexDirection: "row", gap: 6 },
    mobileTimerActionBtn: {
      minHeight: 34,
      justifyContent: "center",
      paddingHorizontal: 12,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: theme.border,
    },
    mobileTimerActionText: { color: theme.textSecondary, fontSize: 12, fontWeight: "600" },
    mobileTimerStart: {
      minHeight: 36,
      justifyContent: "center",
      paddingHorizontal: 16,
      borderRadius: 10,
      backgroundColor: theme.accent,
    },
    mobileTimerStartText: { color: "#fff", fontSize: 12, fontWeight: "700" },
    mobileTimerPresets: {
      flexDirection: "row",
      gap: 8,
      paddingHorizontal: 14,
      paddingTop: 4,
      paddingBottom: 2,
    },
    mobileTimerChip: {
      flex: 1,
      minHeight: 32,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 8,
      borderWidth: 1,
      borderColor: theme.border,
    },
    mobileTimerChipActive: { borderColor: theme.accent, backgroundColor: `${theme.accent}22` },
    mobileTimerChipText: { color: theme.textSecondary, fontSize: 12, fontWeight: "600" },
    mobileTimerChipTextActive: { color: theme.accent, fontWeight: "700" },
    mobileNav: {
      width: "100%",
      maxWidth: 640,
      alignSelf: "center",
      flexDirection: "row",
      alignItems: "stretch",
      gap: 4,
      paddingHorizontal: 8,
      paddingTop: 2,
    },
    mobileTab: {
      flex: 1,
      minHeight: 56,
      alignItems: "center",
      justifyContent: "center",
      gap: 2,
      borderRadius: 10,
      paddingHorizontal: 2,
    },
    mobileTabIcon: { color: theme.sidebarTextMuted, fontSize: 19, lineHeight: 21 },
    mobileTabIconActive: { color: theme.sidebarAccent },
    mobileTabText: { color: theme.sidebarTextMuted, fontSize: 11, fontWeight: "600" },
    mobileTabTextActive: { color: theme.sidebarAccent },
    sidebar: {
      width: 216,
      backgroundColor: theme.sidebar,
      borderRightWidth: 1,
      borderRightColor: theme.border,
    },
    content: { flex: 1, minWidth: 0 },
    brandRow: { flexDirection: "row", alignItems: "center", gap: 11, marginBottom: 32 },
    brandMark: { width: 34, height: 34 },
    brand: { color: theme.sidebarText, fontSize: 18, fontWeight: "700" },
    brandDetail: { color: theme.sidebarTextMuted, fontSize: 11, marginTop: 1 },
    sectionLabel: { color: theme.sidebarTextMuted, fontSize: 10, fontWeight: "700", marginLeft: 10, marginBottom: 10 },
    navigation: { gap: 4 },
    tab: { minHeight: 44, flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 12, borderRadius: 10 },
    activeTab: { backgroundColor: theme.sidebarActive },
    pressedTab: { opacity: 0.72 },
    navMarker: { width: 5, height: 5, borderRadius: 3, backgroundColor: theme.sidebarTextMuted, opacity: .5 },
    navMarkerActive: { backgroundColor: theme.sidebarAccent, opacity: 1, height: 16 },
    tabText: { color: theme.sidebarText, fontSize: 14, fontWeight: "600" },
    activeTabText: { color: theme.sidebarAccent },
    nestedTab: { minHeight: 38, paddingHorizontal: 10 },
    groupList: { borderTopWidth: 1, borderTopColor: theme.border, paddingTop: 14, marginTop: 22, gap: 4 },
    groupHeading: { minHeight: 42, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', paddingHorizontal: 12 },
    groupLabel: { color: theme.sidebarTextMuted, fontSize: 13, fontWeight: '600' },
    groupChevron: { color: theme.sidebarTextMuted, fontSize: 19 },
    groupChildren: { marginLeft: 12, paddingLeft: 6, borderLeftWidth: 1, borderLeftColor: theme.border, gap: 2, marginBottom: 10 },
    collapsedLocation: { color: theme.sidebarAccent, fontSize: 11, marginLeft: 12, marginBottom: 8 },
    timerHeader: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', minHeight: 36 },
    quickTimer: { flexDirection: 'row', justifyContent: 'space-between', alignItems: 'center', padding: 10, borderRadius: 8, backgroundColor: theme.sidebarActive },
    quickTimerText: { color: theme.sidebarAccent, fontSize: 12, fontWeight: '600' },
    sidebarFooter: { borderTopWidth: 1, borderTopColor: theme.border, paddingTop: 12, marginTop: 28 },
    sidebarContent: {
      flexGrow: 1,
      justifyContent: "space-between",
      paddingHorizontal: 14,
      paddingTop: 24,
      paddingBottom: 14,
    },
    sidebarPomodoro: { borderBottomWidth: 1, borderBottomColor: theme.border, paddingBottom: 14, marginBottom: 14 },
    pomodoroActions: { flexDirection: "row", gap: 8, marginTop: 8 },
    pomodoroActionBtn: {
      flex: 1,
      alignItems: "center",
      paddingVertical: 6,
      borderRadius: 6,
      borderWidth: 1,
      borderColor: theme.border,
    },
    pomodoroActionText: { color: theme.sidebarText, fontSize: 11 },
    pomodoroPresetRow: { flexDirection: "row", gap: 6, marginTop: 6 },
    pomodoroChip: {
      flex: 1,
      alignItems: "center",
      paddingVertical: 6,
      borderRadius: 6,
      borderWidth: 1,
      borderColor: theme.border,
    },
    pomodoroChipActive: { borderColor: theme.accent, backgroundColor: `${theme.accent}22` },
    pomodoroChipText: { color: theme.sidebarTextMuted, fontSize: 11 },
    pomodoroChipTextActive: { color: theme.sidebarAccent, fontWeight: "700" },
    pomodoroCustomRow: { flexDirection: "row", alignItems: "center", gap: 6, marginTop: 8 },
    pomodoroInput: {
      width: 64,
      borderWidth: 1,
      borderColor: theme.border,
      borderRadius: 6,
      paddingVertical: 5,
      paddingHorizontal: 8,
      color: theme.sidebarText,
      fontSize: 12,
    },
    pomodoroInputUnit: { color: theme.sidebarTextMuted, fontSize: 11 },
    pomodoroStartBtn: {
      flex: 1,
      alignItems: "center",
      paddingVertical: 6,
      borderRadius: 6,
      backgroundColor: theme.accent,
    },
    pomodoroStartText: { color: "#fff", fontSize: 11, fontWeight: "700" },
    pomodoroStatusTitle: { color: theme.accent, fontSize: 11, fontWeight: "700" },
    pomodoroStatusClock: { color: theme.sidebarText, fontSize: 19, fontWeight: "700", fontVariant: ["tabular-nums"] },
    pomodoroTrack: { height: 3, backgroundColor: theme.border, borderRadius: 2, overflow: "hidden", marginTop: 7 },
    pomodoroFill: { height: "100%", backgroundColor: theme.accent, borderRadius: 2 },
  });
}
