import { Platform } from "react-native";
import { saveLocalVideo, type LocalVideo } from "../data/database";
import { DocumentPicker, FileSystem, nativePath } from "./platform";
import RNFS from "./rnfs";

export type PickedVideoFile = { uri: string; name: string };

function safeFileName(name: string): string {
  return name.replace(/[\\/:*?"<>|]/g, "_") || "video.mp4";
}

function displayName(uri: string): string {
  const name = uri.split(/[\\/]/).pop() || uri;
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

const VIDEO_HEAD_BYTES = 376;

function base64Bytes(value: string): Uint8Array {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const clean = value.replace(/=+$/, "");
  const bytes: number[] = [];
  let buffer = 0;
  let bits = 0;
  for (const char of clean) {
    const index = alphabet.indexOf(char);
    if (index < 0) continue;
    buffer = (buffer << 6) | index;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((buffer >> bits) & 0xff);
    }
  }
  return Uint8Array.from(bytes);
}

function ascii(bytes: Uint8Array, start: number, end: number): string {
  return Array.from(bytes.slice(start, end))
    .map((value) => String.fromCharCode(value))
    .join("");
}

/**
 * Reject non-video bytes before they can be written as a ready row. This is a
 * container signature check, not a codec probe: the player still reports
 * decode errors and the UI demotes the row back to pending if playback fails.
 */
export function hasVideoContainerSignature(bytes: Uint8Array): boolean {
  if (bytes.length < 12) return false;
  const brand = ascii(bytes, 4, 8);
  if (brand === "ftyp" || brand === "moov" || brand === "mdat" || brand === "wide" || brand === "free") {
    return true;
  }
  if (ascii(bytes, 0, 4) === "RIFF" && ascii(bytes, 8, 12) === "AVI ") return true;
  if (ascii(bytes, 0, 4) === "OggS" || ascii(bytes, 0, 3) === "FLV") return true;
  if (bytes[0] === 0x1a && bytes[1] === 0x45 && bytes[2] === 0xdf && bytes[3] === 0xa3) return true;
  // MPEG-TS sync bytes are 0x47 every 188 bytes. Check two packets.
  if (bytes[0] === 0x47 && bytes.length > 188 && bytes[188] === 0x47) return true;
  return false;
}

async function assertVideoContainer(filePath: string): Promise<void> {
  let encoded: string;
  try {
    encoded = await RNFS.read(filePath, VIDEO_HEAD_BYTES, 0, "base64");
  } catch {
    throw new Error("无法读取视频文件，请重新选择");
  }
  if (!hasVideoContainerSignature(base64Bytes(encoded))) {
    throw new Error("所选文件不是可识别的视频，请选择有效的 MP4/MOV/WebM 视频");
  }
}

/** Validate and copy a picked file into app storage, without a database row. */
export async function preparePickedVideo(
  file: PickedVideoFile
): Promise<{ name: string; uri: string; videoUri: string }> {
  const filePath = nativePath(file.uri);
  const stat = await RNFS.stat(filePath).catch(() => null);
  if (!stat || Number(stat.size) <= 0) {
    throw new Error("导入的视频文件为空或不可读");
  }
  await assertVideoContainer(filePath);
  const name = file.name || displayName(file.uri);
  let videoUri = file.uri;
  if (Platform.OS === "ios") {
    // The document picker copies into NSCachesDirectory; move videos into
    // Documents so iOS cannot purge a recent entry.
    const dir = `${await FileSystem.getDocumentDirectoryAsync()}videos/`;
    await FileSystem.makeDirectoryAsync(dir).catch(() => {});
    const target = `${dir}${Date.now()}_${safeFileName(name)}`;
    await FileSystem.copyAsync({ from: file.uri, to: target });
    await FileSystem.deleteAsync(file.uri).catch(() => {});
    // Encode each segment so spaces and reserved characters stay a valid file URL.
    videoUri = `file://${target.split("/").map(encodeURIComponent).join("/")}`;
  }
  return { name, uri: videoUri, videoUri };
}

/** Validate and persist a picked local video before it can appear as imported. */
export async function persistPickedVideo(
  file: PickedVideoFile
): Promise<LocalVideo> {
  const prepared = await preparePickedVideo(file);
  return saveLocalVideo(prepared.name, prepared.uri);
}

/** Open the system picker and persist a playable local video. */
export async function pickAndPersistLocalVideo(): Promise<LocalVideo | null> {
  const picked = await pickAndPrepareLocalVideo();
  if (!picked) return null;
  return saveLocalVideo(picked.name, picked.uri);
}

/** Open the picker and validate/copy a file without inserting a video row. */
export async function pickAndPrepareLocalVideo(): Promise<{
  name: string;
  uri: string;
} | null> {
  const result = await DocumentPicker.getDocumentAsync({ type: "video/*" });
  const file = result.assets?.[0];
  if (result.canceled || !file) return null;
  const prepared = await preparePickedVideo({ uri: file.uri, name: file.name });
  return { name: prepared.name, uri: prepared.uri };
}
