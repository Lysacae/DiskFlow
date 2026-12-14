import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import appIcon from "./assets/icon.png";
import {
  cancelScan,
  cleanupRun,
  deleteEntries,
  downloadAndRunUpdate,
  entryDetails,
  latestUpdate,
  launchEntry,
  listDrives,
  exportScan,
  forgetFolder,
  ignoreFolder,
  listDuplicates,
  listEntries,
  listIgnored,
  pickCsvPath,
  closePlayback,
  configurePlayback,
  openContainingFolder,
  openPlayback,
  openUpdateUrl,
  pullPlayback,
  scanDrive,
  seekPlayback,
} from "./api";
import {
  APP_VERSION,
  formatCount,
  formatDate,
  formatSize,
  gaugeColor,
  isNewerVersion,
  percent,
  protectionLabel,
} from "./format";
import type {
  Details,
  DriveInfo,
  DuplicateGroup,
  Entry,
  LatestUpdate,
  ListPage,
  Mode,
  ScanProgress,
  ScanSummary,
} from "./types";

function dupCategoryIds(mode: Mode): string[] | null {
  switch (mode) {
    case "tout":
      return null;
    case "images":
      return ["image"];
    case "videos":
      return ["video"];
    case "audio":
      return ["audio"];
    case "documents":
      return ["document"];
    case "archives":
      return ["archive"];
    case "executables":
      return ["executable", "desinstalleur"];
    case "uninstallers":
      return ["desinstalleur"];
    default:
      return [];
  }
}

const DUP_SECTIONS: { id: string; label: string }[] = [
  { id: "image", label: "Images" },
  { id: "video", label: "Vidéos" },
  { id: "audio", label: "Audio" },
  { id: "document", label: "Documents" },
  { id: "archive", label: "Archives" },
  { id: "executable", label: "Exécutables" },
  { id: "desinstalleur", label: "Désinstalleurs" },
  { id: "autre", label: "Autres" },
];

const MODES: { id: Mode; label: string }[] = [
  { id: "tout", label: "Tout" },
  { id: "images", label: "Images" },
  { id: "videos", label: "Vidéos" },
  { id: "audio", label: "Audio" },
  { id: "documents", label: "Documents" },
  { id: "archives", label: "Archives" },
  { id: "executables", label: "Exécutables" },
  { id: "uninstallers", label: "Désinstalleurs" },
  { id: "proteges", label: "Protégés" },
];

const RELEASES = "https://github.com/Lysacae/DiskFlow/releases";
const GITHUB = "https://github.com/Lysacae";
const NOTICE_HOLD_MS = 5000;
const NOTICE_FADE_MS = 500;

let scanAudio: AudioContext | null = null;

function primeChime() {
  if (!scanAudio) scanAudio = new AudioContext();
  void scanAudio.resume();
}

function playChime() {
  primeChime();
  const ctx = scanAudio;
  if (!ctx) return;
  const now = ctx.currentTime;
  [659.25, 783.99, 1046.5].forEach((freq, index) => {
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.value = freq;
    const start = now + index * 0.07;
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.exponentialRampToValueAtTime(0.055, start + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.18);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(start);
    osc.stop(start + 0.2);
  });
}

function moToBytes(value: string): number {
  const amount = Number(value.replace(",", "."));
  if (!Number.isFinite(amount) || amount <= 0) return 0;
  return Math.round(amount * 1024 * 1024);
}

type Dialog = {
  title: string;
  body: string;
  confirmLabel: string;
  action: () => Promise<void>;
};

