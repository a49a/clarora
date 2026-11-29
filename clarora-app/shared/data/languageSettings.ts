import { useEffect, useState } from "react";
import { getSetting, setSetting } from "./database";
import { TRANSLATION_LANG_SETTING, normalizeTargetLang, type TargetLang } from "./language";

export async function getTranslationTargetLang(): Promise<TargetLang> {
  try {
    return normalizeTargetLang(await getSetting(TRANSLATION_LANG_SETTING));
  } catch {
    return "zh";
  }
}

const listeners = new Set<(lang: TargetLang) => void>();

export function useTranslationTargetLang(): TargetLang {
  const [lang, setLang] = useState<TargetLang>("zh");
  useEffect(() => {
    let active = true;
    let changed = false;
    const update = (value: TargetLang) => {
      changed = true;
      setLang(value);
    };
    listeners.add(update);
    void getTranslationTargetLang().then(value => {
      if (active && !changed) setLang(value);
    });
    return () => {
      active = false;
      listeners.delete(update);
    };
  }, []);
  return lang;
}

export async function setTranslationTargetLang(lang: TargetLang): Promise<void> {
  await setSetting(TRANSLATION_LANG_SETTING, lang);
  listeners.forEach(listener => listener(lang));
}
