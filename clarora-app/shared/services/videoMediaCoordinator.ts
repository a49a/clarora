/**
 * Cross-screen coordination for local video subtitle writes and removal.
 *
 * A screen instance can unmount while its subtitle import is still writing.
 * Keeping the job registry at module scope lets a newer screen instance wait
 * for that write before deleting the video and its attachments.
 */
export type SubtitleImportJob = {
  videoId: string;
  done: Promise<void>;
  finish: () => void;
};

const imports = new Map<string, SubtitleImportJob>();
let activeRemoval: string | null = null;

export function beginSubtitleImport(videoId: string): SubtitleImportJob | null {
  if (activeRemoval === videoId || imports.has(videoId)) return null;
  let finish = () => {};
  const done = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const job = { videoId, done, finish };
  imports.set(videoId, job);
  return job;
}

export function endSubtitleImport(job: SubtitleImportJob): void {
  if (imports.get(job.videoId) === job) imports.delete(job.videoId);
  job.finish();
}

export function waitForSubtitleImport(videoId: string): Promise<void> {
  return imports.get(videoId)?.done ?? Promise.resolve();
}

export function beginVideoRemoval(videoId: string): boolean {
  if (activeRemoval !== null) return false;
  activeRemoval = videoId;
  return true;
}

export function endVideoRemoval(videoId: string): void {
  if (activeRemoval === videoId) activeRemoval = null;
}

export function isRemovingVideo(videoId: string): boolean {
  return activeRemoval === videoId;
}

type RemovalListener = (videoId: string) => void;
const removalListeners = new Set<RemovalListener>();

/** Notify every mounted video screen after a record and its files are gone. */
export function subscribeVideoRemoval(listener: RemovalListener): () => void {
  removalListeners.add(listener);
  return () => {
    removalListeners.delete(listener);
  };
}

export function notifyVideoRemoved(videoId: string): void {
  for (const listener of [...removalListeners]) {
    try {
      listener(videoId);
    } catch {
      // One screen must not prevent other screens from refreshing.
    }
  }
}

type SubtitleSavedListener = (videoId: string) => void;
const subtitleSavedListeners = new Set<SubtitleSavedListener>();

/** Notify mounted screens after a video's subtitle record is updated. */
export function subscribeVideoSubtitleSaved(listener: SubtitleSavedListener): () => void {
  subtitleSavedListeners.add(listener);
  return () => {
    subtitleSavedListeners.delete(listener);
  };
}

export function notifyVideoSubtitleSaved(videoId: string): void {
  for (const listener of [...subtitleSavedListeners]) {
    try {
      listener(videoId);
    } catch {
      // One screen must not prevent other screens from refreshing.
    }
  }
}