export default function App() {
  const [drives, setDrives] = useState<DriveInfo[]>([]);
  const [drive, setDrive] = useState("");
  const [scanning, setScanning] = useState(false);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [summary, setSummary] = useState<ScanSummary | null>(null);
  const [mode, setMode] = useState<Mode>("tout");
  const [folderId, setFolderId] = useState(0);
  const [showHidden, setShowHidden] = useState(false);
  const [sort, setSort] = useState("taille");
  const [nameInput, setNameInput] = useState("");
  const [pathInput, setPathInput] = useState("");
  const [nameQuery, setNameQuery] = useState("");
  const [pathQuery, setPathQuery] = useState("");
  const [minMo, setMinMo] = useState("");
  const [maxMo, setMaxMo] = useState("");
  const [recentDays, setRecentDays] = useState(0);
  const [filterOpen, setFilterOpen] = useState(false);
  const [limit, setLimit] = useState(400);
  const [listToken, setListToken] = useState(0);
  const [page, setPage] = useState<ListPage | null>(null);
  const [listBusy, setListBusy] = useState(false);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [checked, setChecked] = useState<number[]>([]);
  const [details, setDetails] = useState<Details | null>(null);
  const [banner, setBanner] = useState<string | null>(null);
  const [bannerError, setBannerError] = useState(false);
  const [bannerTick, setBannerTick] = useState(0);
  const [bannerLeaving, setBannerLeaving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [bucketsOn, setBucketsOn] = useState<Record<string, boolean>>({});
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [update, setUpdate] = useState<LatestUpdate | null>(null);
  const [updateOpen, setUpdateOpen] = useState(false);
  const [updateMessage, setUpdateMessage] = useState<string | null>(null);
  const [updateTick, setUpdateTick] = useState(0);
  const [updateLeaving, setUpdateLeaving] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [cleanupOpen, setCleanupOpen] = useState(false);
  const [ignoreOpen, setIgnoreOpen] = useState(false);
  const [ignored, setIgnored] = useState<string[]>([]);
  const [helpOpen, setHelpOpen] = useState(false);
  const [dupOpen, setDupOpen] = useState(false);
  const [dupGroups, setDupGroups] = useState<DuplicateGroup[]>([]);
  const [dupBusy, setDupBusy] = useState(false);
  const [dupBox, setDupBox] = useState({ width: 380, height: 340, right: 0 });
  const [unsecured, setUnsecured] = useState(false);
  const [previewHeight, setPreviewHeight] = useState(200);
  const previewDrag = useRef<{ y: number; height: number } | null>(null);
  const dupDrag = useRef<{
    x: number;
    y: number;
    width: number;
    height: number;
    right: number;
    left: number;
    top: number;
  } | null>(null);

  useEffect(() => {
    void listIgnored().then(setIgnored).catch(() => undefined);
  }, []);

  useEffect(() => {
    const blockDrag = (event: DragEvent) => event.preventDefault();
    const blockMenu = (event: MouseEvent) => event.preventDefault();
    document.addEventListener("dragstart", blockDrag);
    document.addEventListener("contextmenu", blockMenu);
    return () => {
      document.removeEventListener("dragstart", blockDrag);
      document.removeEventListener("contextmenu", blockMenu);
    };
  }, []);

  useEffect(() => {
    let alive = true;
    const unlistens: Array<() => void> = [];
    void listen<ScanProgress>("scan-progress", (event) => {
      setProgress(event.payload);
    }).then((fn) => {
      if (!alive) fn();
      else unlistens.push(fn);
    });
    void listen<ScanSummary>("scan-done", (event) => {
      setSummary(event.payload);
      setLimit(400);
      setScanning(false);
      playChime();
    }).then((fn) => {
      if (!alive) fn();
      else unlistens.push(fn);
    });
    void listen<string>("scan-error", (event) => {
      setScanning(false);
      setBannerError(!event.payload.includes("interrompue"));
      setBanner(event.payload);
      setBannerTick((tick) => tick + 1);
    }).then((fn) => {
      if (!alive) fn();
      else unlistens.push(fn);
    });
    return () => {
      alive = false;
      unlistens.forEach((fn) => fn());
    };
  }, []);

  useEffect(() => {
    void listDrives()
      .then((found) => {
        setDrives(found);
        setDrive((current) => {
          if (current) return current;
          const fullest = found.reduce<DriveInfo | null>((best, item) => {
            if (!best) return item;
            return item.used / item.total > best.used / best.total ? item : best;
          }, null);
          return fullest?.letter ?? "";
        });
      })
      .catch((error: unknown) => showError(error));
    void latestUpdate()
      .then((latest) => {
        if (latest.version && latest.downloadUrl && isNewerVersion(latest.version, APP_VERSION)) {
          setUpdate(latest);
          setUpdateOpen(true);
        }
      })
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!summary) {
      setDupGroups([]);
      return;
    }
    let alive = true;
    setDupBusy(true);
    void listDuplicates()
      .then((groups) => {
        if (alive) setDupGroups(groups);
      })
      .catch((error) => {
        if (alive) showError(error);
      })
      .finally(() => {
        if (alive) setDupBusy(false);
      });
    return () => {
      alive = false;
    };
  }, [summary]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setNameQuery(nameInput.trim());
      setPathQuery(pathInput.trim());
    }, 200);
    return () => window.clearTimeout(timer);
  }, [nameInput, pathInput]);

  useEffect(() => {
    if (!banner) {
      setBannerLeaving(false);
      return;
    }
    setBannerLeaving(false);
    const fade = window.setTimeout(() => setBannerLeaving(true), NOTICE_HOLD_MS);
    const clear = window.setTimeout(() => setBanner(null), NOTICE_HOLD_MS + NOTICE_FADE_MS);
    return () => {
      window.clearTimeout(fade);
      window.clearTimeout(clear);
    };
  }, [banner, bannerTick]);

  useEffect(() => {
    if (!updateMessage) {
      setUpdateLeaving(false);
      return;
    }
    setUpdateLeaving(false);
    const fade = window.setTimeout(() => setUpdateLeaving(true), NOTICE_HOLD_MS);
    const clear = window.setTimeout(() => setUpdateMessage(null), NOTICE_HOLD_MS + NOTICE_FADE_MS);
    return () => {
      window.clearTimeout(fade);
      window.clearTimeout(clear);
    };
  }, [updateMessage, updateTick]);

  useEffect(() => {
    if (!summary) return;
    let alive = true;
    setListBusy(true);
    void listEntries({
      parent: mode === "tout" ? folderId : 0,
      category: mode,
      showHidden,
      sort,
      name: nameQuery,
      path: pathQuery,
      minSize: moToBytes(minMo),
      maxSize: moToBytes(maxMo),
      recentDays,
      offset: 0,
      limit,
    })
      .then((next) => {
        if (!alive) return;
        setPage(next);
        setSelectedId((current) =>
          current != null && next.entries.some((entry) => entry.id === current) ? current : null,
        );
      })
      .catch((error: unknown) => {
        if (alive) showError(error);
      })
      .finally(() => {
        if (alive) setListBusy(false);
      });
    return () => {
      alive = false;
    };
  }, [summary, mode, folderId, showHidden, sort, nameQuery, pathQuery, minMo, maxMo, recentDays, limit, listToken]);

  useEffect(() => {
    if (selectedId == null || !summary) {
      setDetails(null);
      return;
    }
    let alive = true;
    void entryDetails(selectedId)
      .then((next) => {
        if (alive) setDetails(next);
      })
      .catch(() => {
        if (alive) setDetails(null);
      });
    return () => {
      alive = false;
    };
  }, [selectedId, summary]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Delete" || event.target instanceof HTMLInputElement) return;
      event.preventDefault();
      askDelete();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const scannedDrive = drives.find((item) => item.letter === summary?.drive) ?? null;
  const stats = useMemo(() => {
    const map = new Map<string, { files: number; bytes: number }>();
    summary?.categories.forEach((item) => map.set(item.id, item));
    return map;
  }, [summary]);

  function showError(error: unknown) {
    setBannerError(true);
    setBanner(error instanceof Error ? error.message : String(error));
    setBannerTick((tick) => tick + 1);
  }

  function showInfo(message: string) {
    setBannerError(false);
    setBanner(message);
    setBannerTick((tick) => tick + 1);
  }

  function showUpdate(message: string) {
    setUpdateMessage(message);
    setUpdateTick((tick) => tick + 1);
  }

  async function addIgnored() {
    try {
      setIgnored(await ignoreFolder());
    } catch (error) {
      showError(error);
    }
  }

  async function removeIgnored(path: string) {
    try {
      setIgnored(await forgetFolder(path));
    } catch (error) {
      showError(error);
    }
  }

  async function exportResult() {
    if (!summary || busy) return;
    try {
      const path = await pickCsvPath();
      if (!path) return;
      setBusy(true);
      const count = await exportScan(path);
      showInfo(`${formatCount(count)} lignes exportées.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  async function analyse() {
    if (!drive || scanning) return;
    setScanning(true);
    setBanner(null);
    setSummary(null);
    setPage(null);
    setSelectedId(null);
    setChecked([]);
    setDetails(null);
    setFolderId(0);
    setMode("tout");
    setProgress({ drive, files: 0, dirs: 0, bytes: 0, current: "Démarrage…" });
    primeChime();
    try {
      await scanDrive(drive);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!message.includes("déjà en cours")) {
        setScanning(false);
        showError(error);
      }
    }
  }

  async function refreshView() {
    setRefreshing(true);
    try {
      const found = await listDrives();
      setDrives(found);
      setDrive((current) => (found.some((item) => item.letter === current) ? current : ""));
      setListToken((current) => current + 1);
    } catch (error) {
      showError(error);
    } finally {
      setRefreshing(false);
    }
  }

  function idsToAct(): number[] {
    if (checked.length > 0) return checked;
    return selectedId == null ? [] : [selectedId];
  }

  function entriesFor(ids: number[]): Entry[] {
    const known = new Map<number, Entry>();
    page?.entries.forEach((entry) => known.set(entry.id, entry));
    if (details) known.set(details.id, details);
    return ids.map((id) => known.get(id)).filter((entry): entry is Entry => Boolean(entry));
  }

  function askDelete(ids = idsToAct()) {
    const entries = entriesFor(ids);
    if (entries.length === 0) return;
    const system = entries.some((entry) => entry.protection === "systeme");
    if (system && !unsecured) {
      showInfo("Les éléments système restent isolés. Activez le mode non sécurisé pour les supprimer.");
      return;
    }
    const sensitive = entries.some((entry) => entry.protection === "sensible");
    const microsoft = entries.some((entry) => entry.protection === "microsoft");
    const bytes = entries.reduce((sum, entry) => sum + entry.size, 0);
    const names = entries
      .slice(0, 4)
      .map((entry) => entry.name)
      .join(", ");
    setDialog({
      title: system || sensitive || microsoft ? "Éléments isolés" : "Supprimer",
      body: `${entries.length} élément(s) (${formatSize(bytes)}) : ${names}.
Ils seront envoyés à la corbeille.
${system ? "La sélection contient des éléments système." : ""}
${sensitive ? "La sélection contient un fichier sensible." : ""}
${microsoft ? "La sélection contient un dossier Microsoft." : ""}`,
      confirmLabel: "Mettre à la corbeille",
      action: () => runDelete(ids, true, sensitive, microsoft, unsecured),
    });
  }

  async function runDelete(
    ids: number[],
    confirmed: boolean,
    allowSensitive: boolean,
    allowMicrosoft: boolean,
    allowSystem: boolean,
  ) {
    setBusy(true);
    try {
      const result = await deleteEntries(ids, confirmed, allowSensitive, allowMicrosoft, allowSystem);
      if (result.blockedReason) {
        showInfo(result.blockedReason);
        return;
      }
      if (result.needSensitive || result.needMicrosoft) {
        setDialog({
          title: "Confirmation supplémentaire",
          body: `${result.needSensitive ? "Ce dossier contient des fichiers sensibles.\n" : ""}${
            result.needMicrosoft ? "Ce dossier contient des éléments Microsoft.\n" : ""
          }Les envoyer quand même à la corbeille ?`,
          confirmLabel: "Envoyer à la corbeille",
          action: () => runDelete(ids, true, true, true, allowSystem),
        });
        return;
      }
      if (result.summary) setSummary(result.summary);
      setChecked([]);
      const failed = result.failed
        ? ` ${formatCount(result.failed)} n'ont pas pu être déplacés.`
        : "";
      showInfo(
        `${formatCount(result.deleted)} élément(s) envoyé(s) à la corbeille (${formatSize(result.bytes)}).${failed}`,
      );
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  function askCleanup() {
    const chosen = summary?.buckets.filter((bucket) => bucketsOn[bucket.id] && bucket.files > 0) ?? [];
    if (chosen.length === 0) return;
    const bytes = chosen.reduce((sum, bucket) => sum + bucket.bytes, 0);
    const files = chosen.reduce((sum, bucket) => sum + bucket.files, 0);
    setDialog({
      title: "Nettoyage filtré",
      body: `${formatCount(files)} fichiers (${formatSize(bytes)}) seront envoyés à la corbeille.
Filtres : ${chosen.map((bucket) => bucket.label).join(", ")}.
Les éléments système, Microsoft et sensibles sont exclus.`,
      confirmLabel: `Nettoyer ${formatSize(bytes)}`,
      action: async () => {
        setBusy(true);
        try {
          const result = await cleanupRun(chosen.map((bucket) => bucket.id));
          if (result.summary) setSummary(result.summary);
          const failed = result.failed ? ` ${formatCount(result.failed)} sont restés en place.` : "";
          showInfo(
            `${formatCount(result.deleted)} fichiers envoyés à la corbeille (${formatSize(result.bytes)}).${failed}`,
          );
        } catch (error) {
          showError(error);
        } finally {
          setBusy(false);
        }
      },
    });
  }

  async function openEntry(entry: Entry) {
    if (entry.isDir) {
      setMode("tout");
      setFolderId(entry.id);
      setLimit(400);
      return;
    }
    try {
      await launchEntry(entry.id);
    } catch (error) {
      showError(error);
    }
  }

  function toggleCheck(id: number) {
    setChecked((current) =>
      current.includes(id) ? current.filter((item) => item !== id) : [...current, id],
    );
  }

  const cleanupBytes =
    summary?.buckets
      .filter((bucket) => bucketsOn[bucket.id])
      .reduce((sum, bucket) => sum + bucket.bytes, 0) ?? 0;
  const dupAllowed = dupCategoryIds(mode);
  const dupSections = DUP_SECTIONS.map((section) => {
    const groups = dupGroups.filter((group) => (group.files[0]?.category ?? "autre") === section.id);
    return { ...section, groups };
  }).filter(
    (section) => section.groups.length > 0 && (dupAllowed === null || dupAllowed.includes(section.id)),
  );
  const dupCount = dupSections.reduce(
    (sum, section) => sum + section.groups.reduce((inner, group) => inner + group.files.filter((file) => !file.kept).length, 0),
    0,
  );
  const filterActive =
    nameInput.trim() !== "" ||
    pathInput.trim() !== "" ||
    minMo.trim() !== "" ||
    maxMo.trim() !== "" ||
    recentDays > 0;

  function clearFilters() {
    setNameInput("");
    setPathInput("");
    setNameQuery("");
    setPathQuery("");
    setMinMo("");
    setMaxMo("");
    setRecentDays(0);
  }

  const appWindow = getCurrentWindow();

  async function checkUpdates() {
    setCheckingUpdate(true);
    setUpdateMessage(null);
    try {
      const latest = await latestUpdate();
      if (latest.version && latest.downloadUrl && isNewerVersion(latest.version, APP_VERSION)) {
        setUpdate(latest);
        setUpdateOpen(true);
        showUpdate(`La version ${latest.version} est disponible.`);
      } else {
        setUpdate(null);
        showUpdate(`DiskFlow ${APP_VERSION} est à jour.`);
      }
    } catch (error) {
      showError(error);
    } finally {
      setCheckingUpdate(false);
    }
  }

  async function installUpdate() {
    if (!update?.downloadUrl) return;
    setBusy(true);
    try {
      await downloadAndRunUpdate(update.downloadUrl);
      showUpdate("DiskFlow se ferme pour installer la mise à jour…");
    } catch (error) {
      showError(error);
      try {
        await openUpdateUrl(update.downloadUrl);
      } catch {
        await openUpdateUrl(RELEASES);
      }
      setBusy(false);
    }
  }

  return (
    <div className="app" onDragStart={(event) => event.preventDefault()}>
      <div
        className="titlebar"
        onMouseDown={() => void appWindow.startDragging()}
        onDoubleClick={() => void appWindow.toggleMaximize()}
      >
        <div className="brand titlebar-brand">
          <img src={appIcon} alt="" draggable={false} />
          <div>
            <h1>DiskFlow</h1>
            <p>Version {APP_VERSION}</p>
          </div>
        </div>
        <div className="titlebar-controls" onMouseDown={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()}>
          <div className="pop-anchor">
            <button
              className={unsecured ? "win-btn armed" : "win-btn"}
              aria-label="Aide"
              onClick={() => {
                setHelpOpen((open) => !open);
                setCleanupOpen(false);
                setFilterOpen(false);
                setDupOpen(false);
                setIgnoreOpen(false);
              }}
            >
              <span className="bars" />
            </button>
            {helpOpen ? (
              <>
                <button className="bubble-back" aria-label="Fermer l'aide" onClick={() => setHelpOpen(false)} />
                <div className="bubble help-bubble" role="dialog" aria-label="Aide">
                  <h2>Aide</h2>
                  <p className="help-label">Contact</p>
                  <div className="help-row">
                    <span>GitHub</span>
                    <button className="link" onClick={() => void openUpdateUrl(GITHUB).catch(showError)}>
                      Lysacae
                    </button>
                  </div>
                  <div className="help-row">
                    <span>Discord</span>
                    <strong>lysacae</strong>
                  </div>
                  <p className="help-label">Mise à jour</p>
                  <div className="help-row">
                    <span>Numéro</span>
                    <strong>{APP_VERSION}</strong>
                  </div>
                  <div className="help-row">
                    <span>Versions</span>
                    <button className="link" onClick={() => void openUpdateUrl(RELEASES).catch(showError)}>
                      Releases
                    </button>
                  </div>
                  <p className="help-label">Disque</p>
                  <div className="help-row">
                    <span>Mode non sécurisé</span>
                    <button
                      type="button"
                      className={unsecured ? "switch on" : "switch"}
                      aria-pressed={unsecured}
                      aria-label="Mode non sécurisé"
                      onClick={() => {
                        setUnsecured((on) => {
                          if (on) {
                            setChecked((current) =>
                              current.filter((id) => {
                                const entry = page?.entries.find((item) => item.id === id);
                                return entry?.protection !== "systeme";
                              }),
                            );
                          }
                          return !on;
                        });
                      }}
                    />
                  </div>
                </div>
              </>
            ) : null}
          </div>
          <button className="win-btn" aria-label="Réduire" onClick={() => void appWindow.minimize()}>
            <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
              <path d="M2 8.2h12" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            </svg>
          </button>
          <button className="win-btn" aria-label="Agrandir" onClick={() => void appWindow.toggleMaximize()}>
            <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
              <rect x="1.25" y="1.25" width="13.5" height="13.5" rx="1.2" fill="none" stroke="currentColor" strokeWidth="1.7" />
            </svg>
          </button>
          <button className="win-btn close" aria-label="Fermer" onClick={() => void appWindow.close()}>
            <svg className="close-icon" width="18" height="18" viewBox="0 0 16 16" aria-hidden="true">
              <path d="M1.6 1.6l12.8 12.8M14.4 1.6L1.6 14.4" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />
            </svg>
          </button>
        </div>
      </div>
      <div className="body">
      <header className="header">
        <div className="header-actions">
          {updateMessage ? (
            <span className={updateLeaving ? "update-result leaving" : "update-result"}>{updateMessage}</span>
          ) : null}
          <button className="ghost" onClick={() => void checkUpdates()} disabled={checkingUpdate}>
            Vérifier les mises à jour
            {checkingUpdate ? <Spinner /> : null}
          </button>
          {update ? (
            <button className="primary" onClick={() => setUpdateOpen(true)}>
              Mettre à jour
            </button>
          ) : null}
          <button className="ghost" onClick={() => void exportResult()} disabled={!summary || scanning || busy}>
            Exporter
          </button>
          <button className="refresh" onClick={() => void refreshView()} disabled={refreshing}>
            Actualiser
            {refreshing ? <Spinner /> : null}
          </button>
          <div className="pop-anchor">
            <button
              type="button"
              className={ignoreOpen ? "filter-btn active" : "filter-btn"}
              onClick={() => {
                setIgnoreOpen((open) => !open);
                setCleanupOpen(false);
                setFilterOpen(false);
                setHelpOpen(false);
                setDupOpen(false);
              }}
            >
              Ignorés
              {ignored.length > 0 ? ` (${formatCount(ignored.length)})` : ""}
            </button>
            {ignoreOpen ? (
              <>
                <button className="bubble-back" aria-label="Fermer les dossiers ignorés" onClick={() => setIgnoreOpen(false)} />
                <div className="bubble ignore-bubble" role="dialog" aria-label="Dossiers ignorés">
                  <h2>Dossiers ignorés</h2>
                  <p className="hint">Ils sont exclus de la prochaine analyse et du nettoyage.</p>
                  <div className="bubble-scroll">
                    {ignored.length === 0 ? <p className="hint">Aucun dossier ignoré.</p> : null}
                    {ignored.map((path) => (
                      <div className="ignore-row" key={path}>
                        <span title={path}>{path}</span>
                        <button type="button" onClick={() => void removeIgnored(path)}>
                          Retirer
                        </button>
                      </div>
                    ))}
                  </div>
                  <button type="button" className="primary" onClick={() => void addIgnored()}>
                    Ajouter un dossier
                  </button>
                </div>
              </>
            ) : null}
          </div>
          <div className="pop-anchor">
            <button
              className="clean"
              onClick={() => {
                setCleanupOpen((open) => !open);
                setFilterOpen(false);
                setHelpOpen(false);
                setDupOpen(false);
                setIgnoreOpen(false);
              }}
            >
              Nettoyage
            </button>
            {cleanupOpen ? (
              <>
                <button className="bubble-back" aria-label="Fermer le nettoyage" onClick={() => setCleanupOpen(false)} />
                <div className="bubble cleanup-bubble" role="dialog" aria-label="Nettoyage filtré">
                  <h2>Nettoyage filtré</h2>
                  <p className="hint">
                    Les tailles des dossiers incluent les éléments masqués. Le nettoyage automatique ignore le système, Microsoft et les fichiers sensibles.
                  </p>
                  <div className="bubble-scroll">
                    {summary?.buckets.map((bucket) => (
                      <label className="bucket" key={bucket.id}>
                        <span>
                          <input
                            type="checkbox"
                            disabled={bucket.files === 0 || busy}
                            checked={Boolean(bucketsOn[bucket.id])}
                            onChange={(event) =>
                              setBucketsOn((current) => ({ ...current, [bucket.id]: event.target.checked }))
                            }
                          />{" "}
                          <strong>{bucket.label}</strong>
                          <p>{bucket.detail}</p>
                        </span>
                        <span className="bucket-size">
                          {formatSize(bucket.bytes)}
                          <p>{formatCount(bucket.files)} fichiers</p>
                        </span>
                      </label>
                    ))}
                    {!summary ? <p className="hint">Lancez une analyse pour préparer le nettoyage.</p> : null}
                  </div>
                  <button className="primary" disabled={!summary || cleanupBytes === 0 || busy} onClick={askCleanup}>
                    Nettoyer {formatSize(cleanupBytes)}
                  </button>
                </div>
              </>
            ) : null}
          </div>
          <button className="ghost" onClick={() => void cancelScan()} disabled={!scanning}>
            Annuler
          </button>
          <button className="primary" onClick={() => void analyse()} disabled={!drive || scanning}>
            {scanning ? "Analyse…" : "Analyser"}
          </button>
        </div>
      </header>

      <div className="gauges">
        {drives.map((item) => {
          const pct = percent(item.used, item.total);
          return (
            <button
              key={item.letter}
              className={
                [
                  "gauge-card",
                  item.letter === drive ? "selected" : "",
                  summary && item.letter === summary.drive ? "scanned" : "",
                ]
                  .filter(Boolean)
                  .join(" ")
              }
              disabled={scanning}
              onClick={() =>
                setDrive((current) => (current === item.letter ? "" : item.letter))
              }
            >
              <Gauge percent={pct} color={gaugeColor(pct)} />
              <strong>{item.letter.replace(/:$/, "")}</strong>
              <span>{item.kind}</span>
              <span>
                {formatSize(item.used)} / {formatSize(item.total)}
              </span>
            </button>
          );
        })}
      </div>

      {scanning && progress ? (
        <div className="progress">
          <div className="progress-top">
            <strong>Lecture de {progress.drive.replace(/:$/, "")}</strong>
            <span>
              {formatCount(progress.files)} fichiers · {formatSize(progress.bytes)}
            </span>
          </div>
          <div className="bar">
            <span />
          </div>
          <p className="hint">{progress.current}</p>
        </div>
      ) : null}

      {banner ? (
        <div className={`banner${bannerError ? " error" : ""}${bannerLeaving ? " leaving" : ""}`}>{banner}</div>
      ) : null}

      {summary ? (
        <div className="isolated">
          <div className="isolated-main">
            <span>
              <strong className="scanned-drive">{summary.drive.replace(/:$/, "")}</strong>
              {" · "}
              {formatCount(summary.fileCount)} fichiers · {formatCount(summary.dirCount)} dossiers ·{" "}
              {formatSize(summary.totalSize)} lus
            </span>
            <span>Système {formatSize(summary.systemBytes)}</span>
            <span>Microsoft {formatSize(summary.microsoftBytes)}</span>
            <span>Sensible {formatSize(summary.sensitiveBytes)}</span>
            {summary.deniedDirs > 0 ? (
              <span>{formatCount(summary.deniedDirs)} dossiers inaccessibles</span>
            ) : null}
            {summary.ignoredDirs > 0 ? (
              <span>{formatCount(summary.ignoredDirs)} dossiers ignorés</span>
            ) : null}
          </div>
          {scannedDrive && scannedDrive.used > summary.totalSize + 100 * 1024 * 1024 ? (
            <span className="isolated-note">
              Une partie de {summary.drive.replace(/:$/, "")} est inaccessible. Analyse : {formatSize(summary.totalSize)} sur{" "}
              {formatSize(scannedDrive.used)} occupés.
            </span>
          ) : null}
        </div>
      ) : null}

      <div className="toolbar">
        <div className="chips">
          {MODES.map((item) => {
            const stat = stats.get(item.id);
            return (
              <button
                key={item.id}
                className={mode === item.id ? "chip active" : "chip"}
                disabled={!summary || scanning}
                onClick={() => {
                  setMode(item.id);
                  setLimit(400);
                  setChecked([]);
                }}
              >
                {item.label}
                {stat && stat.files > 0 ? <span className="chip-size">{formatSize(stat.bytes)}</span> : null}
              </button>
            );
          })}
        </div>
      </div>

      <div className="workspace">
        <section className="card list-card">
          <div className="crumbs">
            <div className="crumb-title">
              {mode === "tout" && page?.crumbs.length ? (
                page.crumbs.map((crumb, index) => (
                  <span key={crumb.id}>
                    {index > 0 ? <span className="hint"> / </span> : null}
                    <button
                      className={index === page.crumbs.length - 1 ? "crumb current" : "crumb"}
                      onClick={() => {
                        setFolderId(crumb.id);
                        setLimit(400);
                      }}
                    >
                      {crumb.name}
                    </button>
                  </span>
                ))
              ) : (
                <strong>{MODES.find((item) => item.id === mode)?.label}</strong>
              )}
              <span className="hint">
                {page ? `${formatCount(page.total)} · ${formatSize(page.totalSize)}` : ""}
                {listBusy ? " · chargement" : ""}
              </span>
            </div>
            <div className="crumb-tools">
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={showHidden}
                  onChange={(event) => setShowHidden(event.target.checked)}
                />
                Éléments masqués
              </label>
              <select value={sort} onChange={(event) => setSort(event.target.value)} aria-label="Filtre">
                <option value="taille">Taille</option>
                <option value="nom">Nom</option>
                <option value="extension">Extension</option>
              </select>
              <div className="pop-anchor">
                <button
                  className={filterActive ? "filter-btn active" : "filter-btn"}
                  onClick={() => {
                    setFilterOpen((open) => !open);
                    setCleanupOpen(false);
                    setHelpOpen(false);
                    setDupOpen(false);
                    setIgnoreOpen(false);
                  }}
                >
                  Filtrer
                </button>
                {filterOpen ? (
                  <>
                    <button className="bubble-back" aria-label="Fermer le filtre" onClick={() => setFilterOpen(false)} />
                    <div className="bubble filter-bubble" role="dialog" aria-label="Filtres">
                      <h2>Filtres</h2>
                      <label className="field">
                        Chemin
                        <input value={pathInput} placeholder="Documents\\Musique" onChange={(event) => setPathInput(event.target.value)} />
                      </label>
                      <div className="field-row">
                        <label className="field">
                          Taille min (Mo)
                          <input value={minMo} inputMode="decimal" placeholder="0" onChange={(event) => setMinMo(event.target.value)} />
                        </label>
                        <label className="field">
                          Taille max (Mo)
                          <input value={maxMo} inputMode="decimal" placeholder="∞" onChange={(event) => setMaxMo(event.target.value)} />
                        </label>
                      </div>
                      <label className="field">
                        Nom
                        <input value={nameInput} placeholder="nom du fichier" onChange={(event) => setNameInput(event.target.value)} />
                      </label>
                      <label className="field">
                        Utilisé ou modifié
                        <select value={recentDays} onChange={(event) => setRecentDays(Number(event.target.value))}>
                          <option value={0}>Toutes les dates</option>
                          <option value={7}>7 derniers jours</option>
                          <option value={30}>30 derniers jours</option>
                          <option value={90}>90 derniers jours</option>
                          <option value={365}>Dernière année</option>
                        </select>
                      </label>
                      <button className="ghost" onClick={clearFilters}>
                        Effacer
                      </button>
                    </div>
                  </>
                ) : null}
              </div>
              <div className="pop-anchor">
                <button
                  type="button"
                  className={dupOpen ? "filter-btn active" : "filter-btn"}
                  disabled={!summary || scanning}
                  onClick={() => {
                    setDupOpen((open) => !open);
                    setFilterOpen(false);
                    setCleanupOpen(false);
                    setHelpOpen(false);
                    setIgnoreOpen(false);
                  }}
                >
                  Doublons
                  {dupCount > 0 ? ` (${formatCount(dupCount)})` : ""}
                </button>
                {dupOpen ? (
                  <>
                    <button className="bubble-back" aria-label="Fermer les doublons" onClick={() => setDupOpen(false)} />
                    <div
                      className="bubble dup-bubble"
                      role="dialog"
                      aria-label="Doublons"
                      style={{ width: dupBox.width, height: dupBox.height, right: dupBox.right }}
                    >
                      <h2>Doublons</h2>
                      <p className="hint">Même nom et même taille, au-dessus de 1 Mo. La copie la plus récente est conservée.</p>
                      <div className="bubble-scroll">
                        {dupBusy ? <p className="hint">Chargement…</p> : null}
                        {!dupBusy && dupSections.length === 0 ? (
                          <p className="hint">
                            {mode === "tout" ? "Aucun doublon détecté." : "Aucun doublon dans cet onglet."}
                          </p>
                        ) : null}
                        {dupSections.map((section) => {
                          const copies = section.groups.reduce(
                            (sum, group) => sum + group.files.filter((file) => !file.kept).length,
                            0,
                          );
                          return (
                            <section className="dup-section" key={section.id}>
                              <h3>
                                {section.label}
                                <span>{formatCount(copies)}</span>
                              </h3>
                              {section.groups.map((group) => (
                                <div className="dup-group" key={`${section.id}-${group.name}-${group.size}-${group.files[0]?.id ?? 0}`}>
                                  <div className="dup-head">
                                    <strong title={group.name}>{group.name}</strong>
                                    <span>{formatSize(group.size)}</span>
                                  </div>
                                  {group.files.map((file) => (
                                    <div
                                      key={file.id}
                                      className={file.kept ? "dup-file kept" : "dup-file"}
                                      onClick={() => setSelectedId(file.id)}
                                    >
                                      <span className="dup-path" title={file.path}>
                                        {file.path}
                                      </span>
                                      <span className="dup-side">
                                        {file.kept ? <span className="dup-kept">Conservé</span> : null}
                                        <button
                                          type="button"
                                          className="dup-delete"
                                          disabled={busy}
                                          onClick={(event) => {
                                            event.stopPropagation();
                                            askDelete([file.id]);
                                          }}
                                        >
                                          Supprimer
                                        </button>
                                      </span>
                                    </div>
                                  ))}
                                </div>
                              ))}
                            </section>
                          );
                        })}
                      </div>
                      <div className="dup-foot">
                        <button
                          type="button"
                          className="dup-grip"
                          aria-label="Redimensionner les doublons"
                          onPointerDown={(event) => {
                            event.preventDefault();
                            event.stopPropagation();
                            const bubble = event.currentTarget.closest(".dup-bubble");
                            if (!(bubble instanceof HTMLElement)) return;
                            const rect = bubble.getBoundingClientRect();
                            dupDrag.current = {
                              x: event.clientX,
                              y: event.clientY,
                              width: rect.width,
                              height: rect.height,
                              right: dupBox.right,
                              left: rect.left,
                              top: rect.top,
                            };
                            event.currentTarget.setPointerCapture(event.pointerId);
                          }}
                          onPointerMove={(event) => {
                            const drag = dupDrag.current;
                            if (!drag) return;
                            const dx = event.clientX - drag.x;
                            const dy = event.clientY - drag.y;
                            const maxW = Math.max(320, window.innerWidth - drag.left - 16);
                            const maxH = Math.max(220, window.innerHeight - drag.top - 16);
                            const width = Math.round(Math.min(maxW, Math.max(320, drag.width + dx)));
                            const height = Math.round(Math.min(maxH, Math.max(220, drag.height + dy)));
                            setDupBox({
                              width,
                              height,
                              right: drag.right - (width - drag.width),
                            });
                          }}
                          onPointerUp={() => {
                            dupDrag.current = null;
                          }}
                        >
                          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                            <path
                              d="M10.6 2.2L2.2 10.6M10.6 5.8L5.8 10.6M10.6 9.2L9.2 10.6"
                              stroke="currentColor"
                              strokeWidth="1.35"
                              strokeLinecap="round"
                            />
                          </svg>
                        </button>
                      </div>
                    </div>
                  </>
                ) : null}
              </div>
              <button
                type="button"
                className="ghost"
                disabled={selectedId == null}
                onClick={() => {
                  if (selectedId == null) return;
                  void openContainingFolder(selectedId).catch(showError);
                }}
              >
                Ouvrir le dossier
              </button>
              {checked.length > 1 ? (
                <button
                  type="button"
                  className="danger"
                  disabled={busy}
                  onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    askDelete(checked);
                  }}
                >
                  Tout supprimer ({checked.length})
                </button>
              ) : null}
            </div>
          </div>
          <div className="rows">
            {!summary && !scanning ? (
              <div className="empty">
                Choisissez un disque, puis lancez l'analyse. DiskFlow lit tout le disque, isole
                Windows, Microsoft et les fichiers sensibles, et classe le reste par type.
              </div>
            ) : null}
            {page?.entries.map((entry) => (
              <div
                key={entry.id}
                className={
                  entry.id === selectedId
                    ? entry.hidden
                      ? "row selected hidden-row"
                      : "row selected"
                    : entry.hidden
                      ? "row hidden-row"
                      : "row"
                }
                onClick={() => setSelectedId(entry.id)}
                onDoubleClick={() => void openEntry(entry)}
              >
                <input
                  type="checkbox"
                  checked={checked.includes(entry.id)}
                  disabled={!unsecured && entry.protection === "systeme"}
                  onClick={(event) => event.stopPropagation()}
                  onChange={() => toggleCheck(entry.id)}
                  aria-label={`Sélectionner ${entry.name}`}
                />
                <div className="name-wrap">
                  <span className="name" title={entry.path}>
                    {entry.name}
                  </span>
                  {entry.protection !== "libre" ? (
                    <span className={`badge ${entry.protection}`}>{protectionLabel(entry.protection)}</span>
                  ) : null}
                  {entry.hidden ? <span className="hint">masqué</span> : null}
                </div>
                <span className="ext">{entry.extension}</span>
                <span className="size">{formatSize(entry.size)}</span>
              </div>
            ))}
            {page && page.entries.length < page.total ? (
              <div className="more">
                <button
                  className="ghost"
                  onClick={() => setLimit((current) => Math.min(current + 400, 2000))}
                >
                  Afficher plus
                </button>
              </div>
            ) : null}
            {summary && page && page.total === 0 ? (
              <div className="empty">Aucun élément pour ce filtre.</div>
            ) : null}
          </div>
        </section>

        <aside className="side">
          <section className="card details">
            <h2>Détails</h2>
            {details ? (
              <>
                <div className="preview" style={{ height: previewHeight }}>
                  <MiniPreview details={details} />
                  <button
                    type="button"
                    className="preview-grip"
                    aria-label="Redimensionner l'aperçu"
                    onPointerDown={(event) => {
                      event.preventDefault();
                      previewDrag.current = { y: event.clientY, height: previewHeight };
                      event.currentTarget.setPointerCapture(event.pointerId);
                    }}
                    onPointerMove={(event) => {
                      const drag = previewDrag.current;
                      if (!drag) return;
                      const max = Math.max(240, window.innerHeight - 240);
                      const next = Math.min(max, Math.max(120, drag.height + event.clientY - drag.y));
                      setPreviewHeight(next);
                    }}
                    onPointerUp={() => {
                      previewDrag.current = null;
                    }}
                  >
                    <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                      <path
                        d="M10.6 2.2L2.2 10.6M10.6 5.8L5.8 10.6M10.6 9.2L9.2 10.6"
                        stroke="currentColor"
                        strokeWidth="1.35"
                        strokeLinecap="round"
                      />
                    </svg>
                  </button>
                </div>
                <Detail label="Nom" value={details.name} />
                <Detail label="Extension" value={details.extension} />
                <Detail label="Taille" value={formatSize(details.size)} />
                <Detail label="Modifié" value={formatDate(details.modified)} />
                {details.isDir ? <Detail label="Éléments" value={formatCount(details.childCount)} /> : null}
                <Detail label="Protection" value={protectionLabel(details.protection)} />
                <p className="path">{details.path}</p>
                <div className="row-actions">
                  {details.isDir ? (
                    <button type="button" className="primary" onClick={() => void openEntry(details)}>
                      Ouvrir
                    </button>
                  ) : (
                    <button type="button" className="primary" onClick={() => void openEntry(details)}>
                      Lancer
                    </button>
                  )}
                  <button
                    type="button"
                    className="danger"
                    disabled={busy || (!unsecured && details.protection === "systeme")}
                    onClick={() => askDelete([details.id])}
                  >
                    Supprimer
                  </button>
                </div>
              </>
            ) : (
              <p className="hint">Sélectionnez un dossier ou un fichier pour voir son nom, son extension, sa taille et son image.</p>
            )}
          </section>
        </aside>
      </div>

      {dialog ? (
        <Modal
          title={dialog.title}
          body={dialog.body}
          confirmLabel={dialog.confirmLabel}
          busy={busy}
          onClose={() => setDialog(null)}
          onConfirm={() => {
            const action = dialog.action;
            setDialog(null);
            void action();
          }}
        />
      ) : null}

      {updateOpen && update ? (
        <Modal
          title="Mise à jour disponible"
          body={`Vous avez la version ${APP_VERSION}. La version ${update.version} est disponible.`}
          notes={update.notes}
          confirmLabel={busy ? "Installation…" : "Installer"}
          busy={busy}
          onClose={() => setUpdateOpen(false)}
          onConfirm={() => void installUpdate()}
        />
      ) : null}
      </div>
    </div>
  );
}

function Spinner() {
  return <span className="spinner" aria-hidden="true" />;
}

const WEB_IMAGES = new Set(["jpg", "jpeg", "jfif", "png", "gif", "bmp", "webp", "svg", "ico", "avif"]);
const WEB_VIDEOS = new Set(["mp4", "m4v", "webm"]);
const WEB_AUDIO = new Set(["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma"]);
const REMUX_VIDEOS = new Set(["mkv", "avi", "mov"]);

function fileExtension(details: Details): string {
  return details.extension.replace(/^\./, "").toLowerCase();
}

function MiniPreview({ details }: { details: Details }) {
  const [directFailed, setDirectFailed] = useState(false);
  const extension = fileExtension(details);
  useEffect(() => {
    setDirectFailed(false);
  }, [details.id]);
  if (!directFailed && WEB_VIDEOS.has(extension)) {
    return (
      <video
        key={details.id}
        src={convertFileSrc(details.path)}
        controls
        preload="metadata"
        playsInline
        draggable={false}
        onError={() => setDirectFailed(true)}
      />
    );
  }
  if (REMUX_VIDEOS.has(extension)) {
    return <RemuxPreview key={details.id} path={details.path} poster={details.preview} />;
  }
  if (!directFailed && WEB_AUDIO.has(extension)) {
    return (
      <audio
        key={details.id}
        src={convertFileSrc(details.path)}
        controls
        preload="metadata"
        draggable={false}
        onError={() => setDirectFailed(true)}
      />
    );
  }
  if (!directFailed && WEB_IMAGES.has(extension)) {
    return (
      <img
        key={details.id}
        src={convertFileSrc(details.path)}
        alt=""
        draggable={false}
        onError={() => setDirectFailed(true)}
      />
    );
  }
  if (details.preview) return <img src={details.preview} alt="" draggable={false} />;
  return <span className="hint">Aucun aperçu</span>;
}

function RemuxPreview({ path, poster }: { path: string; poster?: string | null }) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const imageRef = useRef<HTMLImageElement>(null);
  const [failed, setFailed] = useState(false);
  const [jpeg, setJpeg] = useState(false);

  useEffect(() => {
    let alive = true;
    let playbackId = 0;
    let generation = 0;
    const video = videoRef.current;
    const image = imageRef.current;

    const fail = () => {
      if (alive) setFailed(true);
    };

    const jpegUrls: string[] = [];
    const playJpeg = async (id: number) => {
      if (!image) {
        fail();
        return;
      }
      setJpeg(true);
      const frames: Array<{ pts: number; url: string }> = [];
      let eof = false;
      let pulling = false;
      const started = performance.now();
      const pullMore = async () => {
        if (pulling) return;
        pulling = true;
        try {
          while (alive && !eof && frames.length < 30) {
            const raw = await pullPlayback(id);
            if (!alive) return;
            if (raw[0] === 2) {
              eof = true;
              return;
            }
            if (raw[0] !== 1 || raw.length < 5) {
              fail();
              return;
            }
            const view = new DataView(raw.buffer, raw.byteOffset + 1, raw.byteLength - 1);
            const count = view.getUint32(0, true);
            let offset = 4;
            for (let index = 0; index < count; index += 1) {
              const pts = view.getUint32(offset, true);
              const len = view.getUint32(offset + 4, true);
              offset += 8;
              const blob = new Blob([raw.slice(offset, offset + len)], { type: "image/jpeg" });
              const url = URL.createObjectURL(blob);
              jpegUrls.push(url);
              frames.push({ pts, url });
              offset += len;
            }
          }
        } finally {
          pulling = false;
        }
      };
      await pullMore();
      let shown = -1;
      const tick = () => {
        if (!alive) return;
        const elapsed = performance.now() - started;
        let index = shown;
        for (let frame = 0; frame < frames.length; frame += 1) {
          if (frames[frame].pts <= elapsed) index = frame;
        }
        if (index >= 0 && index !== shown) {
          shown = index;
          image.src = frames[index].url;
        }
        if (!eof && frames.length > 0 && frames[frames.length - 1].pts < elapsed + 1200) void pullMore();
        if (!eof || shown < frames.length - 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    };

    const playMse = async (id: number, mime: string, duration: number) => {
      if (!video) {
        fail();
        return;
      }
      const media = new MediaSource();
      const objectUrl = URL.createObjectURL(media);
      video.src = objectUrl;
      await new Promise<void>((resolve) => {
        media.addEventListener("sourceopen", () => resolve(), { once: true });
      });
      if (!alive) {
        URL.revokeObjectURL(objectUrl);
        return;
      }
      if (duration > 0) {
        try {
          media.duration = duration;
        } catch {
          /* la durée se précise avec les fragments */
        }
      }
      let buffer: SourceBuffer;
      try {
        buffer = media.addSourceBuffer(mime);
      } catch {
        fail();
        return;
      }
      const wait = () =>
        new Promise<void>((resolve) => {
          if (!buffer.updating) resolve();
          else buffer.addEventListener("updateend", () => resolve(), { once: true });
        });
      const append = async (data: Uint8Array) => {
        await wait();
        await new Promise<void>((resolve, reject) => {
          const done = () => {
            buffer.removeEventListener("updateend", done);
            buffer.removeEventListener("error", broken);
            resolve();
          };
          const broken = () => {
            buffer.removeEventListener("updateend", done);
            buffer.removeEventListener("error", broken);
            reject(new Error("append"));
          };
          buffer.addEventListener("updateend", done);
          buffer.addEventListener("error", broken);
          try {
            buffer.appendBuffer(data.slice());
          } catch (error) {
            broken();
            if (error instanceof DOMException && error.name === "QuotaExceededError" && buffer.buffered.length) {
              const start = buffer.buffered.start(0);
              const end = Math.max(start, video.currentTime - 1);
              if (end > start) buffer.remove(start, end);
            }
          }
        });
      };
      let pumping = false;
      let primed = false;
      const pump = async (token: number) => {
        while (pumping) {
          await new Promise((resolve) => window.setTimeout(resolve, 40));
          if (!alive || token !== generation) return;
        }
        pumping = true;
        try {
          while (alive && token === generation) {
            if (buffer.buffered.length) {
              const end = buffer.buffered.end(buffer.buffered.length - 1);
              if (end - video.currentTime > 12) {
                await new Promise((resolve) => window.setTimeout(resolve, 250));
                continue;
              }
            }
            const raw = await pullPlayback(id);
            if (!alive || token !== generation) return;
            if (raw.length === 0 || raw[0] === 2) return;
            if (raw[0] === 3) throw new Error("lecture");
            await append(raw.subarray(1));
            primed = true;
          }
        } finally {
          pumping = false;
        }
      };
      video.addEventListener("seeking", () => {
        if (!primed) return;
        generation += 1;
        const token = generation;
        const target = Math.max(0, Math.round(video.currentTime * 1000));
        void (async () => {
          await seekPlayback(id, target);
          if (!alive || token !== generation) return;
          try {
            if (buffer.updating) buffer.abort();
            if (buffer.buffered.length) {
              const start = buffer.buffered.start(0);
              const end = buffer.buffered.end(buffer.buffered.length - 1);
              buffer.remove(start, end + 0.1);
              await wait();
            }
          } catch {
            /* le tampon est déjà prêt pour le nouvel instant */
          }
          if (token === generation) await pump(token);
        })();
      });
      video.addEventListener("error", fail);
      await pump(generation);
    };

    void (async () => {
      try {
        const info = await openPlayback(path);
        if (!alive) {
          void closePlayback(info.id);
          return;
        }
        playbackId = info.id;
        if (info.mode === "mjpeg") {
          await playJpeg(info.id);
          return;
        }
        const withAudio = info.mime !== info.videoMime && MediaSource.isTypeSupported(info.mime);
        const mime = withAudio ? info.mime : info.videoMime;
        if (!mime || !MediaSource.isTypeSupported(mime)) {
          fail();
          return;
        }
        await configurePlayback(info.id, withAudio);
        await playMse(info.id, mime, info.duration);
      } catch {
        fail();
      }
    })();

    return () => {
      alive = false;
      generation += 1;
      if (playbackId) void closePlayback(playbackId);
      for (const url of jpegUrls) URL.revokeObjectURL(url);
      if (video) {
        video.pause();
        const source = video.src;
        video.removeAttribute("src");
        video.load();
        if (source.startsWith("blob:")) URL.revokeObjectURL(source);
      }
    };
  }, [path]);

  if (failed) {
    if (poster) return <img src={poster} alt="" draggable={false} />;
    return <span className="hint">Aucun aperçu</span>;
  }
  return (
    <>
      <video
        ref={videoRef}
        controls
        playsInline
        preload="metadata"
        poster={poster || undefined}
        draggable={false}
        hidden={jpeg}
      />
      <img ref={imageRef} alt="" draggable={false} hidden={!jpeg} />
    </>
  );
}

function Detail({ label, value }: { label: string; value: string }) {
  return (
    <div className="detail-line">
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  );
}

function Gauge({ percent: value, color }: { percent: number; color: string }) {
  const radius = 34;
  const circ = 2 * Math.PI * radius;
  const offset = circ * (1 - value / 100);
  return (
    <svg width="86" height="86" viewBox="0 0 86 86" aria-hidden="true">
      <circle cx="43" cy="43" r={radius} stroke="#343842" strokeWidth="8" fill="none" />
      <circle
        cx="43"
        cy="43"
        r={radius}
        stroke={color}
        strokeWidth="8"
        fill="none"
        strokeLinecap="round"
        strokeDasharray={circ}
        strokeDashoffset={offset}
        transform="rotate(-90 43 43)"
      />
      <text x="43" y="47" textAnchor="middle" fontSize="16" fontWeight="700" fill="#f2f4f8">
        {value}%
      </text>
    </svg>
  );
}

function Modal({
  title,
  body,
  notes,
  confirmLabel,
  busy,
  onConfirm,
  onClose,
}: {
  title: string;
  body: string;
  notes?: string;
  confirmLabel: string;
  busy: boolean;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <div className="modal-back">
      <div className="modal" role="dialog" aria-modal="true">
        <h2>{title}</h2>
        <p>{body}</p>
        {notes ? <div className="notes">{notes}</div> : null}
        <div className="modal-actions">
          <button type="button" className="primary" disabled={busy} onClick={onConfirm}>
            {confirmLabel}
          </button>
          <button type="button" className="ghost" disabled={busy} onClick={onClose}>
            Annuler
          </button>
        </div>
      </div>
    </div>
  );
}
