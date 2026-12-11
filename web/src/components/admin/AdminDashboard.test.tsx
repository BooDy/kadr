import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { AdminDashboard } from './AdminDashboard';
import { api } from '../../api/client';
import type { Library, SystemConfig, User } from '../../types';

describe('AdminDashboard Component', () => {
  const mockLibraries: Library[] = [
    {
      id: 'lib-1',
      name: 'Featured Movies',
      path: '/media/movies',
      paths: ['/media/movies', '/mnt/nas/movies'],
      media_type: 'Movie',
      is_private: false,
      created_at: 1700000000,
    },
    {
      id: 'lib-2',
      name: 'TV Series',
      path: '/media/shows',
      paths: ['/media/shows'],
      media_type: 'Episode',
      is_private: false,
      created_at: 1700000000,
    },
  ];

  const mockConfig: SystemConfig = {
    name: 'Kadr Media Server',
    host: '0.0.0.0',
    port: 8492,
    data_dir: '/var/lib/kadr',
    web_dir: '/usr/share/kadr/web',
    database_path: '/var/lib/kadr/kadr.db',
    max_readers: 4,
    debounce_millis: 500,
    use_ffprobe: true,
  };

  const mockUsers: User[] = [
    { id: 'u1', username: 'admin', role: 'admin' },
    { id: 'u2', username: 'viewer', role: 'standard' },
  ];

  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries);
    vi.spyOn(api, 'getSystemConfig').mockResolvedValue(mockConfig);
    vi.spyOn(api, 'getAdminUsers').mockResolvedValue(mockUsers);
    vi.spyOn(api, 'getProfiles').mockResolvedValue(mockUsers);
    vi.spyOn(api, 'getMetadataSettings').mockResolvedValue({
      enabled: false,
      auto_fetch_on_scan: false,
      language: 'en-US',
      api_key_configured: false,
      api_key_hint: null,
    });
    vi.spyOn(api, 'getSubtitleSettings').mockResolvedValue({
      preferred_languages: ['en'],
      hearing_impaired: 'include',
      opensubtitles: {
        enabled: false,
        api_key_configured: false,
        api_key_hint: null,
      },
      subdl: {
        enabled: false,
        api_key_configured: false,
        api_key_hint: null,
      },
    });
    vi.spyOn(api, 'browseFilesystem').mockImplementation(
      () =>
        new Promise((resolve) =>
          setTimeout(
            () =>
              resolve({
                current_path: '/media/docs',
                parent_path: '/media',
                directories: [],
                shortcuts: [{ name: 'Media', path: '/media' }],
              }),
            15
          )
        )
    );
    vi.spyOn(api, 'addLibraryPath').mockResolvedValue();
    vi.spyOn(api, 'removeLibraryPath').mockResolvedValue();
    vi.spyOn(api, 'createLibrary').mockImplementation(async (payload) => ({
      id: 'lib-new',
      name: payload.name,
      path: payload.paths?.[0] || payload.path || '',
      paths: payload.paths || (payload.path ? [payload.path] : []),
      media_type: payload.media_type,
      is_private: payload.is_private ?? false,
      created_at: 1700000100,
    }));
    vi.spyOn(api, 'deleteLibrary').mockResolvedValue();
    vi.spyOn(api, 'scanLibrary').mockResolvedValue({
      library_id: 'lib-1',
      files_scanned: 42,
      queued: true,
    });
    vi.spyOn(api, 'updateSystemConfig').mockImplementation(async (payload) => ({
      ...mockConfig,
      ...payload,
      name: payload.name ?? mockConfig.name,
      port: payload.port ?? mockConfig.port,
      debounce_millis: payload.debounce_millis ?? mockConfig.debounce_millis,
      use_ffprobe: payload.use_ffprobe ?? mockConfig.use_ffprobe,
    }));
    vi.spyOn(api, 'getScreens').mockResolvedValue([{ id: 'home', title: 'Home' }]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getTelemetry').mockResolvedValue({
      active_sessions_count: 1,
      rss_memory_bytes: 10485760,
      db_size_bytes: 1048576,
      wal_size_bytes: 4096,
      timestamp: Date.now(),
    });
    vi.spyOn(api, 'getMaintenanceStatus').mockResolvedValue({
      settings: {
        backup_schedule: 'off',
        backup_retention: 7,
        last_scheduled_backup_at: null,
        last_gc_at: null,
      },
      storage: {
        database_bytes: 1048576,
        backups_bytes: 262144,
        total_cache_bytes: 524288,
        thumbnails: { bytes: 131072, file_count: 2 },
        artwork: { bytes: 131072, file_count: 2 },
        storyboards: { bytes: 131072, file_count: 1 },
        subtitles: { bytes: 65536, file_count: 1 },
        subtitles_cache: { bytes: 65536, file_count: 1 },
      },
      backups: [],
    });
  });

  it('renders admin header and tabs with initial libraries and multiple paths', async () => {
    render(<AdminDashboard />);

    expect(screen.getByText(/Administration & Settings/i)).toBeDefined();

    await waitFor(() => {
      expect(screen.getByText(/Libraries \(2\)/i)).toBeDefined();
      expect(screen.getByText(/Server Configuration/i)).toBeDefined();
      expect(screen.getByText(/User Profiles \(2\)/i)).toBeDefined();
      expect(screen.getByText('Featured Movies')).toBeDefined();
      expect(screen.getByText('/media/movies')).toBeDefined();
      expect(screen.getByText('/mnt/nas/movies')).toBeDefined();
      expect(screen.getByText('TV Series')).toBeDefined();
      expect(screen.getByText('/media/shows')).toBeDefined();
    });
  });

  it('renders "+ Add Server Folder" button instead of text input in Add Library modal', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const addBtn = screen.getByRole('button', { name: /Add Library/i });
    fireEvent.click(addBtn);

    expect(screen.getByText(/Add Media Library/i)).toBeDefined();
    expect(screen.getByRole('button', { name: /\+ Add Server Folder/i })).toBeDefined();
    expect(screen.queryByPlaceholderText(/\/var\/lib\/kadr\/media\/movies/i)).toBeNull();
  });

  it('opens Add Library modal, adds folder path via picker, and creates library', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const addBtn = screen.getByRole('button', { name: /Add Library/i });
    fireEvent.click(addBtn);

    const nameInput = screen.getByPlaceholderText(/e\.g\. Movies, TV Shows, Anime/i);
    fireEvent.change(nameInput, { target: { value: 'Documentaries' } });

    // Click "+ Add Server Folder"
    const addFolderBtn = screen.getByRole('button', { name: /\+ Add Server Folder/i });
    fireEvent.click(addFolderBtn);

    // FolderPickerModal opens and finishes loading directory state
    await waitFor(() => {
      expect(screen.getByText('Select Server Folder')).toBeDefined();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });

    // Select current folder
    const selectFolderBtn = screen.getByRole('button', { name: /Select This Folder/i });
    fireEvent.click(selectFolderBtn);

    // Selected folder chip appears
    await waitFor(() => {
      expect(screen.getByText('/media/docs')).toBeDefined();
    });

    const submitBtn = screen.getByRole('button', { name: 'Create Library' });
    expect(submitBtn).not.toBeDisabled();
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(api.createLibrary).toHaveBeenCalledWith({
        name: 'Documentaries',
        paths: ['/media/docs'],
        media_type: 'movie',
        is_private: false,
        pin: undefined,
      });
      expect(screen.getByText('Documentaries')).toBeDefined();
    });
  });

  it('allows adding and removing folder paths in Add Library modal and disables submit with 0 paths', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const addBtn = screen.getByRole('button', { name: /Add Library/i });
    fireEvent.click(addBtn);

    const nameInput = screen.getByPlaceholderText(/e\.g\. Movies, TV Shows, Anime/i);
    fireEvent.change(nameInput, { target: { value: 'Anime' } });

    // Submit should be disabled with 0 paths
    const submitBtn = screen.getByRole('button', { name: 'Create Library' });
    expect(submitBtn).toBeDisabled();

    // Add first folder
    fireEvent.click(screen.getByRole('button', { name: /\+ Add Server Folder/i }));
    await waitFor(() => {
      expect(screen.getByText('Select Server Folder')).toBeDefined();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));

    await waitFor(() => {
      expect(screen.getByText('/media/docs')).toBeDefined();
    });
    expect(submitBtn).not.toBeDisabled();

    // Remove folder
    const removeBtn = screen.getByRole('button', { name: /Remove folder \/media\/docs/i });
    fireEvent.click(removeBtn);

    expect(screen.queryByText('/media/docs')).toBeNull();
    expect(submitBtn).toBeDisabled();
  });

  it('toggles Private Library to show 4-digit PIN input and submits with private flag and PIN', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const addBtn = screen.getByRole('button', { name: /Add Library/i });
    fireEvent.click(addBtn);

    const nameInput = screen.getByPlaceholderText(/e\.g\. Movies, TV Shows, Anime/i);
    fireEvent.change(nameInput, { target: { value: 'Secret Vault' } });

    // Add folder
    fireEvent.click(screen.getByRole('button', { name: /\+ Add Server Folder/i }));
    await waitFor(() => {
      expect(screen.getByText('Select Server Folder')).toBeDefined();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));

    await waitFor(() => {
      expect(screen.getByText('/media/docs')).toBeDefined();
    });

    const privateToggle = screen.getByLabelText(/Private Library/i);
    expect(screen.queryByPlaceholderText(/4-digit PIN/i)).toBeNull();

    fireEvent.click(privateToggle);

    const pinInput = screen.getByPlaceholderText(/4-digit PIN/i);
    expect(pinInput).toBeDefined();

    fireEvent.change(pinInput, { target: { value: '5678' } });

    const submitBtn = screen.getByRole('button', { name: 'Create Library' });
    expect(submitBtn).not.toBeDisabled();
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(api.createLibrary).toHaveBeenCalledWith({
        name: 'Secret Vault',
        paths: ['/media/docs'],
        media_type: 'movie',
        is_private: true,
        pin: '5678',
      });
    });
  });

  it('allows removing an extra path from an existing library card', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('/mnt/nas/movies')).toBeDefined();
    });

    // lib-1 has 2 paths: /media/movies and /mnt/nas/movies
    const removeNasBtn = screen.getByRole('button', { name: /Remove path \/mnt\/nas\/movies/i });
    expect(removeNasBtn).not.toBeDisabled();
    fireEvent.click(removeNasBtn);

    await waitFor(() => {
      expect(api.removeLibraryPath).toHaveBeenCalledWith('lib-1', '/mnt/nas/movies');
    });
  });

  it('disables delete path button with tooltip when library only has 1 path', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('/media/shows')).toBeDefined();
    });

    // lib-2 has only 1 path: /media/shows
    const removeShowsBtn = screen.getByRole('button', { name: /Remove path \/media\/shows/i });
    expect(removeShowsBtn).toBeDisabled();
    expect(removeShowsBtn).toHaveAttribute('title', 'At least one path is required');
  });

  it('allows adding an extra path to an existing library card via inline "+ Add Folder"', async () => {
    vi.spyOn(api, 'browseFilesystem').mockResolvedValueOnce({
      current_path: '/mnt/nas/shows',
      parent_path: '/mnt/nas',
      directories: [],
      shortcuts: [],
    });

    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('TV Series')).toBeDefined();
    });

    const addFolderBtns = screen.getAllByRole('button', { name: /\+ Add Folder/i });
    // Click Add Folder on TV Series card
    fireEvent.click(addFolderBtns[1]);

    await waitFor(() => {
      expect(api.browseFilesystem).toHaveBeenCalledWith('/media/shows');
      expect(screen.getByText('Select Server Folder')).toBeDefined();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });

    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));

    await waitFor(() => {
      expect(api.addLibraryPath).toHaveBeenCalledWith('lib-2', '/mnt/nas/shows');
    });
  });

  it('shows a warning status and returns early without calling API when folder is already part of the library', async () => {
    vi.spyOn(api, 'browseFilesystem').mockResolvedValueOnce({
      current_path: '/media/shows',
      parent_path: '/media',
      directories: [],
      shortcuts: [],
    });

    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('TV Series')).toBeDefined();
    });

    const addFolderBtns = screen.getAllByRole('button', { name: /\+ Add Folder/i });
    fireEvent.click(addFolderBtns[1]);

    await waitFor(() => {
      expect(screen.getByText('Select Server Folder')).toBeDefined();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });

    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));

    await waitFor(() => {
      expect(api.addLibraryPath).not.toHaveBeenCalled();
      expect(screen.getByText('This folder is already part of the library')).toBeDefined();
    });
  });

  it('renders amber Private badge with Lock icon on private library cards', async () => {
    vi.spyOn(api, 'getLibraries').mockResolvedValueOnce([
      ...mockLibraries,
      {
        id: 'lib-priv',
        name: 'Private Collection',
        path: '/media/private',
        paths: ['/media/private'],
        media_type: 'Movie',
        is_private: true,
        created_at: 1700000000,
      },
    ]);

    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Private Collection')).toBeDefined();
      expect(screen.getByText('Private')).toBeDefined();
    });
  });

  it('triggers on-demand library scan', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const scanButtons = screen.getAllByRole('button', { name: /Scan Now/i });
    fireEvent.click(scanButtons[0]);

    await waitFor(() => {
      expect(api.scanLibrary).toHaveBeenCalledWith('lib-1');
      expect(screen.getByText(/Detected 42 media files/i)).toBeDefined();
    });
  });

  it('switches to Server Configuration tab and displays default port 8492', async () => {
    render(<AdminDashboard />);

    const configTab = screen.getByRole('button', { name: /Server Configuration/i });
    fireEvent.click(configTab);

    await waitFor(() => {
      expect(screen.getByText(/Server & Pipeline Configuration/i)).toBeDefined();
      expect(screen.getByDisplayValue('8492')).toBeDefined();
    });

    const saveBtn = screen.getByRole('button', { name: /Save Configuration/i });
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(api.updateSystemConfig).toHaveBeenCalled();
      expect(screen.getByText(/Server configuration updated successfully/i)).toBeDefined();
    });
  });

  it('renders Server Name input in Server Configuration tab with loaded value', async () => {
    render(<AdminDashboard />);

    const configTab = screen.getByRole('button', { name: /Server Configuration/i });
    fireEvent.click(configTab);

    await waitFor(() => {
      expect(screen.getByText(/Server & Pipeline Configuration/i)).toBeInTheDocument();
      expect(screen.getByDisplayValue('Kadr Media Server')).toBeInTheDocument();
    });
  });

  it('updates Server Name and dispatches api.updateSystemConfig when saved', async () => {
    render(<AdminDashboard />);

    const configTab = screen.getByRole('button', { name: /Server Configuration/i });
    fireEvent.click(configTab);

    await waitFor(() => {
      expect(screen.getByDisplayValue('Kadr Media Server')).toBeInTheDocument();
    });

    const nameInput = screen.getByDisplayValue('Kadr Media Server');
    fireEvent.change(nameInput, { target: { value: 'Cinema Room' } });

    const saveBtn = screen.getByRole('button', { name: /Save Configuration/i });
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(api.updateSystemConfig).toHaveBeenCalledWith(
        expect.objectContaining({
          name: 'Cinema Room',
        })
      );
      expect(screen.getByText(/Server configuration updated successfully/i)).toBeInTheDocument();
    });
  });

  it('switches to User Profiles tab and displays existing profiles', async () => {
    render(<AdminDashboard />);

    const usersTab = screen.getByRole('button', { name: /User Profiles/i });
    fireEvent.click(usersTab);

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'admin' })).toBeDefined();
      expect(screen.getByRole('heading', { name: 'viewer' })).toBeDefined();
    });
  });

  it('forwards onCurrentUserUpdated from UsersPanel when admin edits their own profile', async () => {
    const updatedSelf: User = {
      id: 'u1',
      username: 'HeadAdmin',
      role: 'admin',
      has_pin: true,
      avatar_color: '#E50914',
    };
    vi.spyOn(api, 'updateUser').mockResolvedValueOnce({
      profile: updatedSelf,
      token: 'rotated-jwt',
      user: updatedSelf,
    });
    const onCurrentUserUpdated = vi.fn();

    render(
      <AdminDashboard
        currentUser={mockUsers[0]}
        onCurrentUserUpdated={onCurrentUserUpdated}
        initialTab="users"
      />
    );

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'admin' })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: 'Edit admin' }));
    fireEvent.change(screen.getByLabelText(/Profile Name/i), {
      target: { value: 'HeadAdmin' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(api.updateUser).toHaveBeenCalledWith('u1', { username: 'HeadAdmin' });
      expect(onCurrentUserUpdated).toHaveBeenCalledWith(updatedSelf);
      expect(screen.getByRole('heading', { name: 'HeadAdmin' })).toBeInTheDocument();
    });
  });

  it('renders all expanded media type options in Add Library modal and allows selecting anime', async () => {
    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeDefined();
    });

    const addBtn = screen.getByRole('button', { name: /Add Library/i });
    fireEvent.click(addBtn);

    expect(screen.getByRole('option', { name: /Movies \(Feature films\)/i })).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /TV Shows \(Episodic series\)/i })).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /Anime \(Anime series & films\)/i })).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /Music & Concerts \(Audio albums & live concerts\)/i })).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /Home Videos & Clips \(Personal recordings\)/i })).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /Audiobooks & Podcasts \(Spoken word content\)/i })).toBeInTheDocument();

    const select = screen.getByRole('combobox') as HTMLSelectElement;
    fireEvent.change(select, { target: { value: 'anime' } });
    expect(select.value).toBe('anime');
  });

  it('renders all 5 admin tabs and switches to Layout Studio and Telemetry', async () => {
    render(<AdminDashboard />);
    await waitFor(() => expect(screen.getByRole('button', { name: /Libraries/i })).toBeInTheDocument());
    expect(screen.getByRole('button', { name: /Users/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Layout Studio/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Telemetry/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Configuration/i })).toBeInTheDocument();

    // Switch to Layout Studio
    fireEvent.click(screen.getByRole('button', { name: /Layout Studio/i }));
    expect(await screen.findByText(/Declarative AST screen inspector/i)).toBeInTheDocument();

    // Switch to Telemetry
    fireEvent.click(screen.getByRole('button', { name: /Telemetry/i }));
    expect(await screen.findByText(/System Telemetry/i)).toBeInTheDocument();
  });

  it('renders initialTab when specified', async () => {
    render(<AdminDashboard initialTab="studio" />);
    expect(await screen.findByText(/Declarative AST screen inspector/i)).toBeInTheDocument();
  });

  it('calls onClose when close button is clicked', async () => {
    const handleClose = vi.fn();
    render(<AdminDashboard onClose={handleClose} />);
    await waitFor(() => expect(screen.getByRole('button', { name: /Libraries/i })).toBeInTheDocument());
    const closeBtn = screen.getByRole('button', { name: /Close Dashboard/i });
    fireEvent.click(closeBtn);
    expect(handleClose).toHaveBeenCalledTimes(1);
  });

  describe('Inline Library Rename', () => {
    it('renders edit button and toggles inline input with keyboard shortcuts', async () => {
      vi.spyOn(api, 'updateLibrary').mockImplementation(async (id, payload) => ({
        ...mockLibraries[0],
        id,
        name: payload.name,
      }));

      render(<AdminDashboard />);

      await waitFor(() => {
        expect(screen.getByText('Featured Movies')).toBeInTheDocument();
      });

      // Find edit button for first library
      const editBtn = screen.getAllByRole('button', { name: /edit library name/i })[0];
      expect(editBtn).toBeInTheDocument();

      // Click to enter inline edit mode
      fireEvent.click(editBtn);

      const input = screen.getByDisplayValue('Featured Movies');
      expect(input).toBeInTheDocument();
      expect(input).toHaveAttribute('aria-label', 'Library name');

      // Cancel with Escape
      fireEvent.keyDown(input, { key: 'Escape', code: 'Escape' });
      expect(screen.queryByDisplayValue('Featured Movies')).not.toBeInTheDocument();
      expect(screen.getByText('Featured Movies')).toBeInTheDocument();
      expect(api.updateLibrary).not.toHaveBeenCalled();

      // Re-enter and save with Enter
      fireEvent.click(screen.getAllByRole('button', { name: /edit library name/i })[0]);
      const editInput = screen.getByDisplayValue('Featured Movies');
      fireEvent.change(editInput, { target: { value: 'Blockbuster Cinema' } });
      fireEvent.keyDown(editInput, { key: 'Enter', code: 'Enter' });

      await waitFor(() => {
        expect(api.updateLibrary).toHaveBeenCalledWith('lib-1', { name: 'Blockbuster Cinema' });
        expect(screen.getByText('Blockbuster Cinema')).toBeInTheDocument();
      });
    });

    it('saves library name when clicking the save check button', async () => {
      vi.spyOn(api, 'updateLibrary').mockImplementation(async (id, payload) => ({
        ...mockLibraries[0],
        id,
        name: payload.name,
      }));

      const onLibrariesChange = vi.fn();
      render(<AdminDashboard onLibrariesChange={onLibrariesChange} />);

      await waitFor(() => {
        expect(screen.getByText('Featured Movies')).toBeInTheDocument();
      });

      fireEvent.click(screen.getAllByRole('button', { name: /edit library name/i })[0]);
      const editInput = screen.getByDisplayValue('Featured Movies');
      fireEvent.change(editInput, { target: { value: 'Criterion Collection' } });

      const saveBtn = screen.getByRole('button', { name: /save library name/i });
      fireEvent.click(saveBtn);

      await waitFor(() => {
        expect(api.updateLibrary).toHaveBeenCalledWith('lib-1', { name: 'Criterion Collection' });
        expect(screen.getByText('Criterion Collection')).toBeInTheDocument();
        expect(onLibrariesChange).toHaveBeenCalled();
      });
    });
  });

  it('shows the Plugins tab and renders the plugins panel', async () => {
    vi.spyOn(api, 'getPluginSettings').mockResolvedValue({
      enabled: false,
      resolve_timeout_secs: 5,
      allow_private_proxy: false,
    });
    render(<AdminDashboard />);
    await waitFor(() => expect(screen.getByText('Featured Movies')).toBeDefined());

    fireEvent.click(screen.getByRole('button', { name: /^Plugins$/i }));
    await waitFor(() =>
      expect(screen.getByRole('switch', { name: /Enable plugins/i })).toBeDefined()
    );
    expect(api.getPluginSettings).toHaveBeenCalled();
  });

  it('loads users via api.getAdminUsers when available and passes libraries to UsersPanel', async () => {
    const adminUsers: User[] = [
      {
        id: 'u1',
        username: 'admin',
        role: 'admin',
        has_pin: true,
        library_access_mode: 'all',
        allowed_library_ids: [],
      },
      {
        id: 'u2',
        username: 'viewer',
        role: 'standard',
        has_pin: false,
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-1'],
      },
    ];
    const getAdminUsersSpy = vi
      .spyOn(api, 'getAdminUsers')
      .mockResolvedValueOnce(adminUsers);

    render(<AdminDashboard initialTab="users" />);

    await waitFor(() => {
      expect(getAdminUsersSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText('1 Library')).toBeInTheDocument();
    });

    // Open Add User Profile -> Selected Libraries Only -> verify libraries passed from AdminDashboard
    fireEvent.click(screen.getByRole('button', { name: /Add User Profile/i }));
    fireEvent.click(screen.getByRole('button', { name: /Selected Libraries Only/i }));
    expect(screen.getByRole('checkbox', { name: 'Featured Movies' })).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: 'TV Series' })).toBeInTheDocument();
  });

  it('falls back to api.getProfiles when api.getAdminUsers is absent on partial test mocks', async () => {
    const origDesc = Object.getOwnPropertyDescriptor(
      Object.getPrototypeOf(api),
      'getAdminUsers'
    );
    Object.defineProperty(api, 'getAdminUsers', {
      value: undefined,
      configurable: true,
      writable: true,
    });
    try {
      render(<AdminDashboard initialTab="users" />);
      await waitFor(() => {
        expect(api.getProfiles).toHaveBeenCalled();
        expect(screen.getByRole('heading', { name: 'viewer' })).toBeInTheDocument();
      });
    } finally {
      delete (api as unknown as Record<string, unknown>).getAdminUsers;
      if (origDesc) {
        Object.defineProperty(Object.getPrototypeOf(api), 'getAdminUsers', origDesc);
      }
    }
  });

  it('does NOT fall back to public api.getProfiles when api.getAdminUsers rejects', async () => {
    const getAdminUsersSpy = vi
      .spyOn(api, 'getAdminUsers')
      .mockRejectedValueOnce(new Error('HTTP 500: Internal Server Error'));
    const getProfilesSpy = vi.spyOn(api, 'getProfiles');

    render(<AdminDashboard initialTab="users" />);

    await waitFor(() => {
      expect(getAdminUsersSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/User Profiles \(0\)/i)).toBeInTheDocument();
    });

    expect(getProfilesSpy).not.toHaveBeenCalled();
    expect(screen.queryByRole('heading', { name: 'viewer' })).not.toBeInTheDocument();
  });

  it('falls back to api.getProfiles when an unconfigured test spy for api.getAdminUsers returns undefined synchronously', async () => {
    vi.spyOn(api, 'getAdminUsers').mockReturnValueOnce(
      undefined as unknown as Promise<User[]>
    );

    render(<AdminDashboard initialTab="users" />);

    await waitFor(() => {
      expect(api.getProfiles).toHaveBeenCalledTimes(1);
      expect(screen.getByRole('heading', { name: 'viewer' })).toBeInTheDocument();
    });
  });

  it('prunes deleted library IDs from users.allowed_library_ids when handleDeleteLibrary succeeds', async () => {
    const restrictedUsers: User[] = [
      {
        id: 'u1',
        username: 'admin',
        role: 'admin',
        has_pin: true,
        library_access_mode: 'all',
        allowed_library_ids: [],
      },
      {
        id: 'u2',
        username: 'kids',
        role: 'standard',
        has_pin: false,
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-1'],
      },
    ];
    vi.spyOn(api, 'getAdminUsers').mockResolvedValueOnce(restrictedUsers);
    vi.spyOn(window, 'confirm').mockReturnValueOnce(true);

    render(<AdminDashboard />);

    await waitFor(() => {
      expect(screen.getByText('Featured Movies')).toBeInTheDocument();
    });

    // Delete Featured Movies (lib-1)
    const removeLibraryButtons = screen.getAllByTitle('Remove library');
    fireEvent.click(removeLibraryButtons[0]);

    await waitFor(() => {
      expect(api.deleteLibrary).toHaveBeenCalledWith('lib-1');
      expect(screen.queryByText('Featured Movies')).not.toBeInTheDocument();
    });

    // Switch to User Profiles tab -> kids's sole permitted library (lib-1) was pruned -> "No Libraries"
    fireEvent.click(screen.getByRole('button', { name: /User Profiles/i }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'kids' })).toBeInTheDocument();
      expect(screen.getByText('No Libraries')).toBeInTheDocument();
      expect(screen.queryByText('1 Library')).not.toBeInTheDocument();
    });

    // Open Edit modal -> "0 of 1 selected" (only TV Series remains)
    fireEvent.click(screen.getByRole('button', { name: 'Edit kids' }));
    expect(screen.getByText('0 of 1 selected')).toBeInTheDocument();
  });

  it('preserves restricted user library count and grants when api.getLibraries rejects transiently', async () => {
    const restrictedUsers: User[] = [
      {
        id: 'u1',
        username: 'admin',
        role: 'admin',
        has_pin: true,
        library_access_mode: 'all',
        allowed_library_ids: [],
      },
      {
        id: 'u2',
        username: 'kids',
        role: 'standard',
        has_pin: false,
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids'],
      },
    ];
    vi.spyOn(api, 'getLibraries').mockRejectedValueOnce(new Error('HTTP 503: Service Unavailable'));
    vi.spyOn(api, 'getAdminUsers').mockResolvedValueOnce(restrictedUsers);
    const updateUserSpy = vi.spyOn(api, 'updateUser').mockResolvedValueOnce({
      profile: {
        ...restrictedUsers[1],
        username: 'KidsUpdated',
      },
    });

    render(<AdminDashboard initialTab="users" />);

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'kids' })).toBeInTheDocument();
      expect(screen.getByText('1 Library')).toBeInTheDocument();
    });
    expect(screen.queryByText('No Libraries')).not.toBeInTheDocument();

    // Edit user's name while libraries failed to load -> must NOT wipe allowed_library_ids
    fireEvent.click(screen.getByRole('button', { name: 'Edit kids' }));
    expect(screen.getByText('1 selected')).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/Profile Name/i), {
      target: { value: 'KidsUpdated' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateUserSpy).toHaveBeenCalledTimes(1);
      expect(updateUserSpy).toHaveBeenCalledWith('u2', { username: 'KidsUpdated' });
      expect(screen.getByRole('heading', { name: 'KidsUpdated' })).toBeInTheDocument();
      expect(screen.getByText('1 Library')).toBeInTheDocument();
    });
  });

  it('shows the Subtitles tab right after Metadata & TMDb and renders SubtitleSettingsPanel', async () => {
    vi.spyOn(api, 'getSubtitleSettings').mockResolvedValue({
      preferred_languages: ['en', 'ar'],
      hearing_impaired: 'prefer',
      opensubtitles: {
        enabled: true,
        api_key_configured: true,
        api_key_hint: '••••9012',
      },
      subdl: {
        enabled: false,
        api_key_configured: false,
        api_key_hint: null,
      },
    });

    render(<AdminDashboard />);
    await waitFor(() => expect(screen.getByText('Featured Movies')).toBeInTheDocument());

    const metadataTab = screen.getByRole('button', { name: /Metadata & TMDb/i });
    const subtitlesTab = screen.getByRole('button', { name: /^Subtitles$/i });
    expect(metadataTab.nextElementSibling).toBe(subtitlesTab);

    fireEvent.click(subtitlesTab);

    await waitFor(() => {
      expect(api.getSubtitleSettings).toHaveBeenCalled();
      expect(
        screen.getByRole('heading', { name: /Online Subtitle Providers & Defaults/i })
      ).toBeInTheDocument();
      expect(screen.getByDisplayValue('en, ar')).toBeInTheDocument();
      expect(screen.getByText('Configured (••••9012)')).toBeInTheDocument();
    });
  });

  it('renders MaintenancePanel (Database Backups & Restore and Orphan Cache Cleanup) inside Server Configuration tab', async () => {
    render(<AdminDashboard />);
    await waitFor(() => expect(screen.getByText('Featured Movies')).toBeInTheDocument());

    fireEvent.click(screen.getByRole('button', { name: /Server Configuration/i }));

    await waitFor(() => {
      expect(
        screen.getByRole('heading', { name: /Server & Pipeline Configuration/i })
      ).toBeInTheDocument();
      expect(
        screen.getByRole('heading', { name: /Database Backups & Restore/i })
      ).toBeInTheDocument();
      expect(
        screen.getByRole('heading', { name: /Storage Footprint & Orphan Cache Cleanup/i })
      ).toBeInTheDocument();
      expect(api.getMaintenanceStatus).toHaveBeenCalled();
    });
  });
});


