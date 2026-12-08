import { FileSystem } from "../services/platform";

/**
 * Parse a text file into word-meaning pairs.
 * Supports tab, comma, Chinese comma, " - ", " : ", "：" as separators.
 */
export function parseWordLines(
  text: string
): Array<{ word: string; meaning: string }> {
  const separators = ["\t", ",", "，", " - ", " : ", "："];
  const results: Array<{ word: string; meaning: string }> = [];

  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;

    for (const sep of separators) {
      const idx = trimmed.indexOf(sep);
      if (idx > 0) {
        const word = trimmed.slice(0, idx).trim();
        const meaning = trimmed.slice(idx + sep.length).trim();
        if (word && meaning) {
          results.push({ word, meaning });
          break;
        }
      }
    }
  }

  return results;
}

/**
 * Read a text file from URI and parse words.
 */
export async function importFromTextFile(
  fileUri: string
): Promise<Array<{ word: string; meaning: string }>> {
  const content = await FileSystem.readAsStringAsync(fileUri);
  return parseWordLines(content);
}
