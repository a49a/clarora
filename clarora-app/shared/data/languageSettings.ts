import { getSetting, setSetting } from "./database";
import { TRANSLATION_LANG_SETTING, normalizeTargetLang, type TargetLang } from "./language";

export async function getTranslationTargetLang(): Promise<TargetLang> {
  try {
    return normalizeTargetLang(await getSetting(TRANSLATION_LANG_SETTING));
  } catch {
    return "zh";
  }
}

export async function setTranslationTargetLang(lang: TargetLang): Promise<void> {
  await setSetting(TRANSLATION_LANG_SETTING, lang);
}
