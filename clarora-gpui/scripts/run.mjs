// npm compatibility alias; the native launchers are scripts/dev.sh and dev.ps1.
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const args = process.argv.slice(2);
const isWindows = process.platform === 'win32';
const command = isWindows
  ? {
      file: 'powershell',
      args: [
        '-NoProfile',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        path.join(root, 'scripts/dev.ps1'),
        ...args,
      ],
    }
  : {
      file: 'sh',
      args: [path.join(root, 'scripts/dev.sh'), ...args],
    };
const result = spawnSync(command.file, command.args, { stdio: 'inherit' });
if (result.error) {
  if (result.error.code === 'ENOENT') {
    const dependency = isWindows ? 'Windows PowerShell（powershell.exe）' : 'sh';
    console.error(`无法启动 Clarora，找不到 ${dependency}。请确认该工具已安装并且所在目录已加入 PATH，再打开终端重试。`);
  } else {
    console.error(`无法通过 ${command.file} 启动 Clarora：${result.error.message}`);
  }
  process.exit(1);
}
process.exit(result.status ?? 1);
