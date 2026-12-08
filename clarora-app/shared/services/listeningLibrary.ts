import {
  deleteListeningAudio,
  deleteListeningPractice,
} from '../data/database';
import { FileSystem, nativePath } from './platform';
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
