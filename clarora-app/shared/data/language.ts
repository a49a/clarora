export type TargetLang = "zh" | "es";
export const TRANSLATION_LANG_SETTING = "translation_target_lang";

export function normalizeTargetLang(value: string | null | undefined): TargetLang {
  return value === "es" ? "es" : "zh";
}

export function targetLabel(lang: TargetLang): string {
  return lang === "es" ? "Español" : "中文 (简体)";
}

export function translationPrompt(lang: TargetLang): string {
  return lang === "es"
    ? "Translate each English subtitle into natural Spanish (Español). Keep the meaning and tone. Return ONLY a JSON array of strings of the same length and order. Do not output Chinese or explanations."
    : "将每项英文字幕翻译成简体中文。只返回等长、同顺序的 JSON 字符串数组，不要输出中文以外的语言或解释。";
}

const CJK = /[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af]/;

export function sourceText(text: string, lang: TargetLang): string {
  const lines = text.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  if (!lines.length) return "";
  if (lang === "es") {
    // en+zh source: drop Chinese lines. en+es source: first line is English.
    if (CJK.test(text)) {
      const english = lines.filter(line => !CJK.test(line));
      return (english.length ? english : lines).join(" ");
    }
    return (lines.length >= 2 ? lines[0] : lines.join(" ")).trim();
  }
  return lines.filter(line => !CJK.test(line)).join(" ") || lines.join(" ");
}

export function validateTranslation(original: string, translated: string, lang: TargetLang): void {
  const text = translated.trim();
  if (!text) throw new Error("模型没有返回有效译文");
  if (text.length > original.length * 4 + 200) throw new Error("模型返回的译文异常过长");
  if (lang === "es") {
    if (!/[A-Za-zÁÉÍÓÚÜÑáéíóúüñ]/.test(text)) throw new Error("模型没有返回有效译文");
    if (CJK.test(text)) throw new Error("模型返回了中文，请确认西班牙语翻译设置");
  } else if (!CJK.test(text)) {
    throw new Error("模型没有返回有效中文译文");
  }
}
