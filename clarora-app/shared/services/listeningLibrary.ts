import {
  addAudioToPractice,
  deleteListeningAudio,
  deleteListeningPractice,
  detachListeningAudioFiles,
  getListeningAudioFiles,
  type ListeningAudio,
} from '../data/database';
import { parseSubtitleCues, serializeSubtitleCues, type SubtitleCue } from '../data/subtitles';
import { FileSystem, mergeAudios, nativePath } from './platform';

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
  await cleanupFiles(await deleteListeningAudio(id));
}

export async function removeLibraryPractice(id: string) {
  await cleanupFiles(await deleteListeningPractice(id));
}

/** Remove only app-managed media for one audio. The library entry, learning
    records and cloud backup stay, so a later restore can download the files. */
export async function clearLibraryAudioCache(id: string) {
  const files = await getListeningAudioFiles(id);
  if (!files?.audio_uri) throw new Error('该音频没有可清理的本地文件');
  const roots = await managedRoots();
  if (!isManaged(files.audio_uri, roots)) {
    throw new Error('该音频不在 App 管理的文件夹中，无法清理');
  }
  await detachListeningAudioFiles(id);
  await cleanupFiles([files.audio_uri, files.subtitle_uri]);
}

// Merge in the practice's playback order and shift cues by each actual duration.
export async function mergeLibraryAudio(practiceId: string, chosen: ListeningAudio[], name: string) {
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
}
