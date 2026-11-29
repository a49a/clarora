import type { TargetLang } from './language';

export type SubtitleTrack = { language: TargetLang; sourceLines: number };
export type SubtitleImport = 'english' | 'translation' | 'bilingual';

export type SubtitleCue = {
  id: string;
  start: number;
  end: number;
  text: string;
  track?: SubtitleTrack;
};

function toSeconds(timestamp: string): number | null {
  const normalized = timestamp.replace(",", ".").trim();
  const parts = normalized.split(":");
  if (parts.length === 2) parts.unshift('0');
  if (parts.length !== 3 || parts.some(part => !/^\d+(?:\.\d+)?$/.test(part))) return null;
  const [hours, minutes, seconds] = parts.map(Number);
  const value = hours * 3600 + minutes * 60 + seconds;
  return Number.isFinite(value) ? value : null;
}

export function parseSubtitleCues(content: string): SubtitleCue[] {
  const normalized = content.replace(/^\uFEFF/, "").replace(/\r+/g, "");

  // ── Format 1: [HH:MM:SS.mmm][HH:MM:SS.mmm]text (one cue per line) ──
  const bracketLineRe = /^\[([^\]]+)\]\[([^\]]+)\](.+)$/;
  const lines = normalized
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  const isBracketFormat = lines.length > 0 && bracketLineRe.test(lines[0]);

  if (isBracketFormat) {
    const cues: SubtitleCue[] = [];
    for (const line of lines) {
      const m = line.match(bracketLineRe);
      if (!m) continue;
      const start = toSeconds(m[1]);
      const end = toSeconds(m[2]);
      const text = m[3].trim();
      if (start === null || end === null || end <= start || !text) continue;
      cues.push({ id: `${start}-${end}-${cues.length}`, start, end, text });
    }
    return cues;
  }

  // ── Format 2: SRT / VTT (blocks separated by blank lines) ──
  const blocks = normalized
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .filter(Boolean);

  const cues: SubtitleCue[] = [];

  for (const block of blocks) {
    const bLines = block
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
    if (!bLines.length) continue;

    const timeLineIndex = bLines.findIndex((line) => line.includes("-->"));
    if (timeLineIndex === -1) continue;

    const [rawStart, rawEnd] = bLines[timeLineIndex]
      .split("-->")
      .map((part) => part.trim());
    const start = toSeconds(rawStart.split(/\s+/)[0]);
    const end = toSeconds(rawEnd.split(/\s+/)[0]);
    if (start === null || end === null || end <= start) continue;

    const text = bLines
      .slice(timeLineIndex + 1)
      .join("\n")
      .trim();
    if (!text) continue;

    const marker = rawEnd.match(/(?:^|\s)clarora:(zh|es):(\d+)(?=\s|$)/);
    const sourceLines = Number(marker?.[2]);
    const track = marker && sourceLines <= text.split("\n").length
      ? { language: marker[1] as TargetLang, sourceLines }
      : undefined;
    cues.push({ id: `${start}-${end}-${cues.length}`, start, end, text, track });
  }

  return cues;
}

const CJK_PATTERN = /[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\u{20000}-\u{323af}]/u;
const linesOf = (text: string) => text.split(/\r?\n/).map(line => line.trim()).filter(Boolean);

export function cueLanguages(cue: SubtitleCue | string): { english: string; translation: string } {
  const lines = linesOf(typeof cue === 'string' ? cue : cue.text);
  const track = typeof cue === 'string' ? undefined : cue.track;
  if (track) {
    return {
      english: lines.slice(0, track.sourceLines).join('\n'),
      translation: lines.slice(track.sourceLines).join('\n'),
    };
  }
  return {
    english: lines.filter(line => !CJK_PATTERN.test(line)).join('\n'),
    translation: lines.filter(line => CJK_PATTERN.test(line)).join('\n'),
  };
}

function translationLanguage(cue: SubtitleCue): TargetLang | undefined {
  if (cue.track) return cueLanguages(cue).translation ? cue.track.language : undefined;
  return CJK_PATTERN.test(cue.text) ? 'zh' : undefined;
}

export function subtitleTrackStatus(cues: SubtitleCue[], target: TargetLang) {
  return {
    hasSource: cues.some(cue => !!cueLanguages(cue).english),
    hasTranslation: cues.some(cue => translationLanguage(cue) === target),
  };
}

export type SubtitleLanguage = "bilingual" | "chinese" | "spanish" | "original";

