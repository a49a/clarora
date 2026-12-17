# Clarora — Free, Open-Source, Local-First Intensive Listening & Immersion Studio

Languages / Idiomas: [简体中文](README.md) · **English** · [Español](README.es.md)

> **An open-source, offline-first alternative to LingQ & Language Reactor** — turn your own podcasts, videos, audiobooks, and PDFs/EPUBs into sentence-by-sentence shadowing, blind listening, local Whisper subtitles, Anki-style SM-2 flashcards, and BYOK AI tutoring. **No accounts. No monthly subscriptions. Your library stays on your device.**

- **Intensive Audio & Video Shadowing**: Per-sentence subtitles, variable speed, A/B looping, 3/4/5/6-pass sentence repeat (with blind-first half-hidden captions), non-speech cue filtering, cross-media sentence search, and native libmpv playback.
- **Spaced-Repetition Flashcards (SM-2)**: Word, sentence, audio/video clip, and AI Q&A cards; text, directory, and Anki deck import (Anki import on macOS / Windows desktop; mobile merges desktop cards via Sync & Backup).
- **On-Device Subtitles (macOS / Windows)**: Local `whisper.cpp` and `SenseVoice` models transcribe offline so your audio never leaves your machine; bilingual subtitle translation uses your own chat API. One-click model download in Settings.
- **Bring Your Own AI (BYOK)**: Connect any OpenAI-compatible endpoint (DeepSeek, Google AI Studio, OpenRouter, local Ollama, etc.) for contextual Q&A, streaming answers, key-phrase highlights, translation, OCR, and speaking/writing feedback.
- **Pixel Learning Roadmap & Focus Tools**: Cozy pixel-art daily study roadmap (offline or AI-planned), Discover mode, focus timer & daily stats, meditation, and eye-friendly light/dark themes.
- **Document Reader (macOS / Windows)**: Built-in PDF / EPUB / TXT reader with sidebar TOC, crisp rendering, zoom, and direct "Ask AI" on selected passages.
- **Self-Hosted Sync & Backup**: Connect directly to S3-compatible storage (e.g., Cloudflare R2) or Alibaba Cloud OSS, or export local ZIP archives — no proprietary cloud server required.

## What You Provide vs. What Clarora Provides

Clarora is a free, open-source client-only app. It does not run a content library, model credits/proxy, or official cloud storage. The split is:

| You provide | Clarora client provides |
| --- | --- |
| **Your own learning materials**: upload/import your audio, video, podcasts, PDF/EPUB/TXT, subtitles, or word lists. Desktop can import local files or download supported single videos; the website only offers short starter samples and does not bundle courses or copyrighted material. | **Open-source client and local study workflow**: GPUI desktop app for macOS / Windows and React Native mobile apps for Android / iOS; sentence-by-sentence audio/video intensive listening, blind listening and multi-pass repeat, A/B clips, subtitle import/export, pattern search, SM-2 flashcards, PDF/EPUB/TXT reader, speaking and writing practice, OCR, focus timer, and stats. |
| **Your own translation and AI models**: subtitle translation, the study assistant, writing/speaking feedback, and vision OCR require your own OpenAI-compatible API (Base URL, model ID, API key) or a supported model account authorization (availability depends on the installed version). Clarora does not provide model credits, API keys, or a proxy; fees and terms are between you and your provider. | **AI request orchestration and local speech**: the client builds context, attaches citations, streams and saves answers; it can download Whisper / SenseVoice local transcription and Kokoro local speech synthesis models inside the app (model weights are not bundled in the installer and need network access plus disk space). Local import, playback, review, local transcription, and local speech still work without a remote AI service. |
| **Your own cloud storage**: multi-device backup/sync requires your S3-compatible object storage (such as Cloudflare R2 or MinIO) or Alibaba Cloud OSS bucket, endpoint, region, and access keys. Clarora does not provide official cloud space, an account, or a backend server. | **Backup and sync client**: local ZIP import/export, attachment verification, versioned cloud backup and merge restore; desktop incremental sync on S3/R2 and OSS-compatible backup. Data stays on your device or in your bucket; cloud transfers use HTTPS and do not yet provide end-to-end encryption. |

- The website only provides a few starter samples for the first practice; Clarora does not host your learning materials, model service, or cloud storage.
- The items above describe the overall client range; desktop vs. mobile and different versions may expose different features and entry points. See the platform notes below.

## Platforms

Clarora has two products: the GPUI native desktop app for macOS / Windows, and the React Native mobile app for Android / iOS. Desktop flashcards, audio, and progress can be merged on mobile through Sync & Backup.

