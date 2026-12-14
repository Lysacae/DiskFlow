import { invoke } from "@tauri-apps/api/core";
import { APP_VERSION } from "./format";
import type {
  Details,
  DriveInfo,
  DuplicateGroup,
  LatestUpdate,
  ListPage,
  Mode,
  MutateResult,
} from "./types";

export function listDrives(): Promise<DriveInfo[]> {
  return invoke("list_drives");
}

export function scanDrive(letter: string): Promise<void> {
  return invoke("scan_drive", { letter });
}

export function cancelScan(): Promise<void> {
  return invoke("cancel_scan");
}

export function listEntries(input: {
  parent: number;
  category: Mode;
  showHidden: boolean;
  sort: string;
  name: string;
  path: string;
  minSize: number;
  maxSize: number;
  recentDays: number;
  offset: number;
  limit: number;
}): Promise<ListPage> {
  return invoke("list_entries", input);
}

export function listDuplicates(): Promise<DuplicateGroup[]> {
  return invoke("list_duplicates");
}

export function listIgnored(): Promise<string[]> {
  return invoke("list_ignored");
}

export function ignoreFolder(): Promise<string[]> {
  return invoke("ignore_folder");
}

export function forgetFolder(path: string): Promise<string[]> {
  return invoke("forget_folder", { path });
}

export function pickCsvPath(): Promise<string | null> {
  return invoke("pick_csv_path");
}

export function exportScan(path: string): Promise<number> {
  return invoke("export_scan", { path });
}

export function entryDetails(id: number): Promise<Details> {
  return invoke("entry_details", { id });
}

export function deleteEntries(
  ids: number[],
  confirmed: boolean,
  allowSensitive: boolean,
  allowMicrosoft: boolean,
  allowSystem: boolean,
): Promise<MutateResult> {
  return invoke("delete_entries", { ids, confirmed, allowSensitive, allowMicrosoft, allowSystem });
}

export function cleanupRun(buckets: string[]): Promise<MutateResult> {
  return invoke("cleanup_run", { buckets });
}

export function launchEntry(id: number): Promise<void> {
  return invoke("launch_entry", { id });
}

export function revealEntry(id: number): Promise<void> {
  return invoke("reveal_entry", { id });
}

export function openContainingFolder(id: number): Promise<void> {
  return invoke("open_containing_folder", { id });
}

export type PlaybackOpen = {
  id: number;
  mode: string;
  mime: string;
  videoMime: string;
  duration: number;
  width: number;
  height: number;
};

export function openPlayback(path: string): Promise<PlaybackOpen> {
  return invoke("open_playback", { path });
}

export function configurePlayback(id: number, audio: boolean): Promise<void> {
  return invoke("configure_playback", { id, audio });
}

export function seekPlayback(id: number, ms: number): Promise<void> {
  return invoke("seek_playback", { id, ms });
}

export async function pullPlayback(id: number): Promise<Uint8Array> {
  const value = await invoke<ArrayBuffer | number[]>("pull_playback", { id });
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (Array.isArray(value)) return Uint8Array.from(value);
  return new Uint8Array(value as ArrayBuffer);
}

export function closePlayback(id: number): Promise<void> {
  return invoke("close_playback", { id });
}

export function latestUpdate(): Promise<LatestUpdate> {
  return invoke("latest_update", { currentVersion: APP_VERSION });
}

export function downloadAndRunUpdate(url: string): Promise<void> {
  return invoke("download_and_run_update", { url });
}

export function openUpdateUrl(url: string): Promise<void> {
  return invoke("open_update_url", { url });
}
