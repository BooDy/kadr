import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import App from './App';
import { api, ApiError } from './api/client';
import {
  canNavigateBackInTab,
  resetHistoryTrackingForTests,
} from './router';

describe('App Shell', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    window.history.replaceState({ __kadrIdx: 0 }, '', '/');
    resetHistoryTrackingForTests();
    vi.restoreAllMocks();
  });

  it('renders KADR brand and streamlined navigation items without legacy tabs', async () => {
    api.setUser({ id: 'user-1', username: 'testuser', role: 'standard' });
    api.setToken('test-token');

    const mockLibraries = [
      {
        id: 'lib-1',
        name: '4K Cinema',
        path: '/media/cinema',
        media_type: 'movie',
        is_private: false,
        created_at: 1700000000,
      },
      {
        id: 'lib-2',
        name: 'Anime Hub',
        path: '/media/anime',
        media_type: 'anime',
        is_private: false,
        created_at: 1700000000,
      },
    ];
    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries as any);

    render(<App />);
    expect(screen.getByText('KADR')).toBeDefined();
    expect(screen.getByRole('link', { name: /^home$/i })).toHaveAttribute('href', '/');

    // Verify active libraries are rendered in navigation as deep-link anchors
    await waitFor(() => {
      expect(screen.getByRole('link', { name: /4K Cinema/i })).toHaveAttribute('href', '/libraries/lib-1');
      expect(screen.getByRole('link', { name: /Anime Hub/i })).toHaveAttribute('href', '/libraries/lib-2');
    });

    // Verify legacy hardcoded tabs are absent from navigation while Personal Studio is available
    expect(screen.queryByRole('link', { name: /^movies$/i })).toBeNull();
    expect(screen.queryByRole('link', { name: /^shows$/i })).toBeNull();
    expect(screen.getByRole('link', { name: /^studio$/i })).toHaveAttribute('href', '/studio');
    expect(screen.queryByRole('link', { name: /^telemetry$/i })).toBeNull();
  });

  it('shows ProfileSelect when no user is logged in', async () => {
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce([
      { id: 'admin-1', username: 'admin', role: 'admin', has_pin: true },
    ]);

    render(<App />);
    expect(screen.getByText(/Who's watching\?/i)).toBeDefined();
    await waitFor(() => expect(screen.getByText('admin')).toBeDefined());
  });

  it('clears stale credentials, renders SetupWizard when discovery reports setup_completed: false, and transitions to Home on completion', async () => {
    api.setUser({ id: 'stale-admin', username: 'GhostAdmin', role: 'admin' });
    api.setToken('stale-jwt-token');
    api.storeUnlockToken('lib-old', 'stale-unlock');

    vi.spyOn(api, 'getDiscoveryInfo').mockResolvedValueOnce({
      app: 'kadr',
      server_id: '550e8400-e29b-41d4-a716-446655440000',
      name: 'Fresh Kadr',
      version: '0.5.0',
      protocol_version: 1,
      port: 8492,
      setup_completed: false,
      status: 'online',
    });

    vi.spyOn(api, 'completeSetup').mockImplementation(async (payload) => {
      const res = {
        token: 'fresh-setup-jwt',
        user: {
          id: 'admin-fresh-1',
          username: payload.username,
          role: 'admin' as const,
          has_pin: true,
        },
        server_name: payload.server_name || 'Fresh Kadr',
      };
      api.setToken(res.token);
      api.setUser(res.user);
      return res;
    });

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'carousel',
          id: 'welcome-row',
          title: 'Recently Added Cinema',
          binding: { macro_type: 'recently_added', limit: 10 },
          items: [{ id: 1, title: 'Arrival', media_type: 'movie' }],
        },
      ],
    });

    render(<App />);

    // Stale credentials must be wiped and SetupWizard Step 1 rendered with discovery server name
    await waitFor(() => {
      expect(screen.getByLabelText(/Server Name/i)).toHaveValue('Fresh Kadr');
    });
    expect(api.getToken()).toBeNull();
    expect(api.getUser()).toBeNull();
    expect(api.getUnlockedLibraryIds()).toEqual([]);
    expect(screen.queryByText('GhostAdmin')).toBeNull();

    // Complete Step 1 -> SetupWizard must stay mounted on Step 2 even after token is written
    fireEvent.change(screen.getByLabelText(/Administrator Name/i), {
      target: { value: 'Boody' },
    });
    fireEvent.change(screen.getByLabelText(/4-Digit Admin PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /First Media Library/i })).toBeInTheDocument();
    });

    // Skip Step 2 -> App transitions into authenticated Home view
    fireEvent.click(screen.getByRole('button', { name: /Skip for now/i }));

    await waitFor(() => {
      expect(screen.queryByRole('heading', { name: /First Media Library/i })).toBeNull();
      expect(screen.getByText('Boody')).toBeInTheDocument();
      expect(screen.getByText('Recently Added Cinema')).toBeInTheDocument();
    });
  });

  it('enters setup mode from Switch Profile modal when server has zero profiles and falls back cleanly to ProfileSelect on 409 SETUP_ALREADY_COMPLETED', async () => {
    api.setUser({ id: 'stale-admin', username: 'GhostAdmin', role: 'admin' });
    api.setToken('stale-jwt-token');
    api.storeUnlockToken('lib-old', 'stale-unlock');

    // Discovery fails offline/transiently on boot, then user opens Switch Profile after DB reset
    vi.spyOn(api, 'getDiscoveryInfo').mockRejectedValueOnce(new Error('transient error'));
    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getProfiles')
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([
        { id: 'admin-real', username: 'RealAdmin', role: 'admin', has_pin: true },
      ]);
    vi.spyOn(api, 'completeSetup').mockRejectedValueOnce(
      new ApiError(409, 'Setup already completed', { code: 'SETUP_ALREADY_COMPLETED' }, 'SETUP_ALREADY_COMPLETED')
    );

    render(<App />);
    expect(screen.getByText('GhostAdmin')).toBeInTheDocument();

    fireEvent.click(screen.getByTitle('Switch Profile'));

    // Empty profiles list inside Switch Profile modal triggers enterSetupMode():
    // clears token, user, unlocked tokens, closes modal, and renders SetupWizard
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /Welcome to Kadr/i })).toBeInTheDocument();
    });
    expect(api.getToken()).toBeNull();
    expect(api.getUser()).toBeNull();
    expect(api.getUnlockedLibraryIds()).toEqual([]);
    expect(screen.queryByText('GhostAdmin')).toBeNull();

    // Another tab wins setup -> 409 triggers onAlreadyConfigured -> transitions cleanly to ProfileSelect
    fireEvent.change(screen.getByLabelText(/4-Digit Admin PIN/i), {
      target: { value: '2468' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm PIN/i), {
      target: { value: '2468' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    await waitFor(() => {
      expect(screen.getByText(/Who's watching\?/i)).toBeInTheDocument();
      expect(screen.getByText('RealAdmin')).toBeInTheDocument();
    });
  });

  it('navigates between views when user is authenticated', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    const mockLibraries = [
      {
        id: 'lib-movies',
        name: 'Action Movies',
        path: '/media/action',
        media_type: 'movie',
        is_private: false,
        created_at: 1700000000,
      },
    ];
    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries as any);
    vi.spyOn(api, 'getSystemConfig').mockResolvedValue({
      name: 'Kadr Media Server',
      host: '0.0.0.0',
      port: 8080,
      data_dir: '/data',
      database_path: '/data/kadr.db',
      max_readers: 4,
      debounce_millis: 500,
      use_ffprobe: true,
    });
    vi.spyOn(api, 'getAdminUsers').mockResolvedValue([
      { id: 'admin-1', username: 'admin', role: 'admin' },
    ]);
    vi.spyOn(api, 'getProfiles').mockResolvedValue([
      { id: 'admin-1', username: 'admin', role: 'admin' },
    ]);

    vi.spyOn(api, 'getScreen').mockImplementation(async (screenId: string) => {
      if (screenId === 'home') {
        return {
          id: 'home',
          title: 'Home',
          widgets: [
            {
              type: 'carousel',
              id: 'cw',
              title: 'Continue Watching',
              binding: { macro_type: 'continue_watching', limit: 10 },
              items: [{ id: 1, title: 'Movie 1', media_type: 'movie' }],
            },
          ],
        };
      }
      if (screenId === 'lib-movies') {
        return {
          id: 'lib-movies',
          title: 'Action Movies',
          widgets: [
            {
              type: 'grid',
              id: 'all_action',
              title: 'All Action Movies',
              columns: 6,
              binding: { macro_type: 'top_rated', limit: 20 },
              items: [{ id: 2, title: 'Movie 2', media_type: 'movie' }],
            },
          ],
        };
      }
      throw new Error('Not found: ' + screenId);
    });

    render(<App />);
    await waitFor(() => expect(screen.getByText('Continue Watching')).toBeDefined());

    // Dynamic library link is present and navigates to the library screen
    await waitFor(() => expect(screen.getByRole('link', { name: /Action Movies/i })).toBeDefined());
    fireEvent.click(screen.getByRole('link', { name: /Action Movies/i }));
    await waitFor(() => expect(screen.getByText('All Action Movies')).toBeDefined());
    expect(window.location.pathname).toBe('/libraries/lib-movies');

    // Admin link is present for admin users and navigates to Admin view
    const adminBtn = screen.getByRole('link', { name: /^admin$/i });
    expect(adminBtn).toHaveAttribute('href', '/admin');
    fireEvent.click(adminBtn);
    await waitFor(() => expect(screen.getByText(/Administration & Settings/i)).toBeDefined());
    expect(window.location.pathname).toBe('/admin');

    // Navigate back to Home
    fireEvent.click(screen.getByRole('link', { name: /^home$/i }));
    await waitFor(() => expect(screen.getByText('Continue Watching')).toBeDefined());
    expect(window.location.pathname).toBe('/');

    // Confirm Movies, Shows, and Telemetry links do not exist in top nav while Studio is present
    expect(screen.queryByRole('link', { name: /^movies$/i })).toBeNull();
    expect(screen.queryByRole('link', { name: /^shows$/i })).toBeNull();
    expect(screen.getByRole('link', { name: /^studio$/i })).toBeDefined();
    expect(screen.queryByRole('link', { name: /^telemetry$/i })).toBeNull();
  });

  it('renders dynamic media type icons for libraries and conditionally displays Admin tab', async () => {
    api.setUser({ id: 'user-standard', username: 'viewer', role: 'standard' });
    api.setToken('test-token');

    const diverseLibraries = [
      { id: 'lib-film', name: 'Cinema', path: '/p1', media_type: 'movie', is_private: false, created_at: 100 },
      { id: 'lib-tv', name: 'Series', path: '/p2', media_type: 'show', is_private: false, created_at: 100 },
      { id: 'lib-anime', name: 'Anime Zone', path: '/p3', media_type: 'anime', is_private: false, created_at: 100 },
      { id: 'lib-music', name: 'Tunes', path: '/p4', media_type: 'music', is_private: false, created_at: 100 },
      { id: 'lib-videos', name: 'Home Clips', path: '/p5', media_type: 'home_videos', is_private: false, created_at: 100 },
      { id: 'lib-audiobooks', name: 'Stories', path: '/p6', media_type: 'audiobook', is_private: false, created_at: 100 },
      { id: 'lib-other', name: 'Documents', path: '/p7', media_type: 'other', is_private: false, created_at: 100 },
    ];
    vi.spyOn(api, 'getLibraries').mockResolvedValue(diverseLibraries as any);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByRole('link', { name: /Cinema/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Series/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Anime Zone/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Tunes/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Home Clips/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Stories/i })).toBeDefined();
      expect(screen.getByRole('link', { name: /Documents/i })).toBeDefined();
    });

    // For standard user, Admin link should not exist
    expect(screen.queryByRole('link', { name: /^admin$/i })).toBeNull();
  });

  it('navigates to player placeholder when onPlayItem is triggered', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'hero_banner',
          id: 'spotlight',
          binding: { macro_type: 'spotlight_item', limit: 1 },
          data: {
            id: 999,
            title: 'Sample Film',
            media_type: 'movie',
          },
        },
      ],
    });

    render(<App />);
    await waitFor(() => expect(screen.getByText('Sample Film')).toBeInTheDocument());

    fireEvent.click(screen.getByRole('link', { name: /play now/i }));

    await waitFor(() => {
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
      expect(screen.getByText(/Now playing item #999/i)).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /back to browse/i }));
    await waitFor(() => {
      expect(screen.queryByText(/Cinema Player/i)).not.toBeInTheDocument();
      expect(screen.queryByText(/Now playing item #999/i)).not.toBeInTheDocument();
      expect(screen.getByText('Sample Film')).toBeInTheDocument();
    });
  });

  it('shows active user avatar in header with Switch Profile menu and opens switch profile modal', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce([
      { id: 'admin-1', username: 'admin', role: 'admin', has_pin: true },
    ]);

    render(<App />);
    expect(screen.getByText('admin')).toBeDefined();
    expect(screen.getByText('ADMIN')).toBeDefined();

    const switchBtn = screen.getByTitle('Switch Profile');
    expect(switchBtn).toBeDefined();

    fireEvent.click(switchBtn);

    // Profile selector should be opened in modal with active user indicator
    await waitFor(() => {
      expect(screen.getByText('Active')).toBeDefined();
    });

    // Close/Cancel switch profile modal
    const cancelBtn = screen.getByRole('button', { name: /cancel/i });
    fireEvent.click(cancelBtn);
    expect(screen.queryByText('Active')).toBeNull();
  });

  it('logs out when sign out is clicked and returns to ProfileSelect', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce([
      { id: 'admin-1', username: 'admin', role: 'admin', has_pin: true },
    ]);

    render(<App />);
    expect(screen.getByText('admin')).toBeDefined();

    const signOutBtn = screen.getByTitle('Sign out');
    fireEvent.click(signOutBtn);

    expect(api.getToken()).toBeNull();
    expect(api.getUser()).toBeNull();

    // Now unauthenticated: ProfileSelect is shown
    await waitFor(() => expect(screen.getByText(/Who's watching\?/i)).toBeDefined());
  });

  it('triggers PIN keypad prompt when clicking a locked private library', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    const mockLibraries = [
      {
        id: 'lib-vault',
        name: 'Private Vault',
        path: '/media/vault',
        media_type: 'Movie' as const,
        is_private: true,
        created_at: 1700000000,
      },
    ];

    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [],
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByRole('link', { name: /Private Vault/i })).toBeDefined();
    });

    fireEvent.click(screen.getByRole('link', { name: /Private Vault/i }));

    await waitFor(() => {
      expect(screen.getByText(/Unlock Private Vault/i)).toBeDefined();
    });
  });

  it('unlocks private library with PIN, saves token to session storage, and displays library contents', async () => {
    sessionStorage.clear();
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    const mockLibraries = [
      {
        id: 'lib-vault',
        name: 'Private Vault',
        path: '/media/vault',
        media_type: 'Movie' as const,
        is_private: true,
        created_at: 1700000000,
      },
    ];

    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries);
    vi.spyOn(api, 'unlockLibrary').mockResolvedValue({
      library_id: 'lib-vault',
      token: 'vault-unlock-token-123',
      expires_at: 1800000000,
    });
    vi.spyOn(api, 'getScreen').mockImplementation(async (screenId) => {
      if (screenId === 'lib-vault') {
        return {
          id: 'lib-vault',
          title: 'Vault Movies',
          widgets: [
            {
              type: 'carousel',
              id: 'vault_cw',
              title: 'Vault Items',
              binding: { macro_type: 'recently_added', limit: 10 },
              items: [{ id: 501, title: 'Secret Film', media_type: 'movie' }],
            },
          ],
        };
      }
      return { id: 'home', title: 'Home', widgets: [] };
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByRole('link', { name: /Private Vault/i })).toBeDefined();
    });

    fireEvent.click(screen.getByRole('link', { name: /Private Vault/i }));

    await waitFor(() => {
      expect(screen.getByText(/Unlock Private Vault/i)).toBeDefined();
    });

    // Enter 4 digits (1, 2, 3, 4)
    fireEvent.click(screen.getByRole('button', { name: '1' }));
    fireEvent.click(screen.getByRole('button', { name: '2' }));
    fireEvent.click(screen.getByRole('button', { name: '3' }));
    fireEvent.click(screen.getByRole('button', { name: '4' }));

    await waitFor(() => {
      expect(api.unlockLibrary).toHaveBeenCalledWith('lib-vault', '1234');
      expect(screen.getByText('Vault Items')).toBeDefined();
    });

    // Verify sessionStorage has saved token under kadr_unlocked_libraries
    const stored = sessionStorage.getItem('kadr_unlocked_libraries');
    expect(stored).toBeTruthy();
    expect(stored).toContain('vault-unlock-token-123');
  });

  it('navigates directly to folder in unlocked library when Browse Folder is triggered from item details on Home', async () => {
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    const mockLibraries = [
      {
        id: 'lib-movies',
        name: 'Movies',
        path: '/media/movies',
        media_type: 'movie',
        is_private: false,
        created_at: 1700000000,
      },
    ];

    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries as any);
    vi.spyOn(api, 'getScreen').mockImplementation(async (screenId) => {
      if (screenId === 'home') {
        return {
          id: 'home',
          title: 'Home',
          widgets: [
            {
              type: 'hero_banner',
              id: 'spotlight',
              binding: { macro_type: 'spotlight_item', limit: 1 },
              data: { id: 101, title: 'Inception', media_type: 'movie' },
            },
          ],
        };
      }
      return { id: screenId, title: 'Library', widgets: [] };
    });

    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 101, title: 'Inception', media_type: 'movie' },
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/101',
      library_id: 'lib-movies',
      folder_path: 'Sci-Fi/Inception (2010)',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);

    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders').mockResolvedValue({
      library_id: 'lib-movies',
      library_name: 'Movies',
      current_path: 'Sci-Fi/Inception (2010)',
      parent_path: 'Sci-Fi',
      breadcrumbs: [{ name: 'Inception (2010)', path: 'Sci-Fi/Inception (2010)' }],
      directories: [],
      items: [],
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Inception')).toBeInTheDocument();
    });

    // Click "More Info" on Spotlight hero to open details modal
    fireEvent.click(screen.getByRole('link', { name: /more info/i }));

    // Browse Folder button should appear
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /browse folder/i })).toBeInTheDocument();
    });

    // Click Browse Folder
    fireEvent.click(screen.getByRole('button', { name: /browse folder/i }));

    // Should switch to Movies library in folders mode and request the subfolder
    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenCalledWith('lib-movies', 'Sci-Fi/Inception (2010)');
    });
  });

  it('prompts PIN and navigates to target folder after unlock when Browse Folder is triggered for private locked library', async () => {
    sessionStorage.clear();
    api.setUser({ id: 'admin-1', username: 'admin', role: 'admin' });
    api.setToken('test-jwt');

    const mockLibraries = [
      {
        id: 'lib-vault',
        name: 'Private Vault',
        path: '/media/vault',
        media_type: 'movie',
        is_private: true,
        created_at: 1700000000,
      },
    ];

    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries as any);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'hero_banner',
          id: 'spotlight',
          binding: { macro_type: 'spotlight_item', limit: 1 },
          data: { id: 999, title: 'Secret Doc', media_type: 'movie' },
        },
      ],
    });

    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 999, title: 'Secret Doc', media_type: 'movie' },
      genres: ['Doc'],
      stream_url: '/api/v1/stream/999',
      library_id: 'lib-vault',
      folder_path: 'Classified/2026',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);

    vi.spyOn(api, 'unlockLibrary').mockResolvedValue({
      library_id: 'lib-vault',
      token: 'vault-token-xyz',
      expires_at: 1800000000,
    });

    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders').mockResolvedValue({
      library_id: 'lib-vault',
      library_name: 'Private Vault',
      current_path: 'Classified/2026',
      parent_path: 'Classified',
      breadcrumbs: [{ name: '2026', path: 'Classified/2026' }],
      directories: [],
      items: [],
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Secret Doc')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('link', { name: /more info/i }));

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /browse folder/i })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /browse folder/i }));

    // PIN keypad prompt should appear
    await waitFor(() => {
      expect(screen.getByText(/Unlock Private Vault/i)).toBeInTheDocument();
    });

    // Enter PIN: 1, 2, 3, 4
    fireEvent.click(screen.getByRole('button', { name: '1' }));
    fireEvent.click(screen.getByRole('button', { name: '2' }));
    fireEvent.click(screen.getByRole('button', { name: '3' }));
    fireEvent.click(screen.getByRole('button', { name: '4' }));

    // Upon unlocking, should navigate directly to the folder
    await waitFor(() => {
      expect(api.unlockLibrary).toHaveBeenCalledWith('lib-vault', '1234');
      expect(getFoldersSpy).toHaveBeenCalledWith('lib-vault', 'Classified/2026');
    });
  });

  it('shows Playlists tab for standard users, launches queue playback, and returns to playlist detail on close', async () => {
    api.setUser({ id: 'u-std', username: 'viewer', role: 'standard' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getPlaylists').mockResolvedValue({
      playlists: [
        {
          id: 'pl-99',
          name: 'Road Trip Queue',
          owner_user_id: 'u-std',
          owner_username: 'viewer',
          is_public: false,
          is_editable: true,
          visible_item_count: 2,
          locked_item_count: 0,
          total_duration_seconds: 7200,
          cover_poster_urls: [],
          created_at: 100,
          updated_at: 200,
        },
      ],
    });
    vi.spyOn(api, 'getPlaylist').mockResolvedValue({
      summary: {
        id: 'pl-99',
        name: 'Road Trip Queue',
        owner_user_id: 'u-std',
        owner_username: 'viewer',
        is_public: false,
        is_editable: true,
        visible_item_count: 2,
        locked_item_count: 0,
        total_duration_seconds: 7200,
        cover_poster_urls: [],
        created_at: 100,
        updated_at: 200,
      },
      items: [
        {
          position: 0,
          added_at: 101,
          duration_seconds: 3600,
          card: { id: 501, title: 'First Movie', media_type: 'movie' },
        },
        {
          position: 1,
          added_at: 102,
          duration_seconds: 3600,
          card: { id: 502, title: 'Second Movie', media_type: 'movie' },
        },
      ],
    });
    vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-501',
      media_item_id: 501,
      duration_seconds: 3600,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-std',
      media_item_id: 501,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 501, title: 'First Movie', media_type: 'movie' },
      genres: [],
      stream_url: '/api/v1/stream/501',
    });

    render(<App />);

    const playlistsTab = screen.getByRole('link', { name: /^Playlists$/i });
    expect(playlistsTab).toHaveAttribute('href', '/playlists');
    fireEvent.click(playlistsTab);

    await waitFor(() => expect(screen.getByText('Road Trip Queue')).toBeInTheDocument());
    fireEvent.click(screen.getByText('Road Trip Queue'));

    await waitFor(() => expect(screen.getByText('First Movie')).toBeInTheDocument());
    fireEvent.click(screen.getByRole('button', { name: /Play All/i }));

    await waitFor(() => {
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
      expect(screen.getByText('1 / 2')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Back to Playlist/i }));

    // Restores exact PlaylistDetailView instead of resetting to Home
    await waitFor(() => {
      expect(screen.getByText('First Movie')).toBeInTheDocument();
      expect(screen.getByRole('link', { name: /All Playlists/i })).toHaveAttribute('href', '/playlists');
    });
  });

  it('restores the previous library view when closing CinemaPlayer launched from a library screen', async () => {
    api.setUser({ id: 'u-std', username: 'viewer', role: 'standard' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([
      {
        id: 'lib-scifi',
        name: 'Sci-Fi Vault',
        path: '/media/scifi',
        media_type: 'movie',
        is_private: false,
        created_at: 1700000000,
      },
    ] as any);
    vi.spyOn(api, 'getScreen').mockImplementation(async (screenId: string) => {
      if (screenId === 'lib-scifi') {
        return {
          id: 'lib-scifi',
          title: 'Sci-Fi Vault',
          widgets: [
            {
              type: 'hero_banner',
              id: 'lib-hero',
              binding: { macro_type: 'spotlight_item', limit: 1 },
              data: { id: 777, title: 'Dune: Part Two', media_type: 'movie' },
            },
          ],
        };
      }
      return { id: 'home', title: 'Home', widgets: [] };
    });

    render(<App />);

    await waitFor(() => expect(screen.getByRole('link', { name: /Sci-Fi Vault/i })).toBeInTheDocument());
    fireEvent.click(screen.getByRole('link', { name: /Sci-Fi Vault/i }));

    await waitFor(() => expect(screen.getByText('Dune: Part Two')).toBeInTheDocument());
    fireEvent.click(screen.getByRole('link', { name: /Play Now/i }));

    await waitFor(() => expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument());
    fireEvent.click(screen.getByRole('button', { name: /Back to Browse/i }));

    await waitFor(() => expect(screen.getByText('Dune: Part Two')).toBeInTheDocument());
  });

  it('opens GlobalSearchModal via Search button, Ctrl+K, Cmd+K, and /, ignores / inside editable elements, and opens ItemDetailsModal on selection', async () => {
    api.setUser({ id: 'u-std', username: 'viewer', role: 'standard' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'search').mockResolvedValue({
      query: 'Cairo',
      total: 1,
      items: [
        {
          id: 404,
          library_id: 'lib-1',
          library_name: 'Classics',
          item_type: 'movie',
          title: 'Cairo Station',
          original_title: 'باب الحديد',
          release_year: 1958,
          overview: 'Classic Egyptian cinema.',
          poster_url: '/api/v1/artwork/404/poster',
          duration_seconds: 4620,
          genres: ['Drama'],
          director: 'Youssef Chahine',
        },
      ],
    });
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 404, title: 'Cairo Station', media_type: 'movie' },
      overview: 'Classic Egyptian cinema masterpiece.',
      genres: ['Drama'],
      stream_url: '/api/v1/stream/404',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);

    render(<App />);

    // 1. Pressing '/' inside an input, textarea, select, or contenteditable must NOT open search
    const dummyInput = document.createElement('input');
    const dummyTextarea = document.createElement('textarea');
    const dummySelect = document.createElement('select');
    const dummyEditable = document.createElement('div');
    dummyEditable.setAttribute('contenteditable', 'true');
    document.body.append(dummyInput, dummyTextarea, dummySelect, dummyEditable);

    for (const el of [dummyInput, dummyTextarea, dummySelect, dummyEditable]) {
      el.focus();
      fireEvent.keyDown(el, { key: '/' });
      expect(screen.queryByRole('dialog', { name: /Global Search/i })).toBeNull();
    }
    dummyInput.remove();
    dummyTextarea.remove();
    dummySelect.remove();
    dummyEditable.remove();
    (document.activeElement as HTMLElement | null)?.blur?.();

    // 2. Pressing '/' outside inputs opens search
    fireEvent.keyDown(window, { key: '/' });
    expect(screen.getByRole('dialog', { name: /Global Search/i })).toBeInTheDocument();

    // Close via Escape
    fireEvent.keyDown(screen.getByLabelText('Global media search'), { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: /Global Search/i })).toBeNull();

    // 3. Ctrl+K and Cmd+K toggle search
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.getByRole('dialog', { name: /Global Search/i })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    expect(screen.queryByRole('dialog', { name: /Global Search/i })).toBeNull();

    // 4. Header Search button opens search & selecting result opens ItemDetailsModal
    fireEvent.click(screen.getByRole('button', { name: /^Search$/i }));
    const searchInput = screen.getByLabelText('Global media search');
    fireEvent.change(searchInput, { target: { value: 'Cairo' } });

    await waitFor(() => {
      expect(screen.getByText('Cairo Station')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('option', { name: /Cairo Station/i }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: /Global Search/i })).toBeNull();
      expect(screen.getByText('Classic Egyptian cinema masterpiece.')).toBeInTheDocument();
    });
  });

  it('shows Favorites tab in top navigation, opens FavoritesScreen, launches queue playback, and returns to Favorites on close', async () => {
    api.setUser({ id: 'u-std', username: 'viewer', role: 'standard' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getFavorites').mockResolvedValue({
      items: [
        {
          favorited_at: 1700000100,
          duration_seconds: 5400,
          card: {
            id: 601,
            title: 'Portrait of a Lady on Fire',
            media_type: 'movie',
            is_favorite: true,
          },
        },
      ],
      total_count: 1,
      locked_item_count: 0,
    });
    vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-601',
      media_item_id: 601,
      duration_seconds: 5400,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-std',
      media_item_id: 601,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 601, title: 'Portrait of a Lady on Fire', media_type: 'movie', is_favorite: true },
      genres: ['Drama'],
      stream_url: '/api/v1/stream/601',
    });

    render(<App />);

    const favoritesTab = screen.getByRole('link', { name: /^Favorites$/i });
    expect(favoritesTab).toHaveAttribute('href', '/favorites');
    fireEvent.click(favoritesTab);

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /My Favorites/i })).toBeInTheDocument();
      expect(screen.getByText('Portrait of a Lady on Fire')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Play All/i }));

    await waitFor(() => {
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Back to Favorites/i })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Back to Favorites/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /My Favorites/i })).toBeInTheDocument();
      expect(screen.getByText('Portrait of a Lady on Fire')).toBeInTheDocument();
    });
  });

  it('shows top-bar Studio button for Standard user without Admin tab, opens personal LayoutStudio, and returns Back to Studio from player', async () => {
    api.setUser({ id: 'u-std-studio', username: 'layla', role: 'standard' });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreens').mockResolvedValue([{ id: 'home', title: 'Home' }]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      resolved_scope: {
        user_id: 'u-std-studio',
        target_device: 'all',
        is_exact_override: true,
      },
      widgets: [
        {
          type: 'hero_banner',
          id: 'personal_hero',
          binding: { macro_type: 'spotlight_item', limit: 1 },
          data: { id: 707, title: 'Caramel', media_type: 'movie' },
        },
      ],
    });

    render(<App />);

    // Standard user does NOT see Admin tab, but DOES see Studio link
    expect(screen.queryByRole('link', { name: /^Admin$/i })).toBeNull();
    const studioBtn = screen.getByRole('link', { name: /^Studio$/i });
    expect(studioBtn).not.toHaveAttribute('aria-current', 'page');

    fireEvent.click(studioBtn);
    expect(studioBtn).toHaveAttribute('aria-current', 'page');

    await waitFor(() => {
      expect(screen.getByText('Personal Layout · layla')).toBeInTheDocument();
      expect(screen.getByText('Caramel')).toBeInTheDocument();
    });

    // Launch playback from personal LayoutStudio and verify Back to Studio return label
    fireEvent.click(screen.getByRole('link', { name: /Play Now/i }));
    await waitFor(() => {
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Back to Studio/i })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Back to Studio/i }));
    await waitFor(() => {
      expect(screen.getByText('Personal Layout · layla')).toBeInTheDocument();
    });
  });

  it('opens ProfileSettingsModal from header Edit Profile chip, suppresses / search hotkey while open, and updates active user on save', async () => {
    api.setUser({
      id: 'u-std-1',
      username: 'layla',
      role: 'standard',
      has_pin: true,
      avatar_color: '#10B981',
    });
    api.setToken('test-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'updateMyProfile').mockResolvedValueOnce({
      profile: {
        id: 'u-std-1',
        username: 'Layla Updated',
        role: 'standard',
        has_pin: true,
        avatar_color: '#E50914',
      },
      token: 'rotated-jwt',
      user: {
        id: 'u-std-1',
        username: 'Layla Updated',
        role: 'standard',
        has_pin: true,
        avatar_color: '#E50914',
      },
    });

    render(<App />);

    const editProfileBtn = screen.getByRole('button', { name: /Edit Profile/i });
    expect(editProfileBtn).toBeInTheDocument();

    fireEvent.click(editProfileBtn);

    expect(screen.getByRole('dialog', { name: /Profile Settings/i })).toBeInTheDocument();

    // Pressing '/' while ProfileSettingsModal is open must NOT open Global Search
    fireEvent.keyDown(window, { key: '/' });
    expect(screen.queryByRole('dialog', { name: /Global Search/i })).toBeNull();

    fireEvent.change(screen.getByLabelText(/Display Name/i), {
      target: { value: 'Layla Updated' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Crimson/i }));
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: /Profile Settings/i })).toBeNull();
      expect(screen.getByText('Layla Updated')).toBeInTheDocument();
    });
  });

  it('redirects back to Home view instead of rendering a blank viewport when active admin demotes themselves in AdminDashboard', async () => {
    api.setUser({
      id: 'admin-1',
      username: 'Boody',
      role: 'admin',
      has_pin: true,
    });
    api.setToken('admin-jwt');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getSystemConfig').mockResolvedValue({
      name: 'Kadr Media Server',
      host: '0.0.0.0',
      port: 8492,
      data_dir: '/data',
      database_path: '/data/kadr.db',
      max_readers: 4,
      debounce_millis: 500,
      use_ffprobe: true,
    });
    vi.spyOn(api, 'getAdminUsers').mockResolvedValue([
      { id: 'admin-1', username: 'Boody', role: 'admin', has_pin: true },
      { id: 'admin-2', username: 'SecondAdmin', role: 'admin', has_pin: true },
    ]);
    vi.spyOn(api, 'getProfiles').mockResolvedValue([
      { id: 'admin-1', username: 'Boody', role: 'admin', has_pin: true },
      { id: 'admin-2', username: 'SecondAdmin', role: 'admin', has_pin: true },
    ]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'carousel',
          id: 'cw',
          title: 'Home Spotlight Row',
          binding: { macro_type: 'continue_watching', limit: 10 },
          items: [{ id: 88, title: 'Nights of Cabiria', media_type: 'movie' }],
        },
      ],
    });
    vi.spyOn(api, 'updateUser').mockResolvedValueOnce({
      profile: {
        id: 'admin-1',
        username: 'Boody',
        role: 'standard',
        has_pin: true,
      },
      token: 'demoted-jwt',
      user: {
        id: 'admin-1',
        username: 'Boody',
        role: 'standard',
        has_pin: true,
      },
    });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Home Spotlight Row')).toBeInTheDocument();
    });

    // Navigate to Admin view -> User Profiles tab
    fireEvent.click(screen.getByRole('link', { name: /^Admin$/i }));
    await waitFor(() => {
      expect(screen.getByText(/Administration & Settings/i)).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Users \/ User Profiles/i }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Edit Boody/i })).toBeInTheDocument();
    });

    // Demote self from admin -> standard
    fireEvent.click(screen.getByRole('button', { name: /Edit Boody/i }));
    fireEvent.change(screen.getByLabelText(/^Role$/i), {
      target: { value: 'standard' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    // App redirects to 'home' view, hides Admin tab, and renders Home content (not blank <main>)
    await waitFor(() => {
      expect(screen.queryByText(/Administration & Settings/i)).toBeNull();
      expect(screen.queryByRole('link', { name: /^Admin$/i })).toBeNull();
      expect(screen.getByRole('link', { name: /^Home$/i })).toHaveAttribute('aria-current', 'page');
      expect(screen.getByText('Home Spotlight Row')).toBeInTheDocument();
    });
  });

  it('boots directly into CinemaPlayer when opened in a fresh tab at /watch/42 and navigates cleanly to / on Back', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/watch/42');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'carousel',
          id: 'home-row',
          title: 'Home Shelf',
          binding: { macro_type: 'recently_added', limit: 10 },
          items: [{ id: 42, title: 'Arrival', media_type: 'movie' }],
        },
      ],
    });
    const sessionSpy = vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-42',
      media_item_id: 42,
      duration_seconds: 6960,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 42,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 42, title: 'Arrival', media_type: 'movie' },
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/42',
    });

    render(<App />);

    await waitFor(() => {
      expect(sessionSpy).toHaveBeenCalledWith(42);
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
      expect(screen.getByText('Arrival')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Back to Browse/i }));

    await waitFor(() => {
      expect(window.location.pathname).toBe('/');
      expect(screen.queryByText(/Cinema Player/i)).not.toBeInTheDocument();
      expect(screen.getByText('Home Shelf')).toBeInTheDocument();
    });
  });

  it('boots directly into ItemDetailsModal when opened in a fresh tab at /items/42 and transitions to /watch/42 on Play', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/items/42');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 42, title: 'Arrival', media_type: 'movie' },
      overview: 'A linguist works with the military to communicate with alien lifeforms.',
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/42',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    const sessionSpy = vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-42',
      media_item_id: 42,
      duration_seconds: 6960,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 42,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });

    render(<App />);

    await waitFor(() => {
      expect(
        screen.getByRole('dialog', { name: 'Arrival' })
      ).toBeInTheDocument();
    });

    const playLink = screen.getByRole('link', { name: /^Play$/i });
    expect(playLink).toHaveAttribute('href', '/watch/42');
    fireEvent.click(playLink);

    await waitFor(() => {
      expect(window.location.pathname).toBe('/watch/42');
      expect(sessionSpy).toHaveBeenCalledWith(42);
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
    });
  });

  it('preserves /watch/42 deep link across initial unauthenticated ProfileSelect sign-in, while resetting to / on explicit Switch Profile', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/watch/42');
    resetHistoryTrackingForTests();

    vi.spyOn(api, 'getProfiles').mockResolvedValue([
      { id: 'u-1', username: 'Alex', role: 'standard', has_pin: false },
      { id: 'u-2', username: 'Sam', role: 'standard', has_pin: false },
    ]);
    vi.spyOn(api, 'loginWithPin').mockImplementation(async (_pin, userId = 'u-1') => {
      const user = {
        id: userId,
        username: userId === 'u-1' ? 'Alex' : 'Sam',
        role: 'standard' as const,
        has_pin: false,
      };
      api.setToken(`jwt-${userId}`);
      api.setUser(user);
      return { token: `jwt-${userId}`, user };
    });
    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'home',
      title: 'Home',
      widgets: [
        {
          type: 'carousel',
          id: 'home-row',
          title: 'Sam Home Shelf',
          binding: { macro_type: 'recently_added', limit: 10 },
          items: [{ id: 1, title: 'Dune', media_type: 'movie' }],
        },
      ],
    });
    const sessionSpy = vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-42',
      media_item_id: 42,
      duration_seconds: 6960,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 42,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 42, title: 'Arrival', media_type: 'movie' },
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/42',
    });

    render(<App />);

    // Unauthenticated boot renders ProfileSelect without wiping /watch/42
    expect(window.location.pathname).toBe('/watch/42');
    await waitFor(() => {
      expect(screen.getByText('Alex')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('Alex'));

    // After initial sign-in, user lands directly on /watch/42 CinemaPlayer!
    await waitFor(() => {
      expect(window.location.pathname).toBe('/watch/42');
      expect(sessionSpy).toHaveBeenCalledWith(42);
      expect(screen.getByText(/Cinema Player/i)).toBeInTheDocument();
    });

    // Now while already signed in, switching profiles resets URL to /
    fireEvent.click(screen.getByTitle('Switch Profile'));
    await waitFor(() => {
      expect(screen.getByText('Sam')).toBeInTheDocument();
    });
    fireEvent.click(screen.getByText('Sam'));

    await waitFor(() => {
      expect(window.location.pathname).toBe('/');
      expect(screen.queryByText(/Cinema Player/i)).not.toBeInTheDocument();
      expect(screen.getByText('Sam Home Shelf')).toBeInTheDocument();
    });
  });

  it('recovers from 403 LIBRARY_LOCKED on a fresh-tab /watch/77 or /items/77 deep link by prompting PinKeypad and resuming automatically after unlock', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/watch/77');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([
      {
        id: 'priv-1',
        name: 'Secret Archive',
        path: '/media/secret',
        media_type: 'movie',
        is_private: true,
        created_at: 1700000000,
      },
    ] as any);
    vi.spyOn(api, 'unlockLibrary').mockResolvedValue({
      library_id: 'priv-1',
      token: 'priv-unlock-tok',
      expires_at: 1800000000,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 77,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);

    const lockedErr = new ApiError(
      403,
      'LIBRARY_LOCKED',
      { code: 'LIBRARY_LOCKED', library_id: 'priv-1' },
      'LIBRARY_LOCKED'
    );

    const sessionSpy = vi
      .spyOn(api, 'createPlaybackSession')
      .mockImplementation(async (id) => {
        if (!api.isLibraryUnlocked('priv-1')) {
          throw lockedErr;
        }
        return {
          session_id: `sess-${id}`,
          media_item_id: id,
          duration_seconds: 5400,
          resume_position_seconds: 0,
        };
      });

    const detailsSpy = vi
      .spyOn(api, 'getItemDetails')
      .mockImplementation(async (id) => {
        if (!api.isLibraryUnlocked('priv-1')) {
          throw lockedErr;
        }
        return {
          card: { id, title: 'Classified Reels', media_type: 'movie' },
          genres: ['Documentary'],
          library_id: 'priv-1',
          stream_url: `/api/v1/stream/${id}`,
        };
      });

    render(<App />);

    // Initial 403 LIBRARY_LOCKED opens PinKeypad for "Secret Archive" while keeping /watch/77
    await waitFor(() => {
      expect(screen.getByText(/Unlock Secret Archive/i)).toBeInTheDocument();
    });
    expect(window.location.pathname).toBe('/watch/77');

    // Submit 4-digit PIN (9, 8, 7, 6)
    fireEvent.click(screen.getByRole('button', { name: '9' }));
    fireEvent.click(screen.getByRole('button', { name: '8' }));
    fireEvent.click(screen.getByRole('button', { name: '7' }));
    fireEvent.click(screen.getByRole('button', { name: '6' }));

    await waitFor(() => {
      expect(api.unlockLibrary).toHaveBeenCalledWith('priv-1', '9876');
      expect(window.location.pathname).toBe('/watch/77');
      expect(screen.queryByText(/Unlock Secret Archive/i)).toBeNull();
      expect(screen.getByText('Classified Reels')).toBeInTheDocument();
      expect(sessionSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
      expect(detailsSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
    });
  });

  it('syncs Favorites URL and ?page=2 query parameter on numbered page navigation and hydrates /watch/42?playlist=pl-1 queue in a fresh tab', async () => {
    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });

    const page1Items = Array.from({ length: 24 }, (_, idx) => ({
      favorited_at: 1700000000 + idx,
      duration_seconds: 5000,
      card: {
        id: 100 + idx,
        title: `Fav Movie ${idx + 1}`,
        media_type: 'movie',
        is_favorite: true,
      },
    }));
    const page2Items = [
      {
        favorited_at: 1700000999,
        duration_seconds: 5000,
        card: {
          id: 250,
          title: 'Fav Movie 25',
          media_type: 'movie',
          is_favorite: true,
        },
      },
    ];

    vi.spyOn(api, 'getFavorites').mockImplementation(async (params) => ({
      items: (params?.offset ?? 0) >= 24 ? page2Items : page1Items,
      total_count: 25,
      locked_item_count: 0,
    }));

    const { unmount } = render(<App />);

    fireEvent.click(screen.getByRole('link', { name: /^Favorites$/i }));
    await waitFor(() => {
      expect(window.location.pathname).toBe('/favorites');
      expect(screen.getByText('Fav Movie 1')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('link', { name: 'Page 2' }));
    await waitFor(() => {
      expect(window.location.pathname).toBe('/favorites');
      expect(window.location.search).toBe('?page=2');
      expect(screen.getByText('Fav Movie 25')).toBeInTheDocument();
    });

    unmount();

    // Fresh tab at /watch/502?playlist=pl-1 hydrates playlist queue automatically
    window.history.replaceState({ __kadrIdx: 0 }, '', '/watch/502?playlist=pl-1');
    resetHistoryTrackingForTests();

    vi.spyOn(api, 'getPlaylist').mockResolvedValue({
      summary: {
        id: 'pl-1',
        name: 'Double Feature',
        owner_user_id: 'u-1',
        owner_username: 'viewer',
        is_public: false,
        is_editable: true,
        visible_item_count: 2,
        locked_item_count: 0,
        total_duration_seconds: 7200,
        cover_poster_urls: [],
        created_at: 100,
        updated_at: 200,
      },
      items: [
        {
          position: 0,
          added_at: 101,
          duration_seconds: 3600,
          card: { id: 501, title: 'Feature One', media_type: 'movie' },
        },
        {
          position: 1,
          added_at: 102,
          duration_seconds: 3600,
          card: { id: 502, title: 'Feature Two', media_type: 'movie' },
        },
      ],
    });
    vi.spyOn(api, 'createPlaybackSession').mockResolvedValue({
      session_id: 'sess-502',
      media_item_id: 502,
      duration_seconds: 3600,
      resume_position_seconds: 0,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 502,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);
    vi.spyOn(api, 'getItemDetails').mockResolvedValue({
      card: { id: 502, title: 'Feature Two', media_type: 'movie' },
      genres: [],
      stream_url: '/api/v1/stream/502',
    });

    render(<App />);

    await waitFor(() => {
      expect(api.getPlaylist).toHaveBeenCalledWith('pl-1');
      expect(screen.getByText('2 / 2')).toBeInTheDocument();
      expect(screen.getByText('Feature Two')).toBeInTheDocument();
    });
  });

  it('boots directly at /libraries/<privateId> in a fresh tab by opening PinKeypad without rendering locked catalog, returns cleanly to / on Cancel, and renders private library after PIN unlock', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/libraries/priv-vault');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    const mockLibraries = [
      {
        id: 'priv-vault',
        name: 'Private Vault',
        path: '/media/vault',
        media_type: 'movie',
        is_private: true,
        created_at: 1700000000,
      },
    ];
    vi.spyOn(api, 'getLibraries').mockResolvedValue(mockLibraries as any);

    const getScreenSpy = vi
      .spyOn(api, 'getScreen')
      .mockImplementation(async (screenId: string) => {
        if (screenId === 'priv-vault') {
          if (!api.isLibraryUnlocked('priv-vault')) {
            return { id: 'priv-vault', title: 'Private Vault', widgets: [] };
          }
          return {
            id: 'priv-vault',
            title: 'Private Vault',
            widgets: [
              {
                type: 'carousel',
                id: 'vault_shelf',
                title: 'Unlocked Vault Cinema',
                binding: { macro_type: 'recently_added', limit: 10 },
                items: [{ id: 801, title: 'Vault Masterpiece', media_type: 'movie' }],
              },
            ],
          };
        }
        return {
          id: 'home',
          title: 'Home',
          widgets: [
            {
              type: 'carousel',
              id: 'home_shelf',
              title: 'Home Public Shelf',
              binding: { macro_type: 'recently_added', limit: 10 },
              items: [{ id: 1, title: 'Public Film', media_type: 'movie' }],
            },
          ],
        };
      });

    vi.spyOn(api, 'unlockLibrary').mockResolvedValue({
      library_id: 'priv-vault',
      token: 'priv-vault-token-777',
      expires_at: 1800000000,
    });

    const { unmount } = render(<App />);

    // Automatically prompts PinKeypad for Private Vault without rendering locked BrowseScreen
    await waitFor(() => {
      expect(screen.getByText(/Unlock Private Vault/i)).toBeInTheDocument();
    });
    expect(getScreenSpy).not.toHaveBeenCalledWith('priv-vault', expect.anything(), expect.anything());
    expect(screen.queryByRole('group', { name: 'View mode' })).toBeNull();

    // Cancelling PinKeypad navigates cleanly to / via replaceState without re-triggering PinKeypad
    fireEvent.click(screen.getByRole('button', { name: /cancel/i }));

    await waitFor(() => {
      expect(window.location.pathname).toBe('/');
      expect(screen.queryByText(/Unlock Private Vault/i)).toBeNull();
      expect(screen.getByText('Home Public Shelf')).toBeInTheDocument();
    });
    expect(canNavigateBackInTab()).toBe(false);

    unmount();

    // Re-open /libraries/priv-vault in a fresh tab and enter the 4-digit PIN
    window.history.replaceState({ __kadrIdx: 0 }, '', '/libraries/priv-vault');
    resetHistoryTrackingForTests();
    getScreenSpy.mockClear();

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText(/Unlock Private Vault/i)).toBeInTheDocument();
    });
    expect(getScreenSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: '4' }));
    fireEvent.click(screen.getByRole('button', { name: '3' }));
    fireEvent.click(screen.getByRole('button', { name: '2' }));
    fireEvent.click(screen.getByRole('button', { name: '1' }));

    await waitFor(() => {
      expect(api.unlockLibrary).toHaveBeenCalledWith('priv-vault', '4321');
      expect(window.location.pathname).toBe('/libraries/priv-vault');
      expect(screen.queryByText(/Unlock Private Vault/i)).toBeNull();
      expect(screen.getByText('Unlocked Vault Cinema')).toBeInTheDocument();
    });
  });

  it('clamps out-of-range /favorites?page=99 via replaceState without pushing a duplicate history entry', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/favorites?page=99');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([]);
    vi.spyOn(api, 'getScreen').mockResolvedValue({ id: 'home', title: 'Home', widgets: [] });
    vi.spyOn(api, 'getFavorites').mockImplementation(async (params) => ({
      items:
        (params?.offset ?? 0) === 24
          ? [
              {
                favorited_at: 1700000100,
                duration_seconds: 5400,
                card: {
                  id: 901,
                  title: 'Page Two Clamped Favorite',
                  media_type: 'movie',
                  is_favorite: true,
                },
              },
            ]
          : [],
      total_count: 30,
      locked_item_count: 0,
    }));

    render(<App />);

    await waitFor(() => {
      expect(window.location.pathname).toBe('/favorites');
      expect(window.location.search).toBe('?page=2');
      expect(screen.getByText('Page Two Clamped Favorite')).toBeInTheDocument();
    });

    // Replaced in-place rather than pushed on top of ?page=99
    expect(canNavigateBackInTab()).toBe(false);
  });

  it('re-hydrates mixed public/private playlist queue after PIN unlock on fresh-tab /watch/77?playlist=pl-mixed', async () => {
    window.history.replaceState(
      { __kadrIdx: 0 },
      '',
      '/watch/77?playlist=pl-mixed'
    );
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([
      {
        id: 'priv-1',
        name: 'Secret Archive',
        path: '/media/secret',
        media_type: 'movie',
        is_private: true,
        created_at: 1700000000,
      },
    ] as any);
    vi.spyOn(api, 'unlockLibrary').mockResolvedValue({
      library_id: 'priv-1',
      token: 'priv-unlock-mixed',
      expires_at: 1800000000,
    });
    vi.spyOn(api, 'closePlaybackSession').mockResolvedValue();
    vi.spyOn(api, 'getPlaybackState').mockResolvedValue({
      user_id: 'u-1',
      media_item_id: 77,
      playback_position_seconds: 0,
      watch_state: 'unwatched',
      last_watched_at: 0,
      play_count: 0,
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValue([]);

    const lockedErr = new ApiError(
      403,
      'LIBRARY_LOCKED',
      { code: 'LIBRARY_LOCKED', library_id: 'priv-1' },
      'LIBRARY_LOCKED'
    );

    const getPlaylistSpy = vi
      .spyOn(api, 'getPlaylist')
      .mockImplementation(async () => {
        const unlocked = api.isLibraryUnlocked('priv-1');
        return {
          summary: {
            id: 'pl-mixed',
            name: 'Mixed Double Feature',
            owner_user_id: 'u-1',
            owner_username: 'viewer',
            is_public: false,
            is_editable: true,
            visible_item_count: unlocked ? 2 : 1,
            locked_item_count: unlocked ? 0 : 1,
            total_duration_seconds: unlocked ? 7200 : 3600,
            cover_poster_urls: [],
            created_at: 100,
            updated_at: 200,
          },
          items: unlocked
            ? [
                {
                  position: 0,
                  added_at: 101,
                  duration_seconds: 3600,
                  card: { id: 501, title: 'Public Opener', media_type: 'movie' },
                },
                {
                  position: 1,
                  added_at: 102,
                  duration_seconds: 3600,
                  card: { id: 77, title: 'Private Finale', media_type: 'movie' },
                },
              ]
            : [
                {
                  position: 0,
                  added_at: 101,
                  duration_seconds: 3600,
                  card: { id: 501, title: 'Public Opener', media_type: 'movie' },
                },
              ],
        };
      });

    vi.spyOn(api, 'createPlaybackSession').mockImplementation(async (id) => {
      if (!api.isLibraryUnlocked('priv-1')) {
        throw lockedErr;
      }
      return {
        session_id: `sess-${id}`,
        media_item_id: id,
        duration_seconds: 3600,
        resume_position_seconds: 0,
      };
    });

    vi.spyOn(api, 'getItemDetails').mockImplementation(async (id) => {
      if (!api.isLibraryUnlocked('priv-1')) {
        throw lockedErr;
      }
      return {
        card: { id, title: 'Private Finale', media_type: 'movie' },
        genres: [],
        library_id: 'priv-1',
        stream_url: `/api/v1/stream/${id}`,
      };
    });

    render(<App />);

    await waitFor(() => {
      expect(getPlaylistSpy).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/Unlock Secret Archive/i)).toBeInTheDocument();
    });

    // Unlock priv-1
    fireEvent.click(screen.getByRole('button', { name: '1' }));
    fireEvent.click(screen.getByRole('button', { name: '2' }));
    fireEvent.click(screen.getByRole('button', { name: '3' }));
    fireEvent.click(screen.getByRole('button', { name: '4' }));

    await waitFor(() => {
      expect(api.unlockLibrary).toHaveBeenCalledWith('priv-1', '1234');
      expect(getPlaylistSpy).toHaveBeenCalledTimes(2);
      expect(screen.getByText('2 / 2')).toBeInTheDocument();
      expect(screen.getByText('Private Finale')).toBeInTheDocument();
    });
  });

  it('pushes only one history entry per Catalog <-> Folders view mode toggle on a library screen', async () => {
    window.history.replaceState({ __kadrIdx: 0 }, '', '/libraries/lib-movies');
    resetHistoryTrackingForTests();

    api.setUser({ id: 'u-1', username: 'viewer', role: 'standard' });
    api.setToken('jwt-1');

    vi.spyOn(api, 'getLibraries').mockResolvedValue([
      {
        id: 'lib-movies',
        name: 'Movies',
        path: '/media/movies',
        media_type: 'movie',
        is_private: false,
        created_at: 1700000000,
      },
    ] as any);
    vi.spyOn(api, 'getScreen').mockResolvedValue({
      id: 'lib-movies',
      title: 'Movies',
      widgets: [
        {
          type: 'grid',
          id: 'movies_grid',
          title: 'All Movies',
          columns: 4,
          binding: { macro_type: 'library_items', limit: 24 },
          items: [{ id: 101, title: 'Inception', media_type: 'movie' }],
        },
      ],
    });
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValue({
      library_id: 'lib-movies',
      library_name: 'Movies',
      current_path: '',
      parent_path: null,
      breadcrumbs: [{ name: 'Root', path: '' }],
      directories: [{ name: 'Sci-Fi', path: 'Sci-Fi', item_count: 3 }],
      items: [],
    });

    const pushStateSpy = vi.spyOn(window.history, 'pushState');

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Inception')).toBeInTheDocument();
    });
    pushStateSpy.mockClear();

    fireEvent.click(screen.getByRole('button', { name: /^Folders$/i }));
    await waitFor(() => {
      expect(window.location.search).toBe('?view=folders');
      expect(screen.getByText('Sci-Fi')).toBeInTheDocument();
    });
    expect(pushStateSpy).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole('button', { name: /^Catalog$/i }));
    await waitFor(() => {
      expect(window.location.search).toBe('');
      expect(screen.getByText('Inception')).toBeInTheDocument();
    });
    expect(pushStateSpy).toHaveBeenCalledTimes(2);
  });
});


