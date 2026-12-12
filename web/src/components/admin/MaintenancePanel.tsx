import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Database,
  Download,
  Trash2,
  RotateCcw,
  Upload,
  Plus,
  HardDrive,
  Sparkles,
  CheckCircle2,
  AlertCircle,
  AlertTriangle,
  Loader2,
  Save,
  Clock,
  X,
} from 'lucide-react';
import { api, describeApiError } from '../../api/client';
import type {
  BackupEntry,
  BackupKind,
  BackupSchedule,
  CacheGcReport,
  MaintenanceStatusResponse,
  StorageBreakdown,
  User,
} from '../../types';

export interface MaintenancePanelProps {
  onDatabaseRestored?: () => void;
  onCurrentUserUpdated?: (user: User) => void;
  onRequiresRelogin?: () => void;
}

const SCHEDULE_OPTIONS: { value: BackupSchedule; label: string }[] = [
  { value: 'off', label: 'Off' },
  { value: 'daily', label: 'Daily' },
  { value: 'weekly', label: 'Weekly' },
];

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatBackupTimestamp(unixSecs: number | null | undefined): string {
  if (!unixSecs || !Number.isFinite(unixSecs) || unixSecs <= 0) {
    return 'Never';
  }
  const ms = unixSecs < 1e11 ? unixSecs * 1000 : unixSecs;
  return new Date(ms).toLocaleString();
}

function getBackupKindBadge(kind: BackupKind): { label: string; className: string } {
  switch (kind) {
    case 'scheduled':
      return {
        label: 'Scheduled',
        className: 'bg-sky-950/70 text-sky-300 border-sky-500/40',
      };
    case 'pre_restore':
      return {
        label: 'Pre-Restore',
        className: 'bg-amber-950/70 text-amber-300 border-amber-500/40',
      };
    case 'manual':
    default:
      return {
        label: 'Manual',
        className: 'bg-accent/15 text-accent border-accent/30',
      };
  }
}

type PendingRestoreTarget =
  | { mode: 'vault'; entry: BackupEntry }
  | { mode: 'upload'; file: File };

const EMPTY_STORAGE: StorageBreakdown = {
  database_bytes: 0,
  backups_bytes: 0,
  total_cache_bytes: 0,
  thumbnails: { bytes: 0, file_count: 0 },
  artwork: { bytes: 0, file_count: 0 },
  storyboards: { bytes: 0, file_count: 0 },
  subtitles: { bytes: 0, file_count: 0 },
  subtitles_cache: { bytes: 0, file_count: 0 },
};