export function classifySubtitleLanguage(cues: SubtitleCue[]): SubtitleLanguage {
  if (!cues.length) return "original";
  if (cues.some(cue => cue.track)) {
    const hasSource = cues.some(cue => cueLanguages(cue).english);
    const language = cues.map(translationLanguage).find(Boolean);
    if (!language) return "original";
    return hasSource ? "bilingual" : language === "es" ? "spanish" : "chinese";
  }
  // Legacy Chinese files have no marker. Require separate source and Chinese lines for bilingual.
  const bilingual = cues.filter(cue => {
    const parts = cueLanguages(cue);
    return parts.english && parts.translation;
  }).length;
  if (bilingual / cues.length >= 0.3) return "bilingual";
  const chinese = cues.filter(cue => CJK_PATTERN.test(cue.text)).length;
  return chinese / cues.length >= 0.6 ? "chinese" : "original";
}

export function subtitleWithParts(
  cue: Pick<SubtitleCue, 'id' | 'start' | 'end'>,
  english: string,
  translation: string,
  language?: TargetLang,
): SubtitleCue {
  const source = linesOf(english);
  const translated = linesOf(translation);
  return {
    ...cue,
    text: [...source, ...translated].join('\n'),
    track: language ? { language, sourceLines: source.length } : undefined,
  };
}

function bilingualParts(cue: SubtitleCue, language: TargetLang) {
  if (cue.track?.language === language) return cueLanguages(cue);
  const lines = linesOf(cue.text);
  const divider = lines.indexOf('---');
  if (divider >= 0) {
    return { english: lines.slice(0, divider).join('\n'), translation: lines.slice(divider + 1).join('\n') };
  }
  if (language === 'zh') return cueLanguages(cue.text);
  const [english = '', ...translation] = lines;
  return { english, translation: translation.join('\n') };
}

/** Replace one language by timestamp, or import a file explicitly containing both. */
export function mergeSubtitleLanguage(
  existing: SubtitleCue[],
  incoming: SubtitleCue[],
  language: 'en' | TargetLang,
  mode: 'translation' | 'bilingual' = 'translation',
): SubtitleCue[] {
  const target = language === 'en'
    ? existing.map(translationLanguage).find(lang => lang !== undefined)
    : language;
  const english: SubtitleCue[] = [];
  const translations: SubtitleCue[] = [];
  const collect = (cue: SubtitleCue, source: string, translation: string) => {
    if (!Number.isFinite(cue.start) || !Number.isFinite(cue.end) || cue.start < 0 || cue.end <= cue.start) return;
    if (source.trim()) english.push({ ...cue, text: source.trim() });
    if (translation.trim()) translations.push({ ...cue, text: translation.trim() });
  };
  for (const cue of incoming) {
    if (language === 'en') {
      collect(cue, cueLanguages(cue).english, '');
    } else if (mode === 'bilingual') {
      const parts = bilingualParts(cue, language);
      collect(cue, parts.english, parts.translation);
    } else {
      collect(cue, '', cue.text);
    }
  }
  const usable = language === 'en'
    ? english.some(cue => /\p{L}/u.test(cue.text))
    : translations.some(cue => language === 'zh'
      ? CJK_PATTERN.test(cue.text)
      : /\p{L}/u.test(cue.text) && !CJK_PATTERN.test(cue.text));
  if (!usable) throw new Error('文件中没有可用的所选语言字幕，请选择带时间轴的 SRT 或 VTT 文件。');
  for (const cue of existing) {
    const parts = cueLanguages(cue);
    if (language === 'en' && translationLanguage(cue) === target) collect(cue, '', parts.translation);
    if (language !== 'en' && mode === 'translation') collect(cue, parts.english, '');
  }

  const points = [...new Set([...english, ...translations].flatMap(cue => [cue.start, cue.end]))].sort((a, b) => a - b);
  const result: SubtitleCue[] = [];
  for (let i = 0; i < points.length - 1; i++) {
    const start = points[i], end = points[i + 1];
    const active = (cues: SubtitleCue[]) => [...new Set(cues.filter(cue => cue.start < end && cue.end > start).map(cue => cue.text))].join('\n');
    const source = active(english);
    const translation = active(translations);
    if (!source && !translation) continue;
    const cue = subtitleWithParts({ id: String(result.length + 1), start, end }, source, translation, target);
    const last = result[result.length - 1];
    if (last && last.end === start && last.text === cue.text && last.track?.sourceLines === cue.track?.sourceLines) {
      last.end = end;
    } else {
      result.push(cue);
    }
  }
  return result;
}

export function serializeSubtitleCues(cues: SubtitleCue[]): string {
  const time = (seconds: number) => {
    const ms = Math.round(seconds * 1000);
    return `${String(Math.floor(ms / 3600000)).padStart(2, '0')}:${String(Math.floor(ms / 60000) % 60).padStart(2, '0')}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')},${String(ms % 1000).padStart(3, '0')}`;
  };
  return cues.map((cue, i) => {
    const marker = cue.track ? ` clarora:${cue.track.language}:${cue.track.sourceLines}` : '';
    return `${i + 1}\n${time(cue.start)} --> ${time(cue.end)}${marker}\n${cue.text}\n`;
  }).join('\n');
}
