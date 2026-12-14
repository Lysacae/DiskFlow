export type DriveInfo = {
  letter: string;
  label: string;
  total: number;
  free: number;
  used: number;
  kind: string;
};

export type CatStat = {
  id: string;
  label: string;
  files: number;
  bytes: number;
};

export type BucketStat = {
  id: string;
  label: string;
  detail: string;
  files: number;
  bytes: number;
};

export type ScanSummary = {
  drive: string;
  totalSize: number;
  fileCount: number;
  dirCount: number;
  deniedDirs: number;
  ignoredDirs: number;
  systemBytes: number;
  microsoftBytes: number;
  sensitiveBytes: number;
  categories: CatStat[];
  buckets: BucketStat[];
};

export type ScanProgress = {
  drive: string;
  files: number;
  dirs: number;
  bytes: number;
  current: string;
};

export type Entry = {
  id: number;
  name: string;
  path: string;
  extension: string;
  size: number;
  isDir: boolean;
  hidden: boolean;
  protection: string;
  category: string;
};

export type Crumb = {
  id: number;
  name: string;
};

export type DuplicateFile = {
  id: number;
  name: string;
  path: string;
  size: number;
  category: string;
  kept: boolean;
};

export type DuplicateGroup = {
  name: string;
  size: number;
  files: DuplicateFile[];
};

export type ListPage = {
  total: number;
  totalSize: number;
  entries: Entry[];
  crumbs: Crumb[];
};

export type Details = Entry & {
  modified: number;
  childCount: number;
  preview: string | null;
};

export type MutateResult = {
  deleted: number;
  failed: number;
  bytes: number;
  blockedReason: string | null;
  needSensitive: boolean;
  needMicrosoft: boolean;
  summary: ScanSummary | null;
};

export type LatestUpdate = {
  version: string | null;
  notes: string;
  downloadUrl: string | null;
  filename: string | null;
};

export type Mode =
  | "tout"
  | "images"
  | "videos"
  | "audio"
  | "documents"
  | "archives"
  | "executables"
  | "uninstallers"
  | "proteges";
