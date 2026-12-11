import { invoke } from "@tauri-apps/api/core";
import { APP_VERSION } from "./format";
import type {
  Details,
  DriveInfo,
  LatestUpdate,
  ListPage,
  Mode,
  MutateResult,
  ScanSummary,
} from "./types";

export function listDrives(): Promise<DriveInfo[]> {
  return invoke("list_drives");
}

export function scanDrive(letter: string): Promise<ScanSummary> {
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
  search: string;
  offset: number;
  limit: number;
}): Promise<ListPage> {
  return invoke("list_entries", input);
}

export function entryDetails(id: number): Promise<Details> {
  return invoke("entry_details", { id });
}

export function deleteEntries(
  ids: number[],
  confirmed: boolean,
  allowSensitive: boolean,
  allowMicrosoft: boolean,
): Promise<MutateResult> {
  return invoke("delete_entries", { ids, confirmed, allowSensitive, allowMicrosoft });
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

export function latestUpdate(): Promise<LatestUpdate> {
  return invoke("latest_update", { currentVersion: APP_VERSION });
}

export function downloadAndRunUpdate(url: string): Promise<void> {
  return invoke("download_and_run_update", { url });
}

export function openUpdateUrl(url: string): Promise<void> {
  return invoke("open_update_url", { url });
}