| Platform | Build | Download / install | Notes |
| --- | --- | --- | --- |
| macOS 14+ Apple Silicon | GPUI desktop | Download `Clarora-macos-arm64.dmg` from [GitHub Releases](https://github.com/a49a/clarora/releases/latest) | Drag it into Applications. If Gatekeeper blocks the first launch, right-click the app and choose "Open", or run `xattr -dr com.apple.quarantine /Applications/Clarora.app` |
| Windows 10 1809+ / 11 x64 | GPUI desktop | Prefer `Clarora-windows-x64-setup-unsigned.exe`; portable: `Clarora-windows-x64.zip` | If SmartScreen appears, choose "More info" → "Run anyway"; no Developer Mode or sideloading script is required |
| Android | React Native mobile | Download `Clarora-android.apk` from the website or the matching GitHub Release | Requires a release that actually published the signed APK; desktop audio and flashcards arrive through Sync & Backup |
| iOS 15.1+ | React Native mobile | Use the TestFlight / App Store link on the website; if unavailable, the Release only contains `Clarora-ios-unsigned.ipa` | The unsigned IPA must be signed before installation and cannot be installed as-is; an IPA does not mean TestFlight / App Store is available |

- Website (features, guides, and downloads): <https://a49a.github.io/clarora-web/>
- Desktop installers are unsigned. Speech models are downloaded in the app, not bundled; personal study data stays on this device or in storage you configure.
- The mobile app does not include desktop-only video download, Anki deck import, or directory/command import. See [Mobile Releases](docs/mobile-releases.md) and [Platform Notes](docs/platform-builds.md).
- The RN macOS / Windows desktop builds are deprecated; use the GPUI desktop app above. Android / iOS remain maintained.

First desktop use: open Audio Learning to import local audio, or Video Learning to import a local video; generate subtitles from the subtitle toolbar when none exist. On mobile, open Settings → Sync & Backup to merge a desktop backup; text-card, OCR, and file import depend on the platform's supported scope.

## Development

The RN macOS and Windows desktop builds are deprecated; there is no supported use or build entry for them. Use the GPUI desktop client instead. Android and iOS remain maintained.

GPUI desktop development has one cross-platform launcher:

```sh
npm run gpui
```

It requires Node.js plus Rust 1.100.1. On Windows use the MSVC toolchain, Visual Studio 2022's Desktop development with C++ workload, and the Windows SDK. The launcher automatically calls `clarora-gpui/scripts/dev.sh` on macOS or `dev.ps1` on Windows. macOS can still use `make gpui` without Node; Windows can run `powershell -File clarora-gpui/scripts/dev.ps1` directly.

Requires Node.js 24 plus Android Studio or Xcode:

```sh
npm run setup
npm start
# In a separate terminal, pick a mobile platform:
npm run android
npm run ios
```

See [Platform Notes](docs/platform-builds.md) for Android / iOS build steps and platform limitations. CI in `.github/workflows/` runs shared-code type checking and tests on push and PR, and compiles Android / iOS. Shared code and automated tests are not equivalent to on-device acceptance.

```sh
npm run typecheck
npm test
```

## Sync & Backup

Fill in storage type, Endpoint, Region, Bucket, Access Key, and library prefix under "Settings → Sync & Backup". All devices use the same storage location; one device uploads, another reads versions and merges. No database, API, or task queue to deploy.

The current model is manual versioned backup with additive merge: deletions do not propagate, existing local content wins, review schedules take the later grade, and daily stats take the larger value. Each upload is a full backup, not a real-time bidirectional sync.

Backups include flashcards, audio/video study attachments, subtitles, favorites, review schedules, statistics, OCR and shadowing results. Credentials, device settings, unfavorited recent videos, chat session drafts, raw OCR images, and shadowing recordings are not included. Credentials on macOS / Windows are stored in the system credential vault (Keychain / Credential Manager); mobile platforms store them in the local app database for now; cloud backup uses HTTPS but has no end-to-end encryption.

See [Storage Sync Notes](docs/storage-sync.md) for detailed configuration, permissions, data formats, and restore strategy.

## AI

Configure an OpenAI-compatible Base URL, API Key, and model name under "Settings → AI Services". Chat/translation uses `/chat/completions`; OCR requires a vision model; transcription uses `/audio/transcriptions` with `verbose_json` and `segments` timeline support. Chat and transcription services can be configured independently, or point to a self-hosted compatible endpoint.

Local models trade accuracy for speed. For English, start with `small.en` for most subtitles; `medium.en` is more accurate but slower, so re-transcribe only audio whose subtitles are clearly inaccurate. For Chinese or multilingual audio, use `small`, SenseVoice, or `large-v3-turbo`; `.en` models are English-only.

OCR and shadowing results are stored locally. Shadowing scoring compares recognized text against the reference sentence — it is not an acoustic pronunciation assessment. Without AI configuration, local import, playback, and review still work.

## Support Clarora

If Clarora helps your learning, you can buy me a coffee. Donations are optional and do not affect any feature.

<table>
  <tr>
    <th align="center">Alipay</th>
    <th align="center">WeChat</th>
  </tr>
  <tr>
    <td align="center"><img src="docs/assets/alipay.png" alt="Alipay donation QR code" width="240" /></td>
    <td align="center"><img src="docs/assets/wechat-pay.png" alt="WeChat donation QR code" width="240" /></td>
  </tr>
</table>

## Repository Structure

| Path | Contents |
| --- | --- |
| `clarora-app/` | Four-platform React Native client, shared data layer, object storage, and AI adapters |
| `tool/` | Client icon generation tool |
| `docs/` | Client build and storage sync documentation |

The root LICENSE retains the existing BSD-3-Clause notice. The RN built-in graph uses original sample data from this project; third-party word lists and personal study materials are not distributed with the source code. Licenses for third-party dependencies, model services, libmpv, etc. must be reviewed based on actual distribution content.


Desktop Anki import: on macOS / Windows, choose "Anki Import" on the flashcard page. Supports decks and Anki `.txt` / `.tsv` text files; see [Import Notes](docs/anki-import.md) for formats, merge rules, and limitations.
