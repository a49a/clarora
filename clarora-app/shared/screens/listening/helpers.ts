import { processColor } from "react-native";
import { type TargetLang } from "../../data/language";

export type WordToken = { text: string; isWord: boolean; offset: number };
export type KeyPoint = { phrase: string; note: string };
export type KeyMark = { start: number; length: number };

// AI 标重点：让模型只返回 JSON，客户端把短语匹配回转写文本的字符区间。
export const KEY_MARK_COLOR = "#b8860b";
export const KEY_POINTS_PROMPTS: Record<TargetLang, string> = {
  zh:
    "请从这段文本中挑出学习重点（核心词汇、关键短语、重要表达），只返回严格的 JSON，格式：" +
    '{"points":[{"phrase":"原文中连续出现的原词或原短语","note":"一句话中文说明（含义或为什么重要）"}]}。' +
    "要求：phrase 必须逐字符出现在原文中（大小写可以不同），每条不超过 6 个单词；最多 10 条，按重要性排序；不要返回 JSON 以外的任何文字。",
  es:
    "Selecciona el vocabulario, las frases y las expresiones más útiles para estudiar este texto. Devuelve solo JSON con esta estructura: " +
    '{"points":[{"phrase":"palabra o frase contigua del original","note":"una frase en español que explique el significado o por qué es importante"}]}. ' +
    "Copia cada phrase literalmente del original, salvo diferencias de mayúsculas y minúsculas. Incluye hasta 10 elementos por orden de importancia, con un máximo de 6 palabras por phrase. No incluyas texto fuera del JSON.",
};

export function toNativeColor(color: string): number | null {
  const processed = processColor(color);
  return typeof processed === "number" ? processed : null;
}

export function parseKeyPoints(answer: string): KeyPoint[] {
  const start = answer.indexOf("{");
  const end = answer.lastIndexOf("}");
  if (start === -1 || end <= start) return [];
  try {
    const parsed = JSON.parse(answer.slice(start, end + 1));
    const points = Array.isArray(parsed?.points) ? parsed.points : [];
    const result: KeyPoint[] = [];
    for (const item of points) {
      const phrase = typeof item?.phrase === "string" ? item.phrase.trim() : "";
      const note = typeof item?.note === "string" ? item.note.trim() : "";
      if (phrase) result.push({ phrase, note });
      if (result.length >= 16) break;
    }
    return result;
  } catch {
    return [];
  }
}

/** Locate each phrase in the transcript (case-insensitive), dropping overlaps. */
export function matchKeyPoints(
  text: string,
  points: KeyPoint[]
): { marks: KeyMark[]; matched: KeyPoint[] } {
  const lowerText = text.toLowerCase();
  const candidates = points
    .map((point) => {
      const start = lowerText.indexOf(point.phrase.toLowerCase());
      return { point, start, length: point.phrase.length };
    })
    .filter((candidate) => candidate.start >= 0)
    .sort((a, b) => a.start - b.start);
  const marks: KeyMark[] = [];
  const matched: KeyPoint[] = [];
  let cursor = 0;
  for (const candidate of candidates) {
    if (candidate.start < cursor) continue;
    marks.push({ start: candidate.start, length: candidate.length });
    matched.push(candidate.point);
    cursor = candidate.start + candidate.length;
  }
  return { marks, matched };
}

export function formatTime(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = Math.floor(seconds % 60);
  return `${m}:${s.toString().padStart(2, "0")}`;
}

/** Split text into word/whitespace tokens with character offsets. */
export function tokenizeWords(text: string): WordToken[] {
  const tokens: WordToken[] = [];
  let cursor = 0;
  const wordPattern = /\S+/g;
  let match: RegExpExecArray | null;
  while ((match = wordPattern.exec(text)) !== null) {
    if (match.index > cursor) {
      tokens.push({ text: text.slice(cursor, match.index), isWord: false, offset: cursor });
    }
    tokens.push({ text: match[0], isWord: true, offset: match.index });
    cursor = match.index + match[0].length;
  }
  if (cursor < text.length) {
    tokens.push({ text: text.slice(cursor), isWord: false, offset: cursor });
  }
  return tokens;
}
