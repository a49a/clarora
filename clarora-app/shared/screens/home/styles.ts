import { Dimensions, Platform, StyleSheet } from "react-native";
import { learningDesign } from "../../ui/learningDesign";
import { useAppTheme } from "../../ui/ThemeContext";

export function makeStyles(theme: ReturnType<typeof useAppTheme>["theme"]) {
  const { width } = Dimensions.get("window");

  const ui = learningDesign(theme);
  return StyleSheet.create({
    safeArea: {
      flex: 1,
      backgroundColor: theme.bg,
    },
    container: {
      flex: 1,
      ...ui.page,
    },

    // Header
    header: {
      alignItems: "flex-start",
      ...ui.header,
    },
    kindRow: {
      flexDirection: "row",
      flexWrap: "wrap",
      gap: 8,
      marginBottom: 10,
    },
    kindBtn: {
      paddingHorizontal: 12,
      alignItems: "center",
      paddingVertical: 9,
      borderWidth: 1,
      borderColor: theme.border,
      backgroundColor: theme.surface,
      ...ui.button,
    },
    kindBtnActive: {
      backgroundColor: theme.accent,
      borderColor: theme.accent,
    },
    kindBtnText: { color: theme.text, fontSize: 13 },
    kindBtnTextActive: { color: "#fff", fontWeight: "700" },
    // 计划复习：模式切换 + 到期信息 + 评分按钮
    modeSpacer: { flex: 1 },
    modeBtn: {
      alignItems: "center",
      paddingVertical: 9,
      paddingHorizontal: 14,
      borderWidth: 1,
      borderColor: theme.border,
      backgroundColor: theme.surface,
      ...ui.button,
    },
    modeBtnActive: { backgroundColor: theme.text, borderColor: theme.text },
    modeBtnText: { color: theme.textSecondary, fontSize: 12 },
    modeBtnTextActive: { color: theme.bg, fontWeight: "700" },
    dueInfoText: { color: theme.textMuted, fontSize: 12, marginBottom: 8 },
    gradeRow: {
      flexDirection: "row",
      gap: 10,
      marginTop: 10,
    },
    gradeBtn: {
      flex: 1,
      alignItems: "center",
      paddingVertical: 10,
      ...ui.button,
    },
    gradeAgain: { backgroundColor: theme.danger },
    gradeHard: { backgroundColor: theme.textSecondary },
    gradeGood: { backgroundColor: theme.accent },
    gradeBtnText: { color: "#fff", fontSize: 14, fontWeight: "700" },
    eyebrow: {
      color: theme.accent,
      fontSize: 11,
      fontWeight: "700",
      marginBottom: 7,
      ...ui.eyebrow,
    },
    title: {
      ...ui.title,
    },
    subtitle: {
      ...ui.subtitle,
    },

    // Toolbar
    toolbar: {
      flexDirection: "row",
      flexWrap: "wrap",
      justifyContent: "flex-start",
      gap: 8,
      marginBottom: 32,
    },

    // Buttons
    btn: {
      flexDirection: "row",
      alignItems: "center",
      gap: 6,
      paddingVertical: 10,
      paddingHorizontal: 15,
      ...ui.button,
    },
    btnPressed: {
      opacity: 0.7,
      transform: [{ scale: 0.97 }],
    },
    btnDisabled: {
      opacity: 0.4,
    },
    btnPrimary: {
      backgroundColor: theme.accent,
    },
    btnPrimaryPressed: {
      backgroundColor: theme.accentHover,
    },
    btnPrimaryText: {
      color: "#fff",
      fontSize: 14,
      fontWeight: "600",
    },
    btnSecondary: {
      backgroundColor: theme.surface,
      borderWidth: 1,
      borderColor: theme.border,
    },
    btnSecondaryText: {
      color: theme.text,
      fontSize: 14,
      fontWeight: "500",
    },
    btnGhost: {
      backgroundColor: "transparent",
      paddingHorizontal: 15,
    },
    btnGhostPressed: {
      backgroundColor: `${theme.accent}14`,
    },
    btnGhostText: {
      fontSize: 14,
      fontWeight: "500",
    },

    // Error
    errorBanner: {
      backgroundColor: `${theme.danger}14`,
      borderRadius: 6,
      paddingVertical: 10,
      paddingHorizontal: 16,
      marginBottom: 16,
    },
    errorText: {
      color: theme.danger,
      fontSize: 13,
      textAlign: "center",
    },

    // Empty state
    emptyState: {
      flex: 1,
      justifyContent: "center",
      alignItems: "flex-start",
      paddingVertical: 80,
      paddingHorizontal: 44,
      backgroundColor: theme.surface,
      borderWidth: 1,
      borderColor: theme.border,
      borderRadius: 8,
    },
    emptyIndex: { fontSize: 13, fontWeight: "700", color: theme.accent, marginBottom: 12 },
    emptyText: {
      fontSize: 15,
      color: theme.textSecondary,
      textAlign: "left",
      lineHeight: 22,
    },

    // Card
    cardArea: {
      flex: 1,
      width: "100%",
      alignItems: "center",
      position: "relative",
    },
    cardFontSizeControls: {
      position: "absolute",
      zIndex: 2,
      top: 8,
      right: 0,
      flexDirection: "row",
      alignItems: "center",
      gap: 6,
      paddingVertical: 4,
      paddingHorizontal: 7,
      borderRadius: 7,
      borderWidth: 1,
      borderColor: theme.border,
      backgroundColor: theme.surface,
    },
    cardFontSizeLabel: { color: theme.textSecondary, fontSize: 11, marginRight: 2 },
    cardFontSizeBtn: {
      minWidth: 25,
      alignItems: "center",
      paddingVertical: 2,
      borderRadius: 4,
      backgroundColor: theme.bg,
    },
    cardFontSizeBtnText: { color: theme.textSecondary, fontSize: 12, fontWeight: "700" },
    cardFontSizeValue: {
      minWidth: 17,
      color: theme.textSecondary,
      fontSize: 11,
      fontVariant: ["tabular-nums"],
      textAlign: "center",
    },
    card: {
      width: "100%",
      maxWidth: "100%",
      height: "100%",
      paddingVertical: 28,
      paddingHorizontal: Platform.OS === 'android' ? 20 : 32,
      alignItems: "center",
      justifyContent: "center",
      ...theme.cardShadow,
      ...ui.card,
    },
    // Pressable must own the card's dimensions. Otherwise a long child can
    // make the pressable grow even though the card itself has a fixed height.
    // Use the available parent width instead of the word's intrinsic width,
    // while keeping a comfortable minimum width on normal desktop windows.
    cardPressable: {
      width: "100%",
      maxWidth: 840,
      minWidth: Math.min(420, Math.max(0, width - 104)),
      flex: 1,
      minHeight: 180,
      maxHeight: 560,
    },
    cardMeaning: { justifyContent: "flex-start" },
    cardPressed: { opacity: 0.88 },
    // The native scroll view clips its content on macOS, unlike a translated View.
    // The hint remains outside this view, so it is always visible.
    meaningScrollContainer: {
      flex: 1,
      minHeight: 0,
      alignSelf: "stretch",
      position: "relative",
    },
    meaningScroll: { width: "100%", height: "100%" },
    meaningContent: { paddingBottom: 10, alignItems: "stretch" },
    meaningTextWrap: { alignSelf: "stretch", width: "100%" },
    clipScroll: { flex: 1, alignSelf: "stretch" },
    videoClipWrap: {
      borderRadius: 8,
      overflow: "hidden",
      backgroundColor: "#000",
      height: 240,
    },
    videoClipPlayer: { flex: 1, width: "100%" },
    clipScrollContent: {
      flexGrow: 1,
      justifyContent: "center",
      paddingVertical: 8,
    },
    wordFace: {
      fontSize: 46,
      fontWeight: "700",
      color: theme.text,
      textAlign: "center",
    },
    aiCardTag: {
      alignSelf: "center",
      color: theme.accent,
      fontSize: 11,
      fontWeight: "800",
      letterSpacing: 1,
      marginBottom: 10,
    },
    aiCardQuestion: {
      color: theme.text,
      fontWeight: "700",
      textAlign: "center",
      alignSelf: "stretch",
    },
    aiCardContext: {
      color: theme.textSecondary,
      textAlign: "center",
      alignSelf: "stretch",
      marginTop: 14,
    },
    aiCardFlipHint: {
      color: theme.textSecondary,
      fontSize: 12,
      textAlign: "center",
      marginTop: 18,
    },
    clipWordsWrap: {
      flexDirection: "row",
      flexWrap: "wrap",
      justifyContent: "center",
      alignItems: "center",
      alignSelf: "stretch",
      rowGap: 4,
    },
    clipWord: {
      color: theme.text,
      fontSize: 22,
      lineHeight: 32,
      fontWeight: "500",
      paddingHorizontal: 1,
    },
    clipWordGap: {
      color: theme.text,
      fontSize: 22,
    },
    clipWordPressed: {
      backgroundColor: `${theme.accent}33`,
      borderRadius: 4,
    },
    clipRecallPrompt: {
      color: theme.text,
      fontSize: 18,
      fontWeight: "600",
      textAlign: "center",
      marginBottom: 12,
    },
    clipTrack: {
      alignSelf: "stretch",
      height: 26,
      marginHorizontal: 8,
      marginTop: 14,
      borderRadius: 6,
      backgroundColor: theme.bg,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: theme.border,
    },
    clipRange: {
      position: "absolute",
      top: 0,
      bottom: 0,
      left: 0,
      backgroundColor: `${theme.accent}33`,
    },
    clipPlayhead: {
      position: "absolute",
      top: 2,
      bottom: 2,
      width: 2,
      backgroundColor: theme.accent,
    },
    clipActionsRow: {
      flexDirection: "row",
      justifyContent: "center",
      gap: 12,
      marginTop: 10,
    },
    clipActionBtn: {
      paddingVertical: 6,
      paddingHorizontal: 14,
      borderRadius: 100,
      borderWidth: 1,
      borderColor: theme.border,
    },
    clipActionBtnActive: {
      borderColor: theme.accent,
      backgroundColor: `${theme.accent}22`,
    },
    clipRevealBtn: {
      alignSelf: "center",
      marginTop: 18,
      borderColor: theme.accent,
    },
    clipActionText: {
      color: theme.textSecondary,
      fontSize: 13,
    },
    clipActionTextActive: {
      color: theme.accent,
      fontWeight: "700",
    },
    clipZhText: {
      alignSelf: "center",
      marginTop: 12,
      fontSize: 17,
      lineHeight: 25,
      color: theme.textSecondary,
      textAlign: "center",
      paddingHorizontal: 8,
    },
    clipRateRow: {
      flexDirection: "row",
      justifyContent: "center",
      gap: 8,
      marginTop: 12,
    },
    clipRateBtn: {
      paddingVertical: 5,
      paddingHorizontal: 12,
      borderRadius: 100,
      borderWidth: 1,
      borderColor: theme.border,
    },
    clipRateBtnActive: {
      borderColor: theme.accent,
      backgroundColor: `${theme.accent}22`,
    },
    clipRateText: { color: theme.textSecondary, fontSize: 13 },
    clipRateTextActive: { color: theme.accent, fontWeight: "700" },
    meaningFace: {
      fontSize: 24,
      fontWeight: "400",
      lineHeight: 35,
      color: theme.text,
      textAlign: "center",
    },
    cardHint: {
      fontSize: 12,
      color: theme.textSecondary,
      marginTop: 26,
      opacity: 0.7,
    },

    // Card footer
    cardFooter: {
      flexDirection: "row",
      alignItems: "center",
      width: 680,
      maxWidth: "100%",
      marginTop: 18,
    },
    progressText: {
      fontSize: 13,
      color: theme.textSecondary,
      fontVariant: ["tabular-nums"],
    },
    progressTrack: {
      flex: 1,
      height: 4,
      backgroundColor: theme.border,
      borderRadius: 2,
      marginHorizontal: 16,
      overflow: "hidden",
    },
    progressFill: {
      height: "100%",
      backgroundColor: theme.accent,
      borderRadius: 2,
    },

    // Nav buttons
    navButtons: {
      flexDirection: "row",
      gap: 10,
      width: 680,
      maxWidth: "100%",
      marginTop: 18,
    },
    navBtn: {
      flex: 1,
      justifyContent: "center",
      alignItems: "center",
    },
    deleteBtn: {
      flex: 0.7,
      borderColor: theme.danger,
    },
    deleteBtnText: {
      color: theme.danger,
    },

    // Toast
    toast: {
      position: "absolute",
      bottom: 24,
      alignSelf: "center",
      backgroundColor: theme.toastBg,
      paddingVertical: 10,
      paddingHorizontal: 22,
      borderRadius: 6,
      shadowColor: "#000",
      shadowOffset: { width: 0, height: 4 },
      shadowOpacity: 0.18,
      shadowRadius: 16,
      elevation: 8,
    },
    toastText: {
      color: theme.toastText,
      fontSize: 14,
      fontWeight: "500",
    },
  });
}
