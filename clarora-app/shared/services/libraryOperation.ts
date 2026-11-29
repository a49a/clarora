// Backup, restore, and local release share one mutation lane.
let running = false;

export async function withLibraryOperation<T>(action: () => Promise<T>): Promise<T> {
  if (running) throw new Error('已有备份或本机文件任务正在进行');
  running = true;
  try {
    return await action();
  } finally {
    running = false;
  }
}
