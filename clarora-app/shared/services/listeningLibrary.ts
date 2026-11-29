import {
  addAudioToPractice,
  deleteListeningAudio,
  deleteListeningPractice,
  type ListeningAudio,
} from '../data/database';
import { parseSubtitleCues, serializeSubtitleCues, type SubtitleCue } from '../data/subtitles';
import { FileSystem, mergeAudios, nativePath } from './platform';
import { withLibraryOperation } from './libraryOperation';

async function managedRoots(): Promise<string[]> {
  const roots = [nativePath(await FileSystem.getDocumentDirectoryAsync())].filter(root => root.length > 1);
  try {
    const cache = nativePath(await FileSystem.getCacheDirectoryAsync());
    if (cache.length > 1 && !roots.includes(cache)) roots.push(cache);
  } catch {
    // Older bridges may not expose a cache directory; documents still works.
  }
  return roots;
}

function isManaged(uri: string, roots: string[]): boolean {
  const path = nativePath(uri);
  return roots.some(root => path === root || path.startsWith(root));
}

async function cleanupFiles(uris: string[]) {
  if (uris.length === 0) return;
  try {
    const roots = await managedRoots();
    for (const uri of uris) {
      if (uri && isManaged(uri, roots)) {
        try {
          await FileSystem.deleteAsync(uri);
        } catch {
          // file already gone — ignore
        }
      }
    }
  } catch {
    // base dir unavailable — skip cleanup
  }
}

export async function removeLibraryAudio(id: string) {
  await withLibraryOperation(async () => cleanupFiles(await deleteListeningAudio(id)));
}

export async function removeLibraryPractice(id: string) {
  await withLibraryOperation(async () => cleanupFiles(await deleteListeningPractice(id)));
}

// Merge in the practice's playback order and shift cues by each actual duration.
export async function mergeLibraryAudio(practiceId: string, chosen: ListeningAudio[], name: string) {
  return withLibraryOperation(async () => {
    const documentDir = await FileSystem.getDocumentDirectoryAsync();
    const directory = `${documentDir}Clarora/Merged`;
    await FileSystem.makeDirectoryAsync(directory);
    const base = `${directory}/merged_${Date.now()}`;
    const audioUri = `${base}.m4a`;
    const merged = await mergeAudios(
      chosen.map((audio) => audio.audio_uri),
      audioUri,
    );

    let subtitleUri = '';
    const cues: SubtitleCue[] = [];
    let offsetMs = 0;
    for (let index = 0; index < chosen.length; index++) {
      const audio = chosen[index];
      if (audio.subtitle_uri) {
        try {
          const content = await FileSystem.readAsStringAsync(audio.subtitle_uri);
          for (const cue of parseSubtitleCues(content)) {
            cues.push({
              ...cue,
              start: (cue.start * 1000 + offsetMs) / 1000,
              end: (cue.end * 1000 + offsetMs) / 1000,
            });
          }
        } catch {
          // One unreadable subtitle should not fail the whole merge.
        }
      }
      offsetMs += merged.segmentDurationMs[index] ?? 0;
    }
    if (cues.length > 0) {
      subtitleUri = `${base}.srt`;
      await FileSystem.writeFileAsync(subtitleUri, serializeSubtitleCues(cues));
    }

    return await addAudioToPractice(practiceId, name, audioUri, subtitleUri);
  });
}
