import { useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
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
  listEntries,
  openUpdateUrl,
  revealEntry,
  scanDrive,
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
  Entry,
  LatestUpdate,
  ListPage,
  Mode,
  ScanProgress,
  ScanSummary,
} from "./types";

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
  const [search, setSearch] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [limit, setLimit] = useState(400);
  const [page, setPage] = useState<ListPage | null>(null);
  const [listBusy, setListBusy] = useState(false);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [checked, setChecked] = useState<number[]>([]);
  const [details, setDetails] = useState<Details | null>(null);
  const [banner, setBanner] = useState<string | null>(null);
  const [bannerError, setBannerError] = useState(false);
  const [busy, setBusy] = useState(false);
  const [bucketsOn, setBucketsOn] = useState<Record<string, boolean>>({});
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [update, setUpdate] = useState<LatestUpdate | null>(null);
  const [updateOpen, setUpdateOpen] = useState(false);
  const [updateMessage, setUpdateMessage] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    void listen<ScanProgress>("scan-progress", (event) => {
      setProgress(event.payload);
    }).then((fn) => {
      if (!alive) fn();
      else unlisten = fn;
    });
    return () => {
      alive = false;
      unlisten?.();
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
    const timer = window.setTimeout(() => setSearchQuery(search.trim()), 200);
    return () => window.clearTimeout(timer);
  }, [search]);

  useEffect(() => {
    if (!summary) return;
    let alive = true;
    setListBusy(true);
    void listEntries({
      parent: mode === "tout" ? folderId : 0,
      category: mode,
      showHidden,
      sort,
      search: searchQuery,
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
  }, [summary, mode, folderId, showHidden, sort, searchQuery, limit]);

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

  const selectedDrive = drives.find((item) => item.letter === drive) ?? null;
  const stats = useMemo(() => {
    const map = new Map<string, { files: number; bytes: number }>();
    summary?.categories.forEach((item) => map.set(item.id, item));
    return map;
  }, [summary]);

  function showError(error: unknown) {
    setBannerError(true);
    setBanner(error instanceof Error ? error.message : String(error));
  }

  function showInfo(message: string) {
    setBannerError(false);
    setBanner(message);
  }

  async function analyse() {
    if (!drive) return;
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
    try {
      const next = await scanDrive(drive);
      setSummary(next);
      setLimit(400);
    } catch (error) {
      showError(error);
    } finally {
      setScanning(false);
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

  function askDelete() {
    const ids = idsToAct();
    const entries = entriesFor(ids);
    if (entries.length === 0) return;
    if (entries.some((entry) => entry.protection === "systeme")) {
      showInfo("Les éléments système restent isolés : DiskFlow ne les supprime pas.");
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
      title: sensitive || microsoft ? "Éléments isolés" : "Supprimer",
      body: `${entries.length} élément(s) (${formatSize(bytes)}) : ${names}.
Ils seront envoyés à la corbeille.
${sensitive ? "La sélection contient un fichier sensible." : ""}
${microsoft ? "La sélection contient un dossier Microsoft." : ""}`,
      confirmLabel: "Mettre à la corbeille",
      action: () => runDelete(ids, true, sensitive, microsoft),
    });
  }

  async function runDelete(
    ids: number[],
    confirmed: boolean,
    allowSensitive: boolean,
    allowMicrosoft: boolean,
  ) {
    setBusy(true);
    try {
      const result = await deleteEntries(ids, confirmed, allowSensitive, allowMicrosoft);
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
          action: () => runDelete(ids, true, true, true),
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

  async function checkUpdates() {
    setBusy(true);
    setUpdateMessage(null);
    try {
      const latest = await latestUpdate();
      if (latest.version && latest.downloadUrl && isNewerVersion(latest.version, APP_VERSION)) {
        setUpdate(latest);
        setUpdateOpen(true);
        setUpdateMessage(`La version ${latest.version} est disponible.`);
      } else {
        setUpdate(null);
        setUpdateMessage(`DiskFlow ${APP_VERSION} est à jour.`);
      }
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  async function installUpdate() {
    if (!update?.downloadUrl) return;
    setBusy(true);
    try {
      await downloadAndRunUpdate(update.downloadUrl);
      setUpdateMessage("DiskFlow se ferme pour installer la mise à jour…");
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
    <div className="app">
      <header className="header">
        <div className="brand">
          <img src={appIcon} alt="" />
          <div>
            <h1>DiskFlow</h1>
            <p>Version {APP_VERSION}</p>
          </div>
        </div>
        <div className="header-actions">
          <button className="ghost" onClick={() => void checkUpdates()} disabled={busy}>
            Vérifier les mises à jour
          </button>
          {update ? (
            <button className="primary" onClick={() => setUpdateOpen(true)}>
              Mettre à jour
            </button>
          ) : null}
          <button className="ghost" onClick={() => void cancelScan()} disabled={!scanning}>
            Annuler
          </button>
          <button className="primary" onClick={() => void analyse()} disabled={!drive || scanning}>
            {scanning ? "Analyse…" : drive ? `Analyser ${drive}` : "Analyser"}
          </button>
        </div>
      </header>

      <div className="gauges">
        {drives.map((item) => {
          const pct = percent(item.used, item.total);
          return (
            <button
              key={item.letter}
              className={item.letter === drive ? "gauge-card selected" : "gauge-card"}
              disabled={scanning}
              onClick={() => setDrive(item.letter)}
            >
              <Gauge percent={pct} color={gaugeColor(pct)} />
              <strong>{item.letter}</strong>
              <span>{item.label || item.kind}</span>
              <span>{formatSize(item.free)} libres</span>
            </button>
          );
        })}
      </div>

      {scanning && progress ? (
        <div className="progress">
          <div className="progress-top">
            <strong>Lecture de {progress.drive}</strong>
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

      {banner ? <div className={bannerError ? "banner error" : "banner"}>{banner}</div> : null}
      {updateMessage ? <div className="banner">{updateMessage}</div> : null}

      {summary ? (
        <div className="isolated">
          <span>
            {formatCount(summary.fileCount)} fichiers · {formatCount(summary.dirCount)} dossiers ·{" "}
            {formatSize(summary.totalSize)} lus
          </span>
          <span>Système {formatSize(summary.systemBytes)}</span>
          <span>Microsoft {formatSize(summary.microsoftBytes)}</span>
          <span>Sensible {formatSize(summary.sensitiveBytes)}</span>
          {summary.deniedDirs > 0 ? (
            <span>{formatCount(summary.deniedDirs)} dossiers inaccessibles</span>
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
        <div className="tools">
          <label className="toggle">
            <input
              type="checkbox"
              checked={showHidden}
              onChange={(event) => setShowHidden(event.target.checked)}
            />
            Éléments masqués
          </label>
          <select value={sort} onChange={(event) => setSort(event.target.value)} aria-label="Tri">
            <option value="taille">Taille</option>
            <option value="nom">Nom</option>
            <option value="extension">Extension</option>
          </select>
          <input
            className="search"
            value={search}
            placeholder="Filtrer par nom"
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
      </div>

      <div className="workspace">
        <section className="card list-card">
          <div className="crumbs">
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
                  disabled={entry.protection === "systeme"}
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
                <div className="preview">
                  {details.preview ? <img src={details.preview} alt="" /> : <span className="hint">Aucun aperçu</span>}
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
                    <button className="primary" onClick={() => void openEntry(details)}>
                      Ouvrir
                    </button>
                  ) : (
                    <button className="primary" onClick={() => void openEntry(details)}>
                      Lancer
                    </button>
                  )}
                  <button className="ghost" onClick={() => void revealEntry(details.id).catch(showError)}>
                    Explorateur
                  </button>
                  <button
                    className="danger"
                    disabled={busy || details.protection === "systeme"}
                    onClick={askDelete}
                  >
                    Supprimer
                  </button>
                </div>
              </>
            ) : (
              <p className="hint">Sélectionnez un dossier ou un fichier pour voir son nom, son extension, sa taille et son image.</p>
            )}
          </section>

          <section className="card cleanup">
            <h2>Nettoyage filtré</h2>
            <p className="hint">Les tailles des dossiers incluent les éléments masqués. Le nettoyage automatique ignore le système, Microsoft et les fichiers sensibles.</p>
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
                <span>
                  {formatSize(bucket.bytes)}
                  <p>{formatCount(bucket.files)} fichiers</p>
                </span>
              </label>
            ))}
            <button className="primary" disabled={!summary || cleanupBytes === 0 || busy} onClick={askCleanup}>
              Nettoyer {formatSize(cleanupBytes)}
            </button>
          </section>
        </aside>
      </div>

      {selectedDrive && summary && selectedDrive.used > summary.totalSize + 100 * 1024 * 1024 ? (
        <p className="hint">
          Une partie de {selectedDrive.letter} est inaccessible. Analyse : {formatSize(summary.totalSize)} sur{" "}
          {formatSize(selectedDrive.used)} occupés.
        </p>
      ) : null}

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
      <circle cx="43" cy="43" r={radius} stroke="#e6e9ef" strokeWidth="8" fill="none" />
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
      <text x="43" y="47" textAnchor="middle" fontSize="16" fontWeight="700" fill="#1a1d24">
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
          <button className="primary" disabled={busy} onClick={onConfirm}>
            {confirmLabel}
          </button>
          <button className="ghost" disabled={busy} onClick={onClose}>
            Annuler
          </button>
        </div>
      </div>
    </div>
  );
}
