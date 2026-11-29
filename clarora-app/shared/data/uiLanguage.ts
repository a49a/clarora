import { useEffect, useSyncExternalStore } from 'react';
import { getSetting, setSetting } from './database';

export type UiLang = 'zh' | 'es';
export const UI_LANG_SETTING = 'ui_language';

let current: UiLang = 'zh';
let initialized: Promise<void> | undefined;
let writes: Promise<void> = Promise.resolve();
let revision = 0;
const listeners = new Set<() => void>();

const normalize = (value: string | null | undefined): UiLang => {
  const code = value?.trim().toLowerCase();
  return code === 'es' || code === 'es-es' ? 'es' : 'zh';
};

function publish(lang: UiLang) {
  if (lang === current) return;
  current = lang;
  listeners.forEach(listener => listener());
}

function initUiLanguage() {
  if (!initialized) {
    const version = revision;
    initialized = getSetting(UI_LANG_SETTING).then(value => {
      if (version === revision) publish(normalize(value));
    }).catch(() => { initialized = undefined; });
  }
}

export function setUiLanguage(lang: UiLang): Promise<void> {
  const save = writes.then(async () => {
    await setSetting(UI_LANG_SETTING, lang);
    revision++;
    publish(lang);
  });
  writes = save.catch(() => {});
  return save;
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
const snapshot = () => current;

export function useUiLang(): UiLang {
  const lang = useSyncExternalStore(subscribe, snapshot, snapshot);
  useEffect(initUiLanguage, []);
  return lang;
}

export function uiText(zh: string, es: string): string {
  return current === 'es' ? es : zh;
}