export const MaintenancePanel: React.FC<MaintenancePanelProps> = ({
  onDatabaseRestored,
  onCurrentUserUpdated,
  onRequiresRelogin,
}) => {
  const [status, setStatus] = useState<MaintenanceStatusResponse | null>(null);
  const [loading, setLoading] = useState<boolean>(true);
  const [schedule, setSchedule] = useState<BackupSchedule>('off');
  const [retention, setRetention] = useState<number>(7);
  const [savingSchedule, setSavingSchedule] = useState<boolean>(false);
  const [creatingBackup, setCreatingBackup] = useState<boolean>(false);
  const [downloadingFilename, setDownloadingFilename] = useState<string | null>(null);
  const [deletingFilename, setDeletingFilename] = useState<string | null>(null);
  const [pendingRestore, setPendingRestore] = useState<PendingRestoreTarget | null>(null);
  const [restoring, setRestoring] = useState<boolean>(false);
  const [gcRunningMode, setGcRunningMode] = useState<'dry_run' | 'clean' | null>(null);
  const [gcReport, setGcReport] = useState<CacheGcReport | null>(null);
  const [banner, setBanner] = useState<{ type: 'success' | 'error'; text: string } | null>(null);

  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const loadStatus = useCallback(async (showSpinner = false) => {
    if (typeof api.getMaintenanceStatus !== 'function') {
      setLoading(false);
      return;
    }
    let maybePromise: Promise<MaintenanceStatusResponse> | undefined;
    try {
      if (showSpinner) {
        setLoading(true);
      }
      maybePromise = api.getMaintenanceStatus();
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
      setLoading(false);
      return;
    }
    if (!maybePromise || typeof maybePromise.then !== 'function') {
      setLoading(false);
      return;
    }
    try {
      const res = await maybePromise;
      if (res) {
        setStatus(res);
        setSchedule(res.settings?.backup_schedule ?? 'off');
        setRetention(res.settings?.backup_retention ?? 7);
      }
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadStatus(true);
  }, [loadStatus]);

  useEffect(() => {
    if (!pendingRestore || restoring) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        setPendingRestore(null);
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [pendingRestore, restoring]);

  const handleSaveSchedule = async () => {
    const clampedRetention = Math.min(30, Math.max(1, Math.round(Number(retention) || 7)));
    setRetention(clampedRetention);
    setSavingSchedule(true);
    setBanner(null);
    try {
      const updated = await api.updateMaintenanceSettings({
        backup_schedule: schedule,
        backup_retention: clampedRetention,
      });
      setStatus((prev) =>
        prev
          ? { ...prev, settings: updated }
          : {
              settings: updated,
              storage: EMPTY_STORAGE,
              backups: [],
            }
      );
      await loadStatus(false);
      setBanner({
        type: 'success',
        text: `Automatic backup schedule updated (${updated.backup_schedule}, keeping ${updated.backup_retention} scheduled backups).`,
      });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setSavingSchedule(false);
    }
  };

  const handleCreateBackup = async () => {
    setCreatingBackup(true);
    setBanner(null);
    try {
      const res = await api.createBackup();
      await loadStatus(false);
      setBanner({
        type: 'success',
        text: `Created database backup "${res.backup.filename}" (${formatBytes(res.backup.size_bytes)}).`,
      });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setCreatingBackup(false);
    }
  };

  const handleDownloadBackup = async (filename: string) => {
    setDownloadingFilename(filename);
    setBanner(null);
    try {
      const blob = await api.downloadBackup(filename);
      const objectUrl = URL.createObjectURL(blob);
      try {
        const anchor = document.createElement('a');
        anchor.href = objectUrl;
        anchor.download = filename;
        document.body.appendChild(anchor);
        anchor.click();
        document.body.removeChild(anchor);
      } finally {
        URL.revokeObjectURL(objectUrl);
      }
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setDownloadingFilename(null);
    }
  };

  const handleDeleteBackup = async (filename: string) => {
    setDeletingFilename(filename);
    setBanner(null);
    try {
      await api.deleteBackup(filename);
      setStatus((prev) =>
        prev
          ? { ...prev, backups: prev.backups.filter((b) => b.filename !== filename) }
          : prev
      );
      await loadStatus(false);
      setBanner({
        type: 'success',
        text: `Deleted backup "${filename}".`,
      });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setDeletingFilename(null);
    }
  };

  const handleFileInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) {
      setPendingRestore({ mode: 'upload', file });
    }
    e.target.value = '';
  };

  const handleConfirmRestore = async () => {
    if (!pendingRestore) return;
    setRestoring(true);
    setBanner(null);
    try {
      const resp =
        pendingRestore.mode === 'vault'
          ? await api.restoreBackup(pendingRestore.entry.filename)
          : await api.restoreBackupUpload(pendingRestore.file, pendingRestore.file.name);

      setPendingRestore(null);

      if (resp.requires_relogin) {
        api.clearToken();
        if (typeof api.clearUnlockedTokens === 'function') {
          api.clearUnlockedTokens();
        }
        onRequiresRelogin?.();
        return;
      }

      if (resp.session_token) {
        api.setToken(resp.session_token);
      }
      if (typeof api.clearUnlockedTokens === 'function') {
        api.clearUnlockedTokens();
      }
      if (typeof api.getCurrentUser === 'function') {
        try {
          const maybeUser = api.getCurrentUser();
          if (maybeUser && typeof maybeUser.then === 'function') {
            const me = await maybeUser;
            if (me) {
              api.setUser?.(me);
              onCurrentUserUpdated?.(me);
            }
          }
        } catch {
          // Non-fatal: keep rotated session token and refresh status/libraries
        }
      }

      await loadStatus(false);
      onDatabaseRestored?.();
      setBanner({
        type: 'success',
        text: `Database restored from "${resp.restored_from}". Automatic Pre-Restore safety backup saved as "${resp.safety_backup.filename}".`,
      });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
      setPendingRestore(null);
    } finally {
      setRestoring(false);
    }
  };

  const handleRunCacheGc = async (dryRun: boolean) => {
    setGcRunningMode(dryRun ? 'dry_run' : 'clean');
    setBanner(null);
    try {
      const report = await api.runCacheGc(dryRun);
      setGcReport(report);
      if (!dryRun) {
        await loadStatus(false);
      }
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setGcRunningMode(null);
    }
  };

  const storage = status?.storage ?? EMPTY_STORAGE;
  const backups = status?.backups ?? [];

  const statTiles = [
    {
      label: 'SQLite Database',
      size: formatBytes(storage.database_bytes),
      detail: 'Live WAL catalog',
    },
    {
      label: 'Saved Backups',
      size: formatBytes(storage.backups_bytes),
      detail: `${backups.length} snapshot${backups.length === 1 ? '' : 's'}`,
    },
    {
      label: 'Thumbnails',
      size: formatBytes(storage.thumbnails.bytes),
      detail: `${storage.thumbnails.file_count} file${storage.thumbnails.file_count === 1 ? '' : 's'}`,
    },
    {
      label: 'Cached Artwork',
      size: formatBytes(storage.artwork.bytes),
      detail: `${storage.artwork.file_count} file${storage.artwork.file_count === 1 ? '' : 's'}`,
    },
    {
      label: 'Storyboards',
      size: formatBytes(storage.storyboards.bytes),
      detail: `${storage.storyboards.file_count} file${storage.storyboards.file_count === 1 ? '' : 's'}`,
    },
    {
      label: 'Downloaded Subtitles',
      size: formatBytes(storage.subtitles.bytes),
      detail: `${storage.subtitles.file_count} file${storage.subtitles.file_count === 1 ? '' : 's'}`,
    },
    {
      label: 'Subtitle WebVTT Cache',
      size: formatBytes(storage.subtitles_cache.bytes),
      detail: `${storage.subtitles_cache.file_count} file${storage.subtitles_cache.file_count === 1 ? '' : 's'}`,
    },
  ];

  return (
    <div className="space-y-6 pt-2">
      {banner && (
        <div
          role={banner.type === 'error' ? 'alert' : 'status'}
          className={`flex items-center gap-2 px-4 py-3 rounded-xl text-sm font-medium ${
            banner.type === 'success'
              ? 'bg-emerald-950/80 border border-emerald-500/50 text-emerald-300'
              : 'bg-cta/15 border border-cta/30 text-cta'
          }`}
        >
          {banner.type === 'success' ? (
            <CheckCircle2 className="w-4 h-4 shrink-0" aria-hidden="true" />
          ) : (
            <AlertCircle className="w-4 h-4 shrink-0" aria-hidden="true" />
          )}
          <span>{banner.text}</span>
        </div>
      )}

      {/* Card 1: Database Backups & Restore */}
      <div className="bg-panel border border-border-subtle rounded-xl p-6 space-y-6 shadow-sm">
        <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-4">
          <div>
            <h3 className="text-lg font-semibold text-text-main flex items-center gap-2">
              <Database className="w-5 h-5 text-accent" aria-hidden="true" />
              Database Backups &amp; Restore
            </h3>
            <p className="text-muted text-xs mt-1">
              Create online SQLite snapshots without interrupting active playback, schedule automatic
              vault retention, or live-restore a backup in-process.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <input
              ref={fileInputRef}
              data-testid="backup-upload-input"
              type="file"
              accept=".db,.sqlite,.sqlite3"
              onChange={handleFileInputChange}
              className="hidden"
            />
            <button
              type="button"
              disabled={creatingBackup || restoring}
              onClick={() => fileInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 px-3.5 py-2 bg-canvas hover:bg-panel-hover text-text-main border border-border-subtle rounded-xl text-xs font-semibold transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
            >
              <Upload className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
              Restore from File...
            </button>
            <button
              type="button"
              disabled={creatingBackup || restoring}
              onClick={handleCreateBackup}
              className="inline-flex items-center gap-1.5 px-4 py-2 bg-cta hover:bg-cta-hover text-white rounded-xl text-xs font-semibold shadow-md transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
            >
              {creatingBackup ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
              ) : (
                <Plus className="w-3.5 h-3.5" aria-hidden="true" />
              )}
              Create Backup
            </button>
          </div>
        </div>

        {/* Automatic Schedule Controls */}
        <div className="pt-4 border-t border-border-subtle space-y-3">
          <div className="flex items-center justify-between flex-wrap gap-2">
            <span
              id="backup-schedule-label"
              className="text-xs font-semibold text-muted uppercase tracking-wider flex items-center gap-1.5"
            >
              <Clock className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
              Automatic Schedule
            </span>
            {status?.settings?.last_scheduled_backup_at ? (
              <span className="text-xs text-muted">
                Last scheduled run: {formatBackupTimestamp(status.settings.last_scheduled_backup_at)}
              </span>
            ) : null}
          </div>

          <div className="flex flex-col sm:flex-row sm:items-end justify-between gap-4">
            <div className="flex flex-wrap items-center gap-4">
              <div
                role="group"
                aria-labelledby="backup-schedule-label"
                className="inline-flex rounded-xl bg-canvas p-1 border border-border-subtle"
              >
                {SCHEDULE_OPTIONS.map((opt) => {
                  const isSelected = schedule === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      aria-pressed={isSelected}
                      onClick={() => setSchedule(opt.value)}
                      className={`px-3.5 py-1.5 rounded-lg text-xs font-semibold transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                        isSelected
                          ? 'bg-accent text-canvas shadow-sm'
                          : 'text-muted hover:text-text-main'
                      }`}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>

              <div className="flex items-center gap-2">
                <label
                  htmlFor="backup-retention-input"
                  className="text-xs font-medium text-text-main"
                >
                  Keep Scheduled
                </label>
                <input
                  id="backup-retention-input"
                  type="number"
                  min={1}
                  max={30}
                  value={retention}
                  onChange={(e) => setRetention(Number(e.target.value))}
                  className="w-20 bg-canvas border border-border-subtle rounded-xl px-2.5 py-1.5 text-xs font-mono text-text-main focus:outline-none focus:border-accent focus-visible:ring-3 focus-visible:ring-highlight"
                />
              </div>
            </div>

            <button
              type="button"
              disabled={savingSchedule}
              onClick={handleSaveSchedule}
              className="inline-flex items-center justify-center gap-1.5 px-4 py-2 bg-canvas hover:bg-panel-hover text-text-main border border-border-subtle rounded-xl text-xs font-semibold transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight shrink-0"
            >
              {savingSchedule ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin text-accent" aria-hidden="true" />
              ) : (
                <Save className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
              )}
              Save Schedule
            </button>
          </div>
          <p className="text-xs text-muted">
            Retention prunes older scheduled snapshots only; manual and pre-restore backups are
            never auto-deleted.
          </p>
        </div>

        {/* Saved Backups List */}
        <div className="pt-4 border-t border-border-subtle space-y-3">
          <div className="flex items-center justify-between">
            <h4 className="text-xs font-semibold text-muted uppercase tracking-wider">
              Saved Backups ({backups.length})
            </h4>
            <span className="text-xs text-muted font-mono">
              Vault total: {formatBytes(storage.backups_bytes)}
            </span>
          </div>

          {loading ? (
            <div className="py-6 flex items-center justify-center gap-2 text-xs text-muted">
              <Loader2 className="w-4 h-4 animate-spin text-accent" aria-hidden="true" />
              <span>Loading maintenance vault...</span>
            </div>
          ) : backups.length === 0 ? (
            <div className="p-5 border border-dashed border-border-subtle bg-canvas/40 rounded-xl text-center text-xs text-muted">
              No saved database backups yet. Click &ldquo;Create Backup&rdquo; to take an instant
              online snapshot.
            </div>
          ) : (
            <div className="space-y-2">
              {backups.map((entry) => {
                const badge = getBackupKindBadge(entry.kind);
                const isDownloading = downloadingFilename === entry.filename;
                const isDeleting = deletingFilename === entry.filename;
                return (
                  <div
                    key={entry.filename}
                    className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 p-3 bg-canvas/80 border border-border-subtle rounded-xl"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span
                          className="font-mono text-xs font-medium text-text-main truncate"
                          title={entry.filename}
                        >
                          {entry.filename}
                        </span>
                        <span
                          className={`text-[11px] px-2 py-0.5 rounded-full font-semibold border ${badge.className}`}
                        >
                          {badge.label}
                        </span>
                      </div>
                      <div className="text-xs text-muted flex items-center gap-2 flex-wrap">
                        <span className="font-mono">{formatBytes(entry.size_bytes)}</span>
                        <span>&bull;</span>
                        <span>{formatBackupTimestamp(entry.created_at)}</span>
                      </div>
                    </div>

                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        disabled={isDownloading || restoring}
                        aria-label={`Download backup ${entry.filename}`}
                        title="Download backup"
                        onClick={() => handleDownloadBackup(entry.filename)}
                        className="inline-flex items-center gap-1 px-2.5 py-1.5 bg-panel hover:bg-panel-hover text-text-main border border-border-subtle rounded-lg text-xs font-medium transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      >
                        {isDownloading ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                        ) : (
                          <Download className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
                        )}
                        Download
                      </button>
                      <button
                        type="button"
                        disabled={restoring}
                        aria-label={`Restore backup ${entry.filename}`}
                        title="Restore backup"
                        onClick={() => setPendingRestore({ mode: 'vault', entry })}
                        className="inline-flex items-center gap-1 px-2.5 py-1.5 bg-panel hover:bg-panel-hover text-text-main border border-border-subtle rounded-lg text-xs font-medium transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      >
                        <RotateCcw className="w-3.5 h-3.5 text-highlight" aria-hidden="true" />
                        Restore
                      </button>
                      <button
                        type="button"
                        disabled={isDeleting || restoring}
                        aria-label={`Delete backup ${entry.filename}`}
                        title="Delete backup"
                        onClick={() => handleDeleteBackup(entry.filename)}
                        className="p-1.5 text-muted hover:text-cta hover:bg-cta/10 rounded-lg transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      >
                        {isDeleting ? (
                          <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                        ) : (
                          <Trash2 className="w-3.5 h-3.5" aria-hidden="true" />
                        )}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Card 2: Storage Footprint & Orphan Cache Cleanup */}
      <div className="bg-panel border border-border-subtle rounded-xl p-6 space-y-6 shadow-sm">
        <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-4">
          <div>
            <h3 className="text-lg font-semibold text-text-main flex items-center gap-2">
              <HardDrive className="w-5 h-5 text-accent" aria-hidden="true" />
              Storage Footprint &amp; Orphan Cache Cleanup
            </h3>
            <p className="text-muted text-xs mt-1">
              Inspect managed disk usage across SQLite, vault snapshots, and 5 derived media caches,
              and sweep unreferenced orphan files safely.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              disabled={gcRunningMode !== null}
              onClick={() => handleRunCacheGc(true)}
              className="inline-flex items-center gap-1.5 px-3.5 py-2 bg-canvas hover:bg-panel-hover text-text-main border border-border-subtle rounded-xl text-xs font-semibold transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
            >
              {gcRunningMode === 'dry_run' ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin text-accent" aria-hidden="true" />
              ) : (
                <Sparkles className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
              )}
              Scan Orphans (Dry Run)
            </button>
            <button
              type="button"
              disabled={gcRunningMode !== null}
              onClick={() => handleRunCacheGc(false)}
              className="inline-flex items-center gap-1.5 px-4 py-2 bg-cta hover:bg-cta-hover text-white rounded-xl text-xs font-semibold shadow-md transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
            >
              {gcRunningMode === 'clean' ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
              ) : (
                <Trash2 className="w-3.5 h-3.5" aria-hidden="true" />
              )}
              Clean Orphans Now
            </button>
          </div>
        </div>

        {/* 7 Compact Storage Stat Tiles */}
        <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3">
          {statTiles.map((tile) => (
            <div
              key={tile.label}
              className="bg-canvas/80 border border-border-subtle rounded-xl p-3 space-y-1"
            >
              <div className="text-[11px] font-medium text-muted truncate" title={tile.label}>
                {tile.label}
              </div>
              <div className="text-base font-bold font-mono text-text-main">{tile.size}</div>
              <div className="text-[11px] text-muted">{tile.detail}</div>
            </div>
          ))}
        </div>

        {/* Cache GC Report Banner */}
        {gcReport && (
          <div
            role="status"
            className={`rounded-xl p-4 border text-xs space-y-2 ${
              gcReport.dry_run
                ? 'bg-canvas border-accent/40 text-text-main'
                : 'bg-emerald-950/70 border-emerald-500/40 text-emerald-200'
            }`}
          >
            <div className="font-semibold flex items-center gap-2 text-sm">
              {gcReport.dry_run ? (
                <>
                  <Sparkles className="w-4 h-4 text-accent shrink-0" aria-hidden="true" />
                  <span>
                    Dry-run preview: found {gcReport.total_orphan_files} orphan file
                    {gcReport.total_orphan_files === 1 ? '' : 's'} (
                    {formatBytes(gcReport.total_reclaimed_bytes)} reclaimable). No files were
                    deleted.
                  </span>
                </>
              ) : (
                <>
                  <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0" aria-hidden="true" />
                  <span>
                    Cleaned {gcReport.total_orphan_files} orphan file
                    {gcReport.total_orphan_files === 1 ? '' : 's'} and reclaimed{' '}
                    {formatBytes(gcReport.total_reclaimed_bytes)}
                    {gcReport.dangling_db_rows_cleaned > 0
                      ? ` (${gcReport.dangling_db_rows_cleaned} dangling DB record${
                          gcReport.dangling_db_rows_cleaned === 1 ? '' : 's'
                        } reconciled)`
                      : ''}
                    .
                  </span>
                </>
              )}
            </div>
            <div className="flex flex-wrap gap-x-4 gap-y-1 text-[11px] text-muted font-mono">
              <span>
                Thumbnails: {gcReport.thumbnails.orphan_files} (
                {formatBytes(gcReport.thumbnails.reclaimed_bytes)})
              </span>
              <span>
                Artwork: {gcReport.artwork.orphan_files} (
                {formatBytes(gcReport.artwork.reclaimed_bytes)})
              </span>
              <span>
                Storyboards: {gcReport.storyboards.orphan_files} (
                {formatBytes(gcReport.storyboards.reclaimed_bytes)})
              </span>
              <span>
                Subtitles: {gcReport.subtitles.orphan_files} (
                {formatBytes(gcReport.subtitles.reclaimed_bytes)})
              </span>
              <span>
                WebVTT Cache: {gcReport.subtitles_cache.orphan_files} (
                {formatBytes(gcReport.subtitles_cache.reclaimed_bytes)})
              </span>
            </div>
          </div>
        )}
      </div>

      {/* Restore Confirmation Modal */}
      {pendingRestore && (
        <div className="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4">
          <div
            role="dialog"
            aria-modal="true"
            aria-labelledby="restore-confirm-title"
            className="bg-panel border border-border-subtle rounded-2xl max-w-lg w-full p-6 shadow-2xl space-y-4"
          >
            <div className="flex items-start justify-between gap-3 pb-3 border-b border-border-subtle">
              <div className="flex items-center gap-2.5">
                <AlertTriangle className="w-5 h-5 text-amber-400 shrink-0" aria-hidden="true" />
                <h3 id="restore-confirm-title" className="text-lg font-bold text-text-main">
                  Confirm Live Database Restore
                </h3>
              </div>
              <button
                type="button"
                disabled={restoring}
                aria-label="Close restore confirmation"
                onClick={() => setPendingRestore(null)}
                className="p-1 text-muted hover:text-text-main rounded-lg cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
              >
                <X className="w-5 h-5" aria-hidden="true" />
              </button>
            </div>

            <div className="space-y-3 text-sm text-muted">
              <p>
                You are about to replace the live SQLite database with{' '}
                <span className="font-mono font-semibold text-text-main">
                  {pendingRestore.mode === 'vault'
                    ? pendingRestore.entry.filename
                    : pendingRestore.file.name}
                </span>
                .
              </p>
              <div className="p-3.5 rounded-xl bg-amber-950/50 border border-amber-500/40 text-amber-200 text-xs space-y-1.5">
                <p className="font-semibold">What happens during live restore:</p>
                <ul className="list-disc pl-4 space-y-1">
                  <li>
                    An automatic <strong>Pre-Restore</strong> safety backup of your current live
                    database will be saved to the backup vault first.
                  </li>
                  <li>
                    Current catalog items, user profiles, watch history, playlists, layouts, and
                    settings will be replaced with the snapshot contents in-process.
                  </li>
                  <li>
                    If your current admin profile differs in the restored snapshot, you may be
                    prompted to sign in again.
                  </li>
                </ul>
              </div>
            </div>

            <div className="pt-3 border-t border-border-subtle flex justify-end gap-3">
              <button
                type="button"
                disabled={restoring}
                onClick={() => setPendingRestore(null)}
                className="px-4 py-2 bg-panel-hover hover:bg-canvas text-text-main border border-border-subtle rounded-xl text-sm font-medium transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={restoring}
                onClick={handleConfirmRestore}
                className="inline-flex items-center gap-2 px-4 py-2 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm shadow-md transition-colors disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
              >
                {restoring ? (
                  <>
                    <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                    Restoring...
                  </>
                ) : (
                  <>
                    <RotateCcw className="w-4 h-4" aria-hidden="true" />
                    Restore Database Now
                  </>
                )}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
