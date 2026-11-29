import { useUiLang } from '../data/uiLanguage';
import { Pressable, ScrollView, StatusBar, StyleSheet, Text, View } from "react-native";
import { learningDesign } from "../ui/learningDesign";
import { useAppTheme } from "../ui/ThemeContext";

type ProfileDestination = "video" | "audio-manager" | "stats" | "ocr" | "meditation" | "settings";

type ProfileScreenProps = {
  onOpen: (key: ProfileDestination) => void;
  onOpenSentenceSearch: () => void;
};

type ProfileRow = {
  key: ProfileDestination | "sentences";
  title: [string, string];
  detail: [string, string];
};

const LEARNING_ROWS: ProfileRow[] = [
  {
    key: "video",
    title: ["视频学习", "Estudio con vídeo"],
    detail: ["逐句精听视频，管理视频分组与字幕。", "Estudia vídeos frase a frase. Gestiona grupos y subtítulos."],
  },
  {
    key: "audio-manager",
    title: ["音频管理", "Gestionar audio"],
    detail: ["整理练习组、添加音频，或释放本机空间。", "Organiza grupos, añade audios y libera espacio local."],
  },
  {
    key: "stats",
    title: ["学习统计", "Estadísticas"],
    detail: ["复习热力图、听力时长、跟读趋势与番茄钟。", "Consulta repasos, tiempo de escucha, práctica oral y concentración."],
  },
  {
    key: "sentences",
    title: ["句型搜索", "Buscar frases"],
    detail: ["搜本机音频和视频字幕，跳到对应句子。", "Busca en subtítulos locales y reproduce la frase."],
  },
];

const TOOL_ROWS: ProfileRow[] = [
  {
    key: "ocr",
    title: ["拍照识字", "Texto desde imagen"],
    detail: ["拍照或选图，提取文字并保存记录。", "Extrae y guarda texto a partir de una foto o una imagen."],
  },
  {
    key: "meditation",
    title: ["冥想放松", "Meditación"],
    detail: ["自定义冥想时长与背景音乐。", "Elige la duración y la música de fondo."],
  },
];

export default function ProfileScreen({ onOpen, onOpenSentenceSearch }: ProfileScreenProps) {
  const { theme, scheme } = useAppTheme();
  const styles = makeStyles(theme);
  const locale = useUiLang() === "es" ? 1 : 0;
  const t = (zh: string, es: string) => locale ? es : zh;

  const open = (key: ProfileDestination | "sentences") => {
    if (key === "sentences") onOpenSentenceSearch();
    else onOpen(key);
  };

  const renderRow = (row: ProfileRow) => (
    <Pressable
      key={row.key}
      accessibilityRole="button"
      accessibilityLabel={row.title[locale]}
      onPress={() => open(row.key)}
      style={({ pressed }) => [styles.row, pressed && styles.pressed]}
    >
      <View style={styles.rowText}>
        <Text style={styles.rowTitle}>{row.title[locale]}</Text>
        <Text style={styles.rowDetail}>{row.detail[locale]}</Text>
      </View>
      <Text style={styles.chevron}>›</Text>
    </Pressable>
  );

  return (
    <View style={styles.safeArea}>
      <StatusBar barStyle={scheme === "dark" ? "light-content" : "dark-content"} />
      <ScrollView
        style={styles.container}
        contentContainerStyle={styles.content}
        showsVerticalScrollIndicator={false}
      >
        <View style={styles.header}>
          <Text style={styles.eyebrow}>PROFILE</Text>
          <Text style={styles.title}>{t("我的", "Mi espacio")}</Text>
          <Text style={styles.subtitle}>{t("学习数据、跨材料查找、工具与应用设置。", "Consulta el progreso, busca frases y abre herramientas y ajustes.")}</Text>
        </View>

        <View style={styles.panel}>
          <Text style={styles.sectionLabel}>{t("学习", "Estudio")}</Text>
          {LEARNING_ROWS.map(renderRow)}
        </View>

        <View style={styles.panel}>
          <Text style={styles.sectionLabel}>{t("工具", "Herramientas")}</Text>
          {TOOL_ROWS.map(renderRow)}
        </View>

        <View style={styles.panel}>
          <Text style={styles.sectionLabel}>{t("应用", "Aplicación")}</Text>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={t("设置", "Ajustes")}
            onPress={() => onOpen("settings")}
            style={({ pressed }) => [styles.row, styles.lastRow, pressed && styles.pressed]}
          >
            <View style={styles.rowText}>
              <Text style={styles.rowTitle}>{t("设置", "Ajustes")}</Text>
              <Text style={styles.rowDetail}>{t("模型、同步与备份、外观。", "Modelos, sincronización, copias y apariencia.")}</Text>
            </View>
            <Text style={styles.chevron}>›</Text>
          </Pressable>
        </View>
      </ScrollView>
    </View>
  );
}

function makeStyles(theme: ReturnType<typeof useAppTheme>["theme"]) {
  const ui = learningDesign(theme);
  return StyleSheet.create({
    safeArea: { flex: 1, backgroundColor: theme.bg },
    container: { flex: 1 },
    content: { gap: 12, ...ui.page },
    header: { ...ui.header, marginBottom: 0 },
    eyebrow: { color: theme.textMuted, fontSize: 11, fontWeight: "700", letterSpacing: 1.2 },
    title: { ...ui.title, marginTop: 2 },
    subtitle: { ...ui.subtitle },
    panel: { ...ui.panel, paddingVertical: 6 },
    sectionLabel: {
      color: theme.textMuted,
      fontSize: 11,
      fontWeight: "700",
      letterSpacing: 0.4,
      paddingHorizontal: 14,
      paddingTop: 10,
      paddingBottom: 4,
    },
    row: {
      minHeight: 62,
      flexDirection: "row",
      alignItems: "center",
      gap: 12,
      paddingHorizontal: 14,
      paddingVertical: 10,
      borderRadius: 14,
    },
    lastRow: { marginBottom: 2 },
    rowText: { flex: 1, gap: 2 },
    rowTitle: { color: theme.text, fontSize: 15, fontWeight: "600" },
    rowDetail: { color: theme.textMuted, fontSize: 12, lineHeight: 17 },
    chevron: { color: theme.textMuted, fontSize: 22 },
    pressed: { opacity: 0.68 },
  });
}
