import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { MaintenancePanel } from './MaintenancePanel';
import { api } from '../../api/client';
import type { MaintenanceStatusResponse } from '../../types';

describe('MaintenancePanel Component', () => {
  const baseStatus: MaintenanceStatusResponse = {
    settings: {
      backup_schedule: 'off',
      backup_retention: 7,
      last_scheduled_backup_at: null,
      last_gc_at: null,
    },
    storage: {
      database_bytes: 1048576, // 1.0 MB
      backups_bytes: 524288, // 512.0 KB
      total_cache_bytes: 3145728, // 3.0 MB
      thumbnails: { bytes: 524288, file_count: 10 },
      artwork: { bytes: 1048576, file_count: 6 },
      storyboards: { bytes: 1048576, file_count: 2 },
      subtitles: { bytes: 262144, file_count: 4 },
      subtitles_cache: { bytes: 262144, file_count: 4 },
    },
    backups: [
      {
        filename: 'kadr-manual-20261211-200000.db',
        kind: 'manual',
        size_bytes: 262144,
        created_at: 1797019200,
      },
      {
        filename: 'kadr-scheduled-20261210-030000.db',
        kind: 'scheduled',
        size_bytes: 131072,
        created_at: 1796871600,
      },
      {
        filename: 'kadr-pre-restore-20261209-120000.db',
        kind: 'pre_restore',
        size_bytes: 131072,
        created_at: 1796817600,
      },
    ],
  };

  beforeEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
    sessionStorage.clear();
  });

  it('renders initial storage breakdown tiles, saved backups list, and saves schedule updates (Daily, retention 14)', async () => {
    const statusSpy = vi
      .spyOn(api, 'getMaintenanceStatus')
      .mockResolvedValueOnce(baseStatus)
      .mockResolvedValueOnce({
        ...baseStatus,
        settings: {
          ...baseStatus.settings,
          backup_schedule: 'daily',
          backup_retention: 14,
        },
      });
    const updateSpy = vi.spyOn(api, 'updateMaintenanceSettings').mockResolvedValueOnce({
      backup_schedule: 'daily',
      backup_retention: 14,
      last_scheduled_backup_at: null,
      last_gc_at: null,
    });

    render(<MaintenancePanel />);

    // Wait for initial load
    await waitFor(() => {
      expect(statusSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText('kadr-manual-20261211-200000.db')).toBeInTheDocument();
    });

    // Verify all 7 storage stat tiles
    expect(screen.getByText('SQLite Database')).toBeInTheDocument();
    expect(screen.getByText('Saved Backups')).toBeInTheDocument();
    expect(screen.getByText('Thumbnails')).toBeInTheDocument();
    expect(screen.getByText('Cached Artwork')).toBeInTheDocument();
    expect(screen.getByText('Storyboards')).toBeInTheDocument();
    expect(screen.getByText('Downloaded Subtitles')).toBeInTheDocument();
    expect(screen.getByText('Subtitle WebVTT Cache')).toBeInTheDocument();

    // Verify backup badges
    expect(screen.getByText('Manual')).toBeInTheDocument();
    expect(screen.getByText('Scheduled')).toBeInTheDocument();
    expect(screen.getByText('Pre-Restore')).toBeInTheDocument();

    // Schedule segmented buttons
    const offBtn = screen.getByRole('button', { name: 'Off' });
    const dailyBtn = screen.getByRole('button', { name: 'Daily' });
    const weeklyBtn = screen.getByRole('button', { name: 'Weekly' });
    expect(offBtn).toHaveAttribute('aria-pressed', 'true');
    expect(dailyBtn).toHaveAttribute('aria-pressed', 'false');
    expect(weeklyBtn).toHaveAttribute('aria-pressed', 'false');

    fireEvent.click(dailyBtn);
    expect(dailyBtn).toHaveAttribute('aria-pressed', 'true');

    const retentionInput = document.getElementById('backup-retention-input') as HTMLInputElement;
    expect(retentionInput).toBeTruthy();
    expect(retentionInput.value).toBe('7');
    fireEvent.change(retentionInput, { target: { value: '14' } });

    fireEvent.click(screen.getByRole('button', { name: /Save Schedule/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        backup_schedule: 'daily',
        backup_retention: 14,
      });
      expect(screen.getByText(/Automatic backup schedule updated/i)).toBeInTheDocument();
    });
  });

  it('creates a manual backup, downloads a backup via object URL, and deletes a backup', async () => {
    const newEntry = {
      filename: 'kadr-manual-20261211-213000.db',
      kind: 'manual' as const,
      size_bytes: 393216,
      created_at: 1797024600,
    };
    const afterCreateStatus: MaintenanceStatusResponse = {
      ...baseStatus,
      backups: [newEntry, ...baseStatus.backups],
    };
    const afterDeleteStatus: MaintenanceStatusResponse = {
      ...baseStatus,
      backups: baseStatus.backups,
    };

    vi.spyOn(api, 'getMaintenanceStatus')
      .mockResolvedValueOnce(baseStatus)
      .mockResolvedValueOnce(afterCreateStatus)
      .mockResolvedValueOnce(afterDeleteStatus);

    const createSpy = vi
      .spyOn(api, 'createBackup')
      .mockResolvedValueOnce({ backup: newEntry });
    const downloadSpy = vi
      .spyOn(api, 'downloadBackup')
      .mockResolvedValueOnce(new Blob(['SQLite format 3\0']));
    const deleteSpy = vi.spyOn(api, 'deleteBackup').mockResolvedValueOnce();

    if (typeof URL.createObjectURL !== 'function') {
      Object.defineProperty(URL, 'createObjectURL', {
        value: vi.fn(),
        configurable: true,
        writable: true,
      });
    }
    if (typeof URL.revokeObjectURL !== 'function') {
      Object.defineProperty(URL, 'revokeObjectURL', {
        value: vi.fn(),
        configurable: true,
        writable: true,
      });
    }
    const createObjUrlSpy = vi
      .spyOn(URL, 'createObjectURL')
      .mockReturnValue('blob:http://localhost/backup-blob-1');
    const revokeObjUrlSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {});
    const anchorClickSpy = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => {});

    render(<MaintenancePanel />);

    await waitFor(() => {
      expect(screen.getByText('kadr-manual-20261211-200000.db')).toBeInTheDocument();
    });

    // 1. Create Backup
    fireEvent.click(screen.getByRole('button', { name: /Create Backup/i }));
    await waitFor(() => {
      expect(createSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText('kadr-manual-20261211-213000.db')).toBeInTheDocument();
    });

    // 2. Download Backup
    fireEvent.click(
      screen.getByRole('button', {
        name: 'Download backup kadr-manual-20261211-213000.db',
      })
    );
    await waitFor(() => {
      expect(downloadSpy).toHaveBeenCalledWith('kadr-manual-20261211-213000.db');
      expect(createObjUrlSpy).toHaveBeenCalledTimes(1);
      expect(anchorClickSpy).toHaveBeenCalledTimes(1);
      expect(revokeObjUrlSpy).toHaveBeenCalledWith('blob:http://localhost/backup-blob-1');
    });

    // 3. Delete Backup
    fireEvent.click(
      screen.getByRole('button', {
        name: 'Delete backup kadr-manual-20261211-213000.db',
      })
    );
    await waitFor(() => {
      expect(deleteSpy).toHaveBeenCalledWith('kadr-manual-20261211-213000.db');
      expect(screen.queryByText('kadr-manual-20261211-213000.db')).not.toBeInTheDocument();
    });
  });

  it('restores a vault backup via confirmation dialog (rotates token, clears unlock tokens, refreshes currentUser, and handles requires_relogin)', async () => {
    vi.spyOn(api, 'getMaintenanceStatus').mockResolvedValue(baseStatus);
    api.storeUnlockToken('lib-secret', 'stale-unlock-jwt');
    const restoredAdmin = {
      id: 'u-admin',
      username: 'restored_admin',
      role: 'admin' as const,
      avatar_color: '#10B981',
    };
    const setTokenSpy = vi.spyOn(api, 'setToken');
    const setUserSpy = vi.spyOn(api, 'setUser');
    const clearUnlockedSpy = vi.spyOn(api, 'clearUnlockedTokens');
    const getCurrentUserSpy = vi
      .spyOn(api, 'getCurrentUser')
      .mockResolvedValueOnce(restoredAdmin);
    const clearTokenSpy = vi.spyOn(api, 'clearToken');
    const restoreSpy = vi
      .spyOn(api, 'restoreBackup')
      .mockResolvedValueOnce({
        restored_from: 'kadr-manual-20261211-200000.db',
        safety_backup: {
          filename: 'kadr-pre-restore-20261211-214500.db',
          kind: 'pre_restore',
          size_bytes: 270000,
          created_at: 1797025500,
        },
        reconciled_dangling_subtitles: 0,
        reconciled_dangling_artwork: 1,
        session_token: 'rotated-jwt',
        requires_relogin: false,
      })
      .mockResolvedValueOnce({
        restored_from: 'kadr-scheduled-20261210-030000.db',
        safety_backup: {
          filename: 'kadr-pre-restore-20261211-214600.db',
          kind: 'pre_restore',
          size_bytes: 270000,
          created_at: 1797025560,
        },
        reconciled_dangling_subtitles: 0,
        reconciled_dangling_artwork: 0,
        session_token: null,
        requires_relogin: true,
      });

    const onDatabaseRestored = vi.fn();
    const onCurrentUserUpdated = vi.fn();
    const onRequiresRelogin = vi.fn();

    render(
      <MaintenancePanel
        onDatabaseRestored={onDatabaseRestored}
        onCurrentUserUpdated={onCurrentUserUpdated}
        onRequiresRelogin={onRequiresRelogin}
      />
    );

    await waitFor(() => {
      expect(screen.getByText('kadr-manual-20261211-200000.db')).toBeInTheDocument();
    });

    // Case A: session_token rotation + unlock token wipe + currentUser refresh
    fireEvent.click(
      screen.getByRole('button', {
        name: 'Restore backup kadr-manual-20261211-200000.db',
      })
    );

    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(within(dialog).getByText('kadr-manual-20261211-200000.db')).toBeInTheDocument();
    expect(within(dialog).getByText(/Pre-Restore/i)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole('button', { name: /Restore Database Now/i }));

    await waitFor(() => {
      expect(restoreSpy).toHaveBeenCalledWith('kadr-manual-20261211-200000.db');
      expect(setTokenSpy).toHaveBeenCalledWith('rotated-jwt');
      expect(clearUnlockedSpy).toHaveBeenCalledTimes(1);
      expect(api.getUnlockedLibraryIds()).toEqual([]);
      expect(getCurrentUserSpy).toHaveBeenCalledTimes(1);
      expect(setUserSpy).toHaveBeenCalledWith(restoredAdmin);
      expect(onCurrentUserUpdated).toHaveBeenCalledWith(restoredAdmin);
      expect(onDatabaseRestored).toHaveBeenCalledTimes(1);
      expect(
        screen.getByText(/kadr-pre-restore-20261211-214500\.db/i)
      ).toBeInTheDocument();
    });

    // Case B: requires_relogin: true
    api.storeUnlockToken('lib-secret-2', 'stale-unlock-jwt-2');
    fireEvent.click(
      screen.getByRole('button', {
        name: 'Restore backup kadr-scheduled-20261210-030000.db',
      })
    );

    const dialog2 = screen.getByRole('dialog');
    fireEvent.click(within(dialog2).getByRole('button', { name: /Restore Database Now/i }));

    await waitFor(() => {
      expect(restoreSpy).toHaveBeenCalledWith('kadr-scheduled-20261210-030000.db');
      expect(clearTokenSpy).toHaveBeenCalledTimes(1);
      expect(api.getUnlockedLibraryIds()).toEqual([]);
      expect(onRequiresRelogin).toHaveBeenCalledTimes(1);
    });
  });

  it('uploads an external .db file via backup-upload-input -> confirmation modal -> api.restoreBackupUpload', async () => {
    vi.spyOn(api, 'getMaintenanceStatus').mockResolvedValue(baseStatus);
    vi.spyOn(api, 'getCurrentUser').mockResolvedValue({
      id: 'u-admin',
      username: 'admin',
      role: 'admin',
    });
    const setTokenSpy = vi.spyOn(api, 'setToken');
    const uploadSpy = vi.spyOn(api, 'restoreBackupUpload').mockResolvedValueOnce({
      restored_from: 'external-migration.db',
      safety_backup: {
        filename: 'kadr-pre-restore-20261211-220000.db',
        kind: 'pre_restore',
        size_bytes: 256000,
        created_at: 1797026400,
      },
      reconciled_dangling_subtitles: 2,
      reconciled_dangling_artwork: 0,
      session_token: 'uploaded-rotated-jwt',
      requires_relogin: false,
    });

    const onDatabaseRestored = vi.fn();
    render(<MaintenancePanel onDatabaseRestored={onDatabaseRestored} />);

    await waitFor(() => {
      expect(screen.getByText('kadr-manual-20261211-200000.db')).toBeInTheDocument();
    });

    const uploadInput = screen.getByTestId('backup-upload-input') as HTMLInputElement;
    const file = new File(['SQLite format 3\0'], 'external-migration.db', {
      type: 'application/octet-stream',
    });

    fireEvent.change(uploadInput, { target: { files: [file] } });

    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('external-migration.db')).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole('button', { name: /Restore Database Now/i }));

    await waitFor(() => {
      expect(uploadSpy).toHaveBeenCalledWith(file, 'external-migration.db');
      expect(setTokenSpy).toHaveBeenCalledWith('uploaded-rotated-jwt');
      expect(onDatabaseRestored).toHaveBeenCalledTimes(1);
      expect(
        screen.getByText(/kadr-pre-restore-20261211-220000\.db/i)
      ).toBeInTheDocument();
    });
  });

  it('runs Scan Orphans (Dry Run) followed by Clean Orphans Now and displays reported counts and bytes', async () => {
    const statusAfterGc: MaintenanceStatusResponse = {
      ...baseStatus,
      storage: {
        ...baseStatus.storage,
        total_cache_bytes: 1048576,
        thumbnails: { bytes: 262144, file_count: 5 },
      },
    };
    const statusSpy = vi
      .spyOn(api, 'getMaintenanceStatus')
      .mockResolvedValueOnce(baseStatus)
      .mockResolvedValueOnce(statusAfterGc);

    const gcSpy = vi
      .spyOn(api, 'runCacheGc')
      .mockResolvedValueOnce({
        dry_run: true,
        total_orphan_files: 7,
        total_reclaimed_bytes: 2097152, // 2.0 MB
        dangling_db_rows_cleaned: 0,
        thumbnails: { orphan_files: 3, reclaimed_bytes: 524288 },
        artwork: { orphan_files: 1, reclaimed_bytes: 524288 },
        storyboards: { orphan_files: 1, reclaimed_bytes: 524288 },
        subtitles: { orphan_files: 1, reclaimed_bytes: 262144 },
        subtitles_cache: { orphan_files: 1, reclaimed_bytes: 262144 },
      })
      .mockResolvedValueOnce({
        dry_run: false,
        total_orphan_files: 7,
        total_reclaimed_bytes: 2097152, // 2.0 MB
        dangling_db_rows_cleaned: 2,
        thumbnails: { orphan_files: 3, reclaimed_bytes: 524288 },
        artwork: { orphan_files: 1, reclaimed_bytes: 524288 },
        storyboards: { orphan_files: 1, reclaimed_bytes: 524288 },
        subtitles: { orphan_files: 1, reclaimed_bytes: 262144 },
        subtitles_cache: { orphan_files: 1, reclaimed_bytes: 262144 },
      });

    render(<MaintenancePanel />);

    await waitFor(() => {
      expect(statusSpy).toHaveBeenCalledTimes(1);
    });

    // 1. Dry Run
    fireEvent.click(screen.getByRole('button', { name: /Scan Orphans \(Dry Run\)/i }));
    await waitFor(() => {
      expect(gcSpy).toHaveBeenCalledWith(true);
      expect(
        screen.getByText(/Dry-run preview: found 7 orphan files \(2\.0 MB reclaimable\)/i)
      ).toBeInTheDocument();
    });
    // Dry run does not need to reload status
    expect(statusSpy).toHaveBeenCalledTimes(1);

    // 2. Clean Orphans Now
    fireEvent.click(screen.getByRole('button', { name: /Clean Orphans Now/i }));
    await waitFor(() => {
      expect(gcSpy).toHaveBeenCalledWith(false);
      expect(
        screen.getByText(
          /Cleaned 7 orphan files and reclaimed 2\.0 MB \(2 dangling DB records reconciled\)/i
        )
      ).toBeInTheDocument();
      expect(statusSpy).toHaveBeenCalledTimes(2);
    });
  });
});
