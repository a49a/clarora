#!/bin/sh
# Launch the local GPUI desktop client without requiring Node/npm.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)

if ! command -v cargo >/dev/null 2>&1; then
  printf '%s\n' '无法启动 Clarora，找不到 Cargo。请从 https://rustup.rs/ 安装 Rust，再打开终端重试。' >&2
  exit 1
fi
if ! cargo --version >/dev/null 2>&1; then
  printf '%s\n' '找到了 Cargo，但它无法运行。请执行 cargo --version 查看原因，并检查 rustup 的默认 Rust 工具链。' >&2
  exit 1
fi

if [ "$(uname -s)" = "Darwin" ]; then
  if ! xcrun --find clang >/dev/null 2>&1; then
    printf '%s\n' '无法使用 Xcode 命令行工具。请执行 xcode-select --install 安装，或用 xcode-select -p 检查当前工具路径。' >&2
    exit 1
  fi
  for tool in iconutil codesign; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      printf '%s\n' "无法生成 Clarora.app，找不到 macOS 系统工具 ${tool}。请检查 /usr/bin 是否在 PATH 中。" >&2
      exit 1
    fi
  done
  if [ ! -f "$root/target/debug/libpdfium.dylib" ]; then
    if ! python3 --version >/dev/null 2>&1; then
      printf '%s\n' '首次安装 PDFium 需要 Python 3。请安装 Python 3，确认终端能运行 python3，再启动 Clarora。' >&2
      exit 1
    fi
    echo "正在安装固定版本 PDFium：target/debug/libpdfium.dylib"
    python3 "$root/scripts/install-pdfium.py" "$root/target/debug"
  fi
  sh "$root/scripts/package-macos.sh"
  exec "$root/target/Clarora.app/Contents/MacOS/clarora-gpui" "$@"
fi

exec cargo run --manifest-path "$root/Cargo.toml" --locked -- "$@"
