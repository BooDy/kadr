import { describe, it, expect, beforeEach, vi, afterEach } from 'vitest';
import {
  ApiClient,
  ApiError,
  collectCardsNeedingEnrich,
  describeApiError,
  sanitizeDiagnosticText,
} from './client';
import type { User, DownloadSubtitleRequest } from '../types';

describe('ApiClient', () => {
  let client: ApiClient;
  let mockFetch: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    localStorage.clear();
    mockFetch = vi.fn();
    globalThis.fetch = mockFetch;
    client = new ApiClient();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  describe('Token & User Management', () => {
    it('initializes with null token and user if localStorage is empty', () => {
      expect(client.getToken()).toBeNull();
      expect(client.getUser()).toBeNull();
    });

    it('stores and retrieves token from localStorage', () => {
      client.setToken('test-token-123');
      expect(client.getToken()).toBe('test-token-123');
      expect(localStorage.getItem('kadr_token')).toBe('test-token-123');

      client.setToken(null);
      expect(client.getToken()).toBeNull();
      expect(localStorage.getItem('kadr_token')).toBeNull();
    });

    it('stores and retrieves user from localStorage', () => {
      const user: User = { id: 'admin-1', username: 'admin', role: 'admin' };
      client.setUser(user);
      expect(client.getUser()).toEqual(user);
      expect(JSON.parse(localStorage.getItem('kadr_user')!)).toEqual(user);

      client.setUser(null);
      expect(client.getUser()).toBeNull();
      expect(localStorage.getItem('kadr_user')).toBeNull();
    });
  });

  describe('Auth Header Injection', () => {
    it('injects Authorization: Bearer <token> when token is present', async () => {
      client.setToken('jwt-abc-123');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => [{ id: 'home', title: 'Home' }],
      });

      const screens = await client.getScreens();
      expect(screens).toEqual([{ id: 'home', title: 'Home' }]);

      expect(mockFetch).toHaveBeenCalledTimes(1);
      const [url, options] = mockFetch.mock.calls[0];
      expect(url).toBe('/api/v1/screens');
      expect(options.headers).toMatchObject({
        Authorization: 'Bearer jwt-abc-123',
      });
    });

    it('does not include Authorization header when token is null', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ token: 'new-token', user_id: 'admin-1', username: 'admin', role: 'admin' }),
      });

      await client.loginWithPin('1234');
      const [url, options] = mockFetch.mock.calls[0];
      expect(url).toBe('/api/v1/auth/pin');
      expect(options.headers?.Authorization).toBeUndefined();
    });
  });

  describe('Error Handling', () => {
    it('throws ApiError with status and message on HTTP failure', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: false,
        status: 401,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ error: 'Invalid user or PIN' }),
      });

      let caught: any;
      try {
        await client.loginWithPin('0000');
      } catch (err: any) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(ApiError);
      expect(caught.status).toBe(401);
      expect(caught.message).toBe('Invalid user or PIN');
    });

    it('handles non-JSON error response gracefully', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: false,
        status: 502,
        headers: new Headers({ 'content-type': 'text/plain' }),
        text: async () => 'Bad Gateway',
        json: async () => {
          throw new Error('Not JSON');
        },
      });

      await expect(client.getScreens()).rejects.toThrow(ApiError);
    });

    it('clears token and user on 401 unauthorized response', async () => {
      client.setToken('expired-token');
      client.setUser({ id: 'u1', username: 'u', role: 'standard' });

      mockFetch.mockResolvedValueOnce({
        ok: false,
        status: 401,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ error: 'Unauthorized' }),
      });

      await expect(client.getScreens()).rejects.toThrow(ApiError);
      expect(client.getToken()).toBeNull();
      expect(client.getUser()).toBeNull();
    });
  });

  describe('URL Resolution & Methods', () => {
    it('resolves stream URL correctly', () => {
      expect(client.getStreamUrl(42)).toBe('/api/v1/stream/42');
    });

    it('resolves stream URL with token when token is present', () => {
      client.setToken('test-token-123');
      expect(client.getStreamUrl(42)).toBe('/api/v1/stream/42?token=test-token-123');
    });

    it('resolves subtitle stream URL correctly', () => {
      sessionStorage.clear();
      expect(client.getSubtitleStreamUrl(99)).toBe('/api/v1/subtitles/99/stream.vtt');
      client.setToken('test-token-123');
      expect(client.getSubtitleStreamUrl(99)).toBe('/api/v1/subtitles/99/stream.vtt?token=test-token-123');
      client.storeUnlockToken('lib-priv', 'unlock-sub-1');
      expect(client.getSubtitleStreamUrl(7)).toBe(
        '/api/v1/subtitles/7/stream.vtt?token=test-token-123&unlocked=unlock-sub-1'
      );
    });

    it('resolves artwork URLs correctly', () => {
      expect(client.getArtworkUrl(42, 'poster')).toBe('/api/v1/artwork/42/poster');
      expect(client.getArtworkUrl(42, 'backdrop')).toBe('/api/v1/artwork/42/backdrop');
    });

    it('calls getScreen with proper URL and deserializes response', async () => {
      client.setToken('tok');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ id: 'home', title: 'Home', widgets: [] }),
      });

      const layout = await client.getScreen('home');
      expect(layout.id).toBe('home');
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/screens/home');
    });

    it('calls saveScreen with PUT and serializes layout', async () => {
      client.setToken('tok');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ id: 'home', title: 'Home', widgets: [] }),
      });

      const layout = await client.saveScreen('home', { id: 'home', title: 'Home', widgets: [] });
      expect(layout.id).toBe('home');
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/screens/home');
      expect(mockFetch.mock.calls[0][1]?.method).toBe('PUT');
      expect(JSON.parse(mockFetch.mock.calls[0][1]?.body as string)).toEqual({
        id: 'home',
        title: 'Home',
        widgets: [],
      });
    });

    it('calls createScreen with POST and payload', async () => {
      client.setToken('tok');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ id: 'custom_1', title: 'Custom', widgets: [] }),
      });

      const res = await client.createScreen({ id: 'custom_1', title: 'Custom', description: 'desc' });
      expect(res.id).toBe('custom_1');
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/screens');
      expect(mockFetch.mock.calls[0][1]?.method).toBe('POST');
      expect(JSON.parse(mockFetch.mock.calls[0][1]?.body as string)).toEqual({
        id: 'custom_1',
        title: 'Custom',
        description: 'desc',
      });
    });

    it('calls resetScreen with DELETE', async () => {
      client.setToken('tok');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ message: 'Screen reset to defaults' }),
      });

      const res = await client.resetScreen('home');
      expect(res).toBeDefined();
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/screens/home');
      expect(mockFetch.mock.calls[0][1]?.method).toBe('DELETE');
    });

    it('calls deleteScreen with DELETE', async () => {
      client.setToken('tok');
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ message: 'Custom screen deleted' }),
      });

      await client.deleteScreen('custom_1');
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/screens/custom_1');
      expect(mockFetch.mock.calls[0][1]?.method).toBe('DELETE');
    });

    it('calls getWidgetData and extracts items', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          widget_id: 'trending',
          items: [{ id: 1, title: 'Inception', media_type: 'movie' }],
        }),
      });

      const items = await client.getWidgetData('trending', 0, 10);
      expect(items).toEqual([{ id: 1, title: 'Inception', media_type: 'movie' }]);
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/widgets/trending/data?offset=0&limit=10');
    });

    it('calls getWidgetDataPage with offset/limit/sort/screen_id/target_device and returns full WidgetDataResponse while getWidgetData still returns CardViewModel[]', async () => {
      const fullPayload = {
        widget_id: 'grid-1',
        items: [
          { id: 49, title: 'Blade Runner 2049', media_type: 'movie' },
          { id: 50, title: 'Dune', media_type: 'movie' },
        ],
        next_cursor: '72',
        total_count: 120,
      };
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => fullPayload,
      });

      const pageRes = await client.getWidgetDataPage(
        'grid-1',
        2,
        24,
        'title:asc',
        'movies',
        'web'
      );
      expect(mockFetch.mock.calls[0][0]).toBe(
        '/api/v1/widgets/grid-1/data?offset=48&limit=24&sort=title%3Aasc&screen_id=movies&target_device=web'
      );
      expect(pageRes).toEqual(fullPayload);

      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => fullPayload,
      });

      const itemsOnly = await client.getWidgetData(
        'grid-1',
        2,
        24,
        'title:asc',
        'movies',
        'web'
      );
      expect(mockFetch.mock.calls[1][0]).toBe(
        '/api/v1/widgets/grid-1/data?offset=48&limit=24&sort=title%3Aasc&screen_id=movies&target_device=web'
      );
      expect(itemsOnly).toEqual(fullPayload.items);
    });

    it('calls getItemDetails and returns details payload', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          card: { id: 10, title: 'Interstellar', media_type: 'movie' },
          overview: 'Space voyage',
          genres: ['Sci-Fi'],
          stream_url: '/api/v1/stream/10',
        }),
      });

      const details = await client.getItemDetails(10);
      expect(details.card.title).toBe('Interstellar');
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/items/10/details');
    });

    it('calls subtitle methods: getSubtitles, searchSubtitles, downloadSubtitle, deleteSubtitle', async () => {
      // getSubtitles
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => [
          {
            id: 1,
            media_item_id: 10,
            source: 'sidecar',
            language: 'eng',
            format: 'srt',
            is_default: true,
            is_forced: false,
            stream_url: '/api/v1/subtitles/1/stream.vtt',
          },
        ],
      });
      const subs = await client.getSubtitles(10);
      expect(subs).toHaveLength(1);
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/items/10/subtitles');

      // searchSubtitles
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          configured: true,
          matches: [
            {
              id: 'sub-1',
              language: 'en',
              hearing_impaired: false,
              format: 'srt',
              download_count: 500,
            },
          ],
        }),
      });
      const searchRes = await client.searchSubtitles(10, 'en,ar');
      expect(searchRes.configured).toBe(true);
      expect(searchRes.matches).toHaveLength(1);
      expect(mockFetch.mock.calls[1][0]).toBe('/api/v1/subtitles/10/search?languages=en%2Car');

      // downloadSubtitle
      const dlReq: DownloadSubtitleRequest = {
        file_id: 'sub-1',
        language: 'en',
        title: 'English',
        is_forced: false,
      };
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 201,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          id: 2,
          media_item_id: 10,
          source: 'downloaded',
          language: 'en',
          format: 'srt',
          is_default: false,
          is_forced: false,
          stream_url: '/api/v1/subtitles/2/stream.vtt',
        }),
      });
      const dlRes = await client.downloadSubtitle(10, dlReq);
      expect(dlRes.id).toBe(2);
      expect(mockFetch.mock.calls[2][0]).toBe('/api/v1/subtitles/10/download');
      expect(JSON.parse(mockFetch.mock.calls[2][1].body)).toEqual(dlReq);

      // deleteSubtitle
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({ deleted: true }),
      });
      const delRes = await client.deleteSubtitle(2);
      expect(delRes).toEqual({ deleted: true });
      expect(mockFetch.mock.calls[3][0]).toBe('/api/v1/subtitles/2');
      expect(mockFetch.mock.calls[3][1].method).toBe('DELETE');

      // getSubtitleSettings
      const mockSubtitleSettings = {
        preferred_languages: ['en', 'ar'],
        hearing_impaired: 'include' as const,
        opensubtitles: {
          enabled: true,
          api_key_configured: true,
          api_key_hint: '••••1234',
        },
        subdl: {
          enabled: false,
          api_key_configured: false,
          api_key_hint: null,
        },
      };
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => mockSubtitleSettings,
      });
      const subSettings = await client.getSubtitleSettings();
      expect(subSettings).toEqual(mockSubtitleSettings);
      expect(mockFetch.mock.calls[4][0]).toBe('/api/v1/admin/settings/subtitles');

      // updateSubtitleSettings
      const updateSubPayload = {
        preferred_languages: ['en', 'ar', 'fr'],
        hearing_impaired: 'prefer' as const,
        opensubtitles_enabled: true,
        subdl_enabled: true,
        subdl_api_key: 'subdl-secret-9999',
      };
      const updatedSubSettings = {
        preferred_languages: ['en', 'ar', 'fr'],
        hearing_impaired: 'prefer' as const,
        opensubtitles: {
          enabled: true,
          api_key_configured: true,
          api_key_hint: '••••1234',
        },
        subdl: {
          enabled: true,
          api_key_configured: true,
          api_key_hint: '••••9999',
        },
      };
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => updatedSubSettings,
      });
      const savedSubSettings = await client.updateSubtitleSettings(updateSubPayload);
      expect(savedSubSettings).toEqual(updatedSubSettings);
      expect(mockFetch.mock.calls[5][0]).toBe('/api/v1/admin/settings/subtitles');
      expect(mockFetch.mock.calls[5][1].method).toBe('PUT');
      expect(JSON.parse(mockFetch.mock.calls[5][1].body)).toEqual(updateSubPayload);
    });

    it('calls getTelemetry and returns snapshot', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          active_sessions_count: 3,
          rss_memory_bytes: 45000000,
          db_size_bytes: 120000,
          wal_size_bytes: 32000,
          timestamp: 1700000000,
        }),
      });

      const telem = await client.getTelemetry();
      expect(telem.active_sessions_count).toBe(3);
      expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/system/telemetry');
    });

    it('safely handles empty response bodies on 200 or 204 responses', async () => {
      // 204 No Content
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 204,
        headers: new Headers(),
      });
      const res204 = await client.request('/api/v1/empty-204');
      expect(res204).toBeUndefined();

      // 200 with empty text body
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        text: async () => '',
      });
      const res200Empty = await client.request('/api/v1/empty-200');
      expect(res200Empty).toBeUndefined();
    });
  });

  describe('Unlocked Libraries Management', () => {
    beforeEach(() => {
      sessionStorage.clear();
    });

    it('stores, retrieves, and clears unlock tokens in sessionStorage', () => {
      expect(client.getUnlockedTokens()).toEqual({});
      expect(client.getUnlockedLibraryIds()).toEqual([]);
      expect(client.isLibraryUnlocked('lib-1')).toBe(false);

      client.storeUnlockToken('lib-1', 'token-1');
      expect(client.getUnlockedTokens()).toEqual({ 'lib-1': 'token-1' });
      expect(client.getUnlockedLibraryIds()).toEqual(['lib-1']);
      expect(client.isLibraryUnlocked('lib-1')).toBe(true);
      expect(client.getUnlockToken('lib-1')).toBe('token-1');

      client.storeUnlockToken('lib-2', 'token-2');
      expect(client.getUnlockedLibraryIds()).toEqual(['lib-1', 'lib-2']);

      client.clearUnlockedToken('lib-1');
      expect(client.isLibraryUnlocked('lib-1')).toBe(false);
      expect(client.isLibraryUnlocked('lib-2')).toBe(true);

      client.clearUnlockedTokens();
      expect(client.getUnlockedTokens()).toEqual({});
      expect(client.getUnlockedLibraryIds()).toEqual([]);
    });

    it('injects X-Kadr-Unlocked header into outgoing requests when unlocked tokens exist', async () => {
      client.storeUnlockToken('lib-1', 'token-abc');
      client.storeUnlockToken('lib-2', 'token-def');

      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => [],
      });

      await client.getLibraries();

      expect(mockFetch).toHaveBeenCalledTimes(1);
      const [url, options] = mockFetch.mock.calls[0];
      expect(url).toBe('/api/v1/libraries');
      expect(options.headers['X-Kadr-Unlocked']).toContain('token-abc');
      expect(options.headers['X-Kadr-Unlocked']).toContain('token-def');
    });

    it('getLibraryFolders requests folders with or without path parameter', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          library_id: 'lib-1',
          library_name: 'Movies',
          current_path: '',
          parent_path: null,
          breadcrumbs: [],
          directories: [],
          items: [],
        }),
      });

      await client.getLibraryFolders('lib-1');
      expect(mockFetch).toHaveBeenCalledWith('/api/v1/libraries/lib-1/folders', expect.anything());

      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          library_id: 'lib-1',
          library_name: 'Movies',
          current_path: 'Sci-Fi/Cyberpunk',
          parent_path: 'Sci-Fi',
          breadcrumbs: [],
          directories: [],
          items: [],
        }),
      });

      await client.getLibraryFolders('lib-1', 'Sci-Fi/Cyberpunk');
      expect(mockFetch).toHaveBeenCalledWith(
        '/api/v1/libraries/lib-1/folders?path=Sci-Fi%2FCyberpunk',
        expect.anything()
      );
    });

    it('appends unlocked query param to getStreamUrl when tokens exist', () => {
      client.storeUnlockToken('lib-1', 'token-stream-123');
      const url = client.getStreamUrl(42);
      expect(url).toBe('/api/v1/stream/42?unlocked=token-stream-123');
    });

    it('unlockLibrary posts PIN, returns response, and saves token', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          library_id: 'lib-secret',
          token: 'signed-unlock-token-999',
          expires_at: 1700086400,
        }),
      });

      const res = await client.unlockLibrary('lib-secret', '1234');
      expect(res.library_id).toBe('lib-secret');
      expect(res.token).toBe('signed-unlock-token-999');

      const [url, options] = mockFetch.mock.calls[0];
      expect(url).toBe('/api/v1/libraries/lib-secret/unlock');
      expect(options.method).toBe('POST');
      expect(JSON.parse(options.body)).toEqual({ pin: '1234' });

      // Verified token is saved in sessionStorage
      expect(client.isLibraryUnlocked('lib-secret')).toBe(true);
      expect(client.getUnlockToken('lib-secret')).toBe('signed-unlock-token-999');
    });

    it('logout clears unlocked tokens from sessionStorage', () => {
      client.storeUnlockToken('lib-1', 'token-xyz');
      expect(client.isLibraryUnlocked('lib-1')).toBe(true);

      client.logout();
      expect(client.isLibraryUnlocked('lib-1')).toBe(false);
      expect(sessionStorage.getItem('kadr_unlocked_libraries')).toBeNull();
    });
  });

  describe('Multi-Path and Filesystem Browsing', () => {
    it('browseFilesystem requests /api/v1/system/fs with encoded path query', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          current_path: '/media/movies',
          parent_path: '/media',
          directories: [{ name: 'action', path: '/media/movies/action' }],
          shortcuts: [{ name: 'Media', path: '/media' }],
        }),
      });

      const res = await client.browseFilesystem('/media/movies');
      expect(res.current_path).toBe('/media/movies');
      expect(mockFetch).toHaveBeenCalledWith(
        '/api/v1/system/fs?path=%2Fmedia%2Fmovies',
        expect.anything()
      );
    });

    it('browseFilesystem requests /api/v1/system/fs without query if path is omitted', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({
          current_path: '/',
          parent_path: null,
          directories: [],
          shortcuts: [],
        }),
      });

      const res = await client.browseFilesystem();
      expect(res.current_path).toBe('/');
      expect(mockFetch).toHaveBeenCalledWith('/api/v1/system/fs', expect.anything());
    });

    it('addLibraryPath posts path to /api/v1/libraries/:id/paths', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({}),
      });

      await client.addLibraryPath('lib-123', '/mnt/nas/media');
      expect(mockFetch).toHaveBeenCalledWith(
        '/api/v1/libraries/lib-123/paths',
        expect.objectContaining({
          method: 'POST',
          body: JSON.stringify({ path: '/mnt/nas/media' }),
        })
      );
    });

    it('removeLibraryPath sends DELETE to /api/v1/libraries/:id/paths with path query', async () => {
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => ({}),
      });

      await client.removeLibraryPath('lib-123', '/mnt/nas/media');
      expect(mockFetch).toHaveBeenCalledWith(
        '/api/v1/libraries/lib-123/paths?path=%2Fmnt%2Fnas%2Fmedia',
        expect.objectContaining({
          method: 'DELETE',
        })
      );
    });
  });

  describe('Discovery', () => {
    it('getDiscoveryInfo fetches /api/v1/discovery and returns DiscoveryResponse', async () => {
      const mockDiscovery = {
        app: 'kadr',
        server_id: '550e8400-e29b-41d4-a716-446655440000',
        name: 'Living Room Kadr',
        version: '0.1.0',
        protocol_version: 1,
        port: 8492,
        setup_completed: true,
        status: 'online',
      };
      mockFetch.mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'application/json' }),
        json: async () => mockDiscovery,
      });

      const res = await client.getDiscoveryInfo();
      expect(res).toEqual(mockDiscovery);
      expect(mockFetch).toHaveBeenCalledWith('/api/v1/discovery', expect.anything());
    });
  });
});

describe('ApiClient plugin management', () => {
  let client: ApiClient;
  let mockFetch: ReturnType<typeof vi.fn>;

  const jsonResponse = (body: unknown, status = 200) => ({
    ok: status >= 200 && status < 300,
    status,
    statusText: 'x',
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => body,
  });

  beforeEach(() => {
    localStorage.clear();
    mockFetch = vi.fn();
    globalThis.fetch = mockFetch;
    client = new ApiClient();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('gets and updates plugin settings', async () => {
    const settings = { enabled: false, resolve_timeout_secs: 5, allow_private_proxy: false };
    mockFetch.mockResolvedValueOnce(jsonResponse(settings));
    expect(await client.getPluginSettings()).toEqual(settings);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/plugins/settings');

    mockFetch.mockResolvedValueOnce(jsonResponse({ ...settings, enabled: true }));
    const updated = await client.updatePluginSettings({ enabled: true });
    expect(updated.enabled).toBe(true);
    const [url, init] = mockFetch.mock.calls[1];
    expect(url).toBe('/api/v1/admin/plugins/settings');
    expect(init.method).toBe('PUT');
    expect(JSON.parse(init.body)).toEqual({ enabled: true });
  });

  it('lists and registers plugins', async () => {
    mockFetch.mockResolvedValueOnce(jsonResponse([]));
    expect(await client.listPlugins()).toEqual([]);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/plugins');

    mockFetch.mockResolvedValueOnce(jsonResponse({ plugin: { id: 'hello' }, secret: 's3' }, 201));
    const res = await client.registerPlugin('http://127.0.0.1:9100');
    expect(res.secret).toBe('s3');
    const [url, init] = mockFetch.mock.calls[1];
    expect(url).toBe('/api/v1/admin/plugins');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body)).toEqual({ base_url: 'http://127.0.0.1:9100' });
  });

  it('approves with and without an explicit permission list', async () => {
    mockFetch.mockResolvedValue(jsonResponse({ plugin: { id: 'hello' }, token: 't' }));
    await client.approvePlugin('hello', ['items:publish']);
    let [url, init] = mockFetch.mock.calls[0];
    expect(url).toBe('/api/v1/admin/plugins/hello/approve');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body)).toEqual({ permissions: ['items:publish'] });

    await client.approvePlugin('hello');
    [url, init] = mockFetch.mock.calls[1];
    expect(init.body).toBeUndefined();
  });

  it('enables, disables and removes plugins', async () => {
    mockFetch.mockResolvedValueOnce(jsonResponse({ id: 'hello', status: 'disabled' }));
    await client.setPluginEnabled('hello', false);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/plugins/hello/disable');
    mockFetch.mockResolvedValueOnce(jsonResponse({ id: 'hello', status: 'enabled' }));
    await client.setPluginEnabled('hello', true);
    expect(mockFetch.mock.calls[1][0]).toBe('/api/v1/admin/plugins/hello/enable');

    mockFetch.mockResolvedValueOnce({ ok: true, status: 204, statusText: 'No Content', headers: new Headers() });
    await client.removePlugin('hello');
    expect(mockFetch.mock.calls[2][0]).toBe('/api/v1/admin/plugins/hello');
    expect(mockFetch.mock.calls[2][1].method).toBe('DELETE');

    mockFetch.mockResolvedValueOnce({ ok: true, status: 204, statusText: 'No Content', headers: new Headers() });
    await client.removePlugin('hello', true);
    expect(mockFetch.mock.calls[3][0]).toBe('/api/v1/admin/plugins/hello?purge=true');
  });

  it('fetches connection details and issues tokens, encoding the id', async () => {
    mockFetch.mockResolvedValueOnce(jsonResponse({ base_url: 'http://x', secret: 's' }));
    const conn = await client.getPluginConnection('a b');
    expect(conn.secret).toBe('s');
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/plugins/a%20b/connection');

    mockFetch.mockResolvedValueOnce(jsonResponse({ token: 'tok' }));
    expect((await client.issuePluginToken('hello')).token).toBe('tok');
    expect(mockFetch.mock.calls[1][0]).toBe('/api/v1/admin/plugins/hello/token');
    expect(mockFetch.mock.calls[1][1].method).toBe('POST');
  });

  it('describeApiError prefers the API message over the error code', async () => {
    mockFetch.mockResolvedValueOnce(
      jsonResponse({ error: 'PLUGIN_UNAVAILABLE', message: 'Plugin unavailable: connection failed' }, 503)
    );
    const err = await client.registerPlugin('http://x').catch((e) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err.message).toBe('PLUGIN_UNAVAILABLE');
    expect(describeApiError(err)).toBe('Plugin unavailable: connection failed');

    expect(describeApiError(new ApiError(500, 'boom'))).toBe('boom');
    expect(describeApiError(new Error('plain'))).toBe('plain');
    expect(describeApiError('weird')).toBe('Unexpected error');
  });
});

describe('Playlists API', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.restoreAllMocks();
  });

  it('fetches playlists with optional contains_item_id and forwards auth + unlock headers', async () => {
    const client = new ApiClient('http://localhost:8492');
    client.setToken('jwt-abc');
    client.storeUnlockToken('lib-priv', 'unlock-sig-1');

    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(
      async () =>
        new Response(JSON.stringify({ playlists: [] }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
    );

    await client.getPlaylists();
    expect(fetchSpy).toHaveBeenLastCalledWith(
      'http://localhost:8492/api/v1/playlists',
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: 'Bearer jwt-abc',
          'X-Kadr-Unlocked': 'unlock-sig-1',
        }),
      })
    );

    await client.getPlaylists(42);
    expect(fetchSpy).toHaveBeenLastCalledWith(
      'http://localhost:8492/api/v1/playlists?contains_item_id=42',
      expect.any(Object)
    );
  });

  it('calls create, get, update, delete, addItems, removeItem, and reorderItems endpoints', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-abc');

    const mockSummary = {
      id: 'pl-1',
      name: 'Sci-Fi',
      owner_user_id: 'u-1',
      owner_username: 'alex',
      is_public: false,
      is_editable: true,
      visible_item_count: 2,
      locked_item_count: 0,
      total_duration_seconds: 7200,
      cover_poster_urls: [],
      created_at: 100,
      updated_at: 200,
    };

    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
      if (init?.method === 'DELETE' && String(_url).endsWith('/playlists/pl-1')) {
        return new Response(null, { status: 204 });
      }
      if (String(_url).endsWith('/playlists') && init?.method === 'POST') {
        return new Response(JSON.stringify({ summary: mockSummary, items: [] }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (String(_url).endsWith('/playlists/pl-1') && (!init?.method || init.method === 'GET')) {
        return new Response(JSON.stringify({ summary: mockSummary, items: [] }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (String(_url).endsWith('/items') && init?.method === 'POST') {
        return new Response(
          JSON.stringify({ added_count: 2, skipped_duplicate_count: 0, summary: mockSummary }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        );
      }
      return new Response(JSON.stringify(mockSummary), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });

    const created = await client.createPlaylist({
      name: 'Sci-Fi',
      is_public: false,
      items: { item_ids: [10, 14] },
    });
    expect(created.summary.id).toBe('pl-1');
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists',
      expect.objectContaining({
        method: 'POST',
        body: JSON.stringify({ name: 'Sci-Fi', is_public: false, items: { item_ids: [10, 14] } }),
      })
    );

    const detail = await client.getPlaylist('pl-1');
    expect(detail.summary.name).toBe('Sci-Fi');
    expect(fetchSpy).toHaveBeenCalledWith('/api/v1/playlists/pl-1', expect.any(Object));

    const updated = await client.updatePlaylist('pl-1', { name: 'Updated', is_public: true });
    expect(updated.id).toBe('pl-1');
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists/pl-1',
      expect.objectContaining({
        method: 'PATCH',
        body: JSON.stringify({ name: 'Updated', is_public: true }),
      })
    );

    const added = await client.addPlaylistItems('pl-1', { show: { show_id: 50, season_number: 1 } });
    expect(added.added_count).toBe(2);
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists/pl-1/items',
      expect.objectContaining({
        method: 'POST',
        body: JSON.stringify({ show: { show_id: 50, season_number: 1 } }),
      })
    );

    await client.reorderPlaylistItems('pl-1', [14, 10]);
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists/pl-1/items/order',
      expect.objectContaining({
        method: 'PUT',
        body: JSON.stringify({ item_ids: [14, 10] }),
      })
    );

    await client.removePlaylistItem('pl-1', 10);
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists/pl-1/items/10',
      expect.objectContaining({ method: 'DELETE' })
    );

    await client.deletePlaylist('pl-1');
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/playlists/pl-1',
      expect.objectContaining({ method: 'DELETE' })
    );
  });
});

describe('Player, Storyboard & Watch-State API methods', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('appendMediaAuthParams preserves existing query params and appends token + unlocked', () => {
    const client = new ApiClient('http://localhost:8492');
    client.setToken('jwt-abc');
    client.storeUnlockToken('lib-priv', 'unlock-1');

    expect(client.appendMediaAuthParams('/api/v1/media/42/storyboard/0.jpg')).toBe(
      'http://localhost:8492/api/v1/media/42/storyboard/0.jpg?token=jwt-abc&unlocked=unlock-1'
    );
    expect(client.appendMediaAuthParams('/api/v1/media/42/frame?t=12&w=320')).toBe(
      'http://localhost:8492/api/v1/media/42/frame?t=12&w=320&token=jwt-abc&unlocked=unlock-1'
    );
  });

  it('builds HLS master URLs with codec, start_time, audio_track, and auth params', () => {
    const client = new ApiClient('');
    client.setToken('jwt-xyz');
    const url = client.getHlsMasterUrl(99, {
      videoCodec: 'none',
      audioCodec: 'aac',
      startTime: 125.8,
      audioTrack: 2,
    });
    expect(url).toBe(
      '/api/v1/media/99/hls/master.m3u8?video_codec=none&audio_codec=aac&start_time=125.8&audio_track=2&token=jwt-xyz'
    );
  });

  it('snaps getFramePreviewUrl timestamps down to 2-second increments', () => {
    const client = new ApiClient('');
    client.setToken('jwt-1');
    expect(client.getFramePreviewUrl(7, 15.9, 320)).toBe(
      '/api/v1/media/7/frame?t=14&w=320&token=jwt-1'
    );
  });

  it('chunks setPlaybackStatesBatch into <= 500 unique item IDs per PUT', async () => {
    const fetchMock = vi.fn().mockImplementation(async (_url: string, init?: RequestInit) => {
      const body = JSON.parse(String(init?.body));
      return new Response(
        JSON.stringify({ updated: body.item_ids.length, watched: body.watched }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    });
    vi.stubGlobal('fetch', fetchMock);

    const client = new ApiClient('');
    const ids = Array.from({ length: 620 }, (_, i) => i + 1);
    const res = await client.setPlaybackStatesBatch([...ids, 1, 2], true);

    expect(fetchMock).toHaveBeenCalledTimes(2);
    const firstBody = JSON.parse(String(fetchMock.mock.calls[0][1]?.body));
    const secondBody = JSON.parse(String(fetchMock.mock.calls[1][1]?.body));
    expect(firstBody.item_ids).toHaveLength(500);
    expect(secondBody.item_ids).toHaveLength(120);
    expect(res).toEqual({ updated: 620, watched: true });
  });

  it('parses getStoryboard 200 ready, 202 Retry-After generating, and 404 unavailable', async () => {
    const client = new ApiClient('');
    const manifest = {
      interval_ms: 10000,
      tile_width: 160,
      tile_height: 90,
      columns: 10,
      rows: 10,
      total_tiles: 12,
      sheets: [{ index: 0, url: '/api/v1/media/5/storyboard/0.jpg', first_tile: 0, tile_count: 12 }],
    };

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ status: 'generating' }), {
          status: 202,
          headers: { 'Content-Type': 'application/json', 'Retry-After': '7' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify(manifest), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: 'Not found' }), {
          status: 404,
          headers: { 'Content-Type': 'application/json' },
        })
      );
    vi.stubGlobal('fetch', fetchMock);

    expect(await client.getStoryboard(5)).toEqual({
      status: 'generating',
      retryAfterMs: 7000,
    });
    expect(await client.getStoryboard(5)).toEqual({
      status: 'ready',
      manifest,
    });
    expect(await client.getStoryboard(5)).toEqual({ status: 'unavailable' });
  });

  it('handles setPlaybackState, getAudioTracks, deleteHlsSession, and getStoryboardSheetUrl', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-sess');
    client.storeUnlockToken('lib-a', 'unlock-a');

    expect(client.getStoryboardSheetUrl('/api/v1/media/5/storyboard/0.jpg')).toBe(
      '/api/v1/media/5/storyboard/0.jpg?token=jwt-sess&unlocked=unlock-a'
    );
    expect(client.getFramePreviewUrl(5, 13.7, 320)).toBe(
      '/api/v1/media/5/frame?t=12&w=320&token=jwt-sess&unlocked=unlock-a'
    );
    expect(client.getFramePreviewUrl(5, Number.NaN, 320)).toBe(
      '/api/v1/media/5/frame?t=0&w=320&token=jwt-sess&unlocked=unlock-a'
    );
    expect(client.getFramePreviewUrl(5, Number.POSITIVE_INFINITY, 320)).toBe(
      '/api/v1/media/5/frame?t=0&w=320&token=jwt-sess&unlocked=unlock-a'
    );
    expect(client.getFramePreviewUrl(5, -8, 320)).toBe(
      '/api/v1/media/5/frame?t=0&w=320&token=jwt-sess&unlocked=unlock-a'
    );

    const mockState = {
      user_id: 'u-1',
      media_item_id: 12,
      playback_position_seconds: 0,
      watch_state: 'completed' as const,
      last_watched_at: 1700000000,
      play_count: 1,
    };
    const mockTracks = [
      {
        audio_index: 0,
        stream_index: 1,
        codec: 'aac',
        channels: 2,
        language: 'eng',
        is_default: true,
        is_commentary: false,
      },
    ];

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify(mockState), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify(mockTracks), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetchMock);

    const stateRes = await client.setPlaybackState(12, true);
    expect(stateRes).toEqual(mockState);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v1/playback/states/12');
    expect(fetchMock.mock.calls[0][1]).toMatchObject({
      method: 'PUT',
      body: JSON.stringify({ watched: true }),
    });

    const tracksRes = await client.getAudioTracks(12);
    expect(tracksRes).toEqual(mockTracks);
    expect(fetchMock.mock.calls[1][0]).toBe('/api/v1/items/12/audio-tracks');

    await client.deleteHlsSession(12, 'sess/1');
    expect(fetchMock.mock.calls[2][0]).toBe('/api/v1/media/12/hls/sessions/sess%2F1');
    expect(fetchMock.mock.calls[2][1]?.method).toBe('DELETE');
  });

  it('logs out and returns unavailable on getStoryboard 401, and short-circuits empty batch', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-expired');
    const fetchMock = vi.fn().mockResolvedValueOnce(new Response(null, { status: 401 }));
    vi.stubGlobal('fetch', fetchMock);

    expect(await client.getStoryboard(5)).toEqual({ status: 'unavailable' });
    expect(client.getToken()).toBeNull();

    expect(await client.setPlaybackStatesBatch([0, -3], false)).toEqual({
      updated: 0,
      watched: false,
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe('Favorites API & IsFavorite Filter AST', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.restoreAllMocks();
  });

  it('fetches favorites with query params and forwards auth + unlock headers', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-fav-123');
    client.storeUnlockToken('lib-priv', 'unlock-fav-1');

    const mockList = {
      items: [
        {
          favorited_at: 1700000100,
          duration_seconds: 8880,
          card: {
            id: 42,
            title: 'Inception',
            media_type: 'movie',
            is_favorite: true,
          },
        },
      ],
      total_count: 1,
      locked_item_count: 0,
    };

    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(
      async () =>
        new Response(JSON.stringify(mockList), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
    );

    const res = await client.getFavorites({
      item_type: 'movie',
      sort: 'favorited_at:desc',
      limit: 40,
      offset: 0,
    });
    expect(res).toEqual(mockList);
    expect(fetchSpy).toHaveBeenCalledWith(
      '/api/v1/favorites?item_type=movie&sort=favorited_at%3Adesc&limit=40&offset=0',
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: 'Bearer jwt-fav-123',
          'X-Kadr-Unlocked': 'unlock-fav-1',
        }),
      })
    );

    await client.getFavorites();
    expect(fetchSpy).toHaveBeenLastCalledWith('/api/v1/favorites', expect.any(Object));
  });

  it('adds and removes favorites via PUT and DELETE /api/v1/favorites/{id}', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-fav-123');

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ item_id: 42, is_favorite: true }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ item_id: 42, is_favorite: false }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      );
    vi.stubGlobal('fetch', fetchMock);

    const added = await client.addFavorite(42);
    expect(added).toEqual({ item_id: 42, is_favorite: true });
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v1/favorites/42');
    expect(fetchMock.mock.calls[0][1]?.method).toBe('PUT');

    const removed = await client.removeFavorite(42);
    expect(removed).toEqual({ item_id: 42, is_favorite: false });
    expect(fetchMock.mock.calls[1][0]).toBe('/api/v1/favorites/42');
    expect(fetchMock.mock.calls[1][1]?.method).toBe('DELETE');
  });

  it('validates and normalizes is_favorite conditions in parseFilterNodeJson', async () => {
    const { parseFilterNodeJson } = await import('../types/filterAst');

    const omittedOp = parseFilterNodeJson(
      JSON.stringify({
        kind: 'rule',
        condition: { field: 'is_favorite', value: true },
      })
    );
    expect(omittedOp.error).toBeNull();
    expect(omittedOp.node).toEqual({
      kind: 'rule',
      condition: { field: 'is_favorite', op: 'eq', value: true },
    });

    const explicitOp = parseFilterNodeJson(
      JSON.stringify({
        kind: 'rule',
        condition: { field: 'is_favorite', op: 'eq', value: false },
      })
    );
    expect(explicitOp.error).toBeNull();
    expect(explicitOp.node).toEqual({
      kind: 'rule',
      condition: { field: 'is_favorite', op: 'eq', value: false },
    });

    const badValue = parseFilterNodeJson(
      JSON.stringify({
        kind: 'rule',
        condition: { field: 'is_favorite', op: 'eq', value: 'yes' },
      })
    );
    expect(badValue.node).toBeNull();
    expect(badValue.error).toMatch(/is_favorite/i);

    const badOp = parseFilterNodeJson(
      JSON.stringify({
        kind: 'rule',
        condition: { field: 'is_favorite', op: 'neq', value: true },
      })
    );
    expect(badOp.node).toBeNull();
    expect(badOp.error).toMatch(/is_favorite/i);
  });
});

describe('Scoped Screens, Widget Data & Layout Scope Helpers', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.restoreAllMocks();
  });

  it('requests getScreen with target_device, local_time, unhydrated, and scope_user_id while keeping 1-arg calls unchanged', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-scope');

    const fetchMock = vi.fn().mockImplementation(
      async () =>
        new Response(
          JSON.stringify({
            id: 'home',
            title: 'Home',
            widgets: [],
            resolved_scope: {
              target_device: 'web',
              is_exact_override: false,
            },
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }
        )
    );
    vi.stubGlobal('fetch', fetchMock);

    await client.getScreen('home');
    expect(fetchMock.mock.calls[0][0]).toBe('/api/v1/screens/home');

    await client.getScreen('home', false, {
      targetDevice: 'web',
      localTime: '23:15',
    });
    expect(fetchMock.mock.calls[1][0]).toBe(
      '/api/v1/screens/home?target_device=web&local_time=23%3A15'
    );

    await client.getScreen('home', true, {
      scopeUserId: 'me',
      targetDevice: 'tv',
    });
    expect(fetchMock.mock.calls[2][0]).toBe(
      '/api/v1/screens/home?unhydrated=true&scope_user_id=me&target_device=tv'
    );
  });

  it('appends scope_user_id and target_device on saveScreen, deleteScreen, and getWidgetData', async () => {
    const client = new ApiClient('');
    client.setToken('jwt-scope');

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            id: 'home',
            title: 'Alice Mobile',
            widgets: [],
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }
        )
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ message: 'Scoped layout override reset' }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }
        )
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            widget_id: 'night_list',
            items: [{ id: 7, title: 'Arrival', media_type: 'movie', duration_seconds: 6960 }],
          }),
          {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }
        )
      );
    vi.stubGlobal('fetch', fetchMock);

    await client.saveScreen(
      'home',
      { id: 'home', title: 'Alice Mobile', widgets: [] },
      { scopeUserId: 'me', targetDevice: 'mobile' }
    );
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/v1/screens/home?scope_user_id=me&target_device=mobile'
    );
    expect(fetchMock.mock.calls[0][1]?.method).toBe('PUT');

    const delRes = await client.deleteScreen('home', {
      scopeUserId: 'me',
      targetDevice: 'mobile',
    });
    expect(delRes).toEqual({ message: 'Scoped layout override reset' });
    expect(fetchMock.mock.calls[1][0]).toBe(
      '/api/v1/screens/home?scope_user_id=me&target_device=mobile'
    );
    expect(fetchMock.mock.calls[1][1]?.method).toBe('DELETE');

    const items = await client.getWidgetData(
      'night_list',
      1,
      10,
      'title:asc',
      'home',
      'mobile'
    );
    expect(items).toHaveLength(1);
    expect(fetchMock.mock.calls[2][0]).toBe(
      '/api/v1/widgets/night_list/data?offset=10&limit=10&sort=title%3Aasc&screen_id=home&target_device=mobile'
    );
  });
});

describe('Public Auto-Enrich API & Helpers', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('collectCardsNeedingEnrich selects deduplicated movie/show/anime cards lacking real posters', () => {
    const client = new ApiClient('');
    const cards = [
      { id: 1, title: 'Dune', media_type: 'movie', poster_url: '/p/1', poster_is_placeholder: true },
      { id: 2, title: 'Blade Runner', media_type: 'movie', poster_url: '/p/2?v=9', poster_is_placeholder: false },
      { id: 3, title: 'Severance', media_type: 'show' },
      { id: 4, title: 'Spirited Away', media_type: 'anime', poster_url: '   ' },
      { id: 1, title: 'Dune Duplicate', media_type: 'movie' },
      { id: 5, title: 'Clip', media_type: 'home_videos' },
      { id: 6, title: 'News', media_type: 'live_channel' },
    ];
    expect(collectCardsNeedingEnrich(cards)).toEqual([1, 3, 4]);
    expect(client.collectCardsNeedingEnrich(cards)).toEqual([1, 3, 4]);
  });

  it('calls autoEnrichItem, caps autoEnrichBatch to 24 newly unseen IDs per pass while leaving remaining IDs unmarked, swallows errors, and calls autoEnrichLibrary', async () => {
    const client = new ApiClient('http://localhost:8492');
    const fetchMock = vi
      .fn()
      // autoEnrichItem(42, true)
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            status: 'updated',
            details: {
              card: { id: 42, title: 'Arrival', media_type: 'movie' },
              overview: 'Alien linguistics',
              genres: ['Sci-Fi'],
              stream_url: '/api/v1/stream/42',
            },
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        )
      )
      // autoEnrichBatch pass 1 (first 24 of 30 items) -> 202
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ queued: 24 }), {
          status: 202,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      // autoEnrichBatch pass 2 (remaining 6 of 30 items) -> network error swallowed
      .mockRejectedValueOnce(new Error('network blip'))
      // autoEnrichLibrary
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ scanned: 10, matched: 7, skipped: 3, errors: 0 }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        )
      );

    vi.stubGlobal('fetch', fetchMock);

    const itemRes = await client.autoEnrichItem(42, true);
    expect(itemRes.status).toBe('updated');
    expect(fetchMock.mock.calls[0][0]).toBe(
      'http://localhost:8492/api/v1/items/42/auto-enrich'
    );
    expect(JSON.parse(fetchMock.mock.calls[0][1]?.body as string)).toEqual({
      force: true,
    });

    const thirtyIds = Array.from({ length: 30 }, (_, idx) => idx + 100);
    // Pass 1: caps to at most 24 IDs in a single request; IDs 124..129 remain unmarked
    const batchRes1 = await client.autoEnrichBatch(thirtyIds);
    expect(batchRes1).toEqual({ queued: 24 });
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(JSON.parse(fetchMock.mock.calls[1][1]?.body as string).item_ids).toEqual(
      thirtyIds.slice(0, 24)
    );

    // Re-passing only the first 24 IDs is a no-op
    const repeatFirst24 = await client.autoEnrichBatch(thirtyIds.slice(0, 24));
    expect(repeatFirst24).toEqual({ queued: 0 });
    expect(fetchMock).toHaveBeenCalledTimes(2);

    // Pass 2: picks up the remaining 6 previously unmarked IDs (and swallows network blip)
    const batchRes2 = await client.autoEnrichBatch(thirtyIds);
    expect(batchRes2).toEqual({ queued: 0 });
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(JSON.parse(fetchMock.mock.calls[2][1]?.body as string).item_ids).toEqual(
      thirtyIds.slice(24, 30)
    );

    // Pass 3: all 30 IDs are now marked checked
    const batchRes3 = await client.autoEnrichBatch(thirtyIds);
    expect(batchRes3).toEqual({ queued: 0 });
    expect(fetchMock).toHaveBeenCalledTimes(3);

    const libRes = await client.autoEnrichLibrary('lib movies');
    expect(libRes.matched).toBe(7);
    expect(fetchMock.mock.calls[3][0]).toBe(
      'http://localhost:8492/api/v1/admin/libraries/lib%20movies/auto-enrich'
    );
  });
});

describe('Playback Error Telemetry & Admin API', () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('sanitizeDiagnosticText redacts token, unlock_token, unlock_tokens, and unlocked parameters', () => {
    expect(
      sanitizeDiagnosticText(
        'failed src=/api/v1/stream/1?token=jwt123&unlock_token=ul456&unlock_tokens=ul789,ul012&unlocked=lib789 status=500'
      )
    ).toBe(
      'failed src=/api/v1/stream/1?token=[REDACTED]&unlock_token=[REDACTED]&unlock_tokens=[REDACTED]&unlocked=[REDACTED] status=500'
    );
  });

  it('reportPlaybackError posts sanitized payload with Bearer header and swallows 401/network errors without logging out', async () => {
    const client = new ApiClient('http://localhost:8492');
    client.setToken('jwt-live');
    client.setUser({ id: 'u1', username: 'boody', role: 'admin' });
    const logoutSpy = vi.spyOn(client, 'logout');

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response(JSON.stringify({ id: 1 }), { status: 201 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ error: 'Unauthorized' }), { status: 401 }))
      .mockRejectedValueOnce(new Error('offline'));
    vi.stubGlobal('fetch', fetchMock);

    await client.reportPlaybackError({
      severity: 'warning',
      client_name: 'Web',
      driver: 'HTML5 Video',
      media_item_id: 42,
      error_code: 'DIRECT_TO_HLS_FALLBACK',
      message: 'Failed /api/v1/stream/42?token=jwt-live',
      details: 'url=/api/v1/stream/42?unlock_token=pin-secret',
    });

    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('http://localhost:8492/api/v1/playback/errors');
    expect(init.method).toBe('POST');
    expect(init.headers).toEqual({
      'Content-Type': 'application/json',
      Authorization: 'Bearer jwt-live',
    });
    const sent = JSON.parse(init.body as string);
    expect(sent.message).toBe('Failed /api/v1/stream/42?token=[REDACTED]');
    expect(sent.details).toBe('url=/api/v1/stream/42?unlock_token=[REDACTED]');

    // 401 response must NOT call logout or throw
    await expect(
      client.reportPlaybackError({
        error_code: 'VIDEO_ELEMENT_ERROR',
        message: 'decode error',
      })
    ).resolves.toBeUndefined();
    expect(logoutSpy).not.toHaveBeenCalled();
    expect(client.getToken()).toBe('jwt-live');

    // Network rejection must NOT throw
    await expect(
      client.reportPlaybackError({
        error_code: 'VIDEO_ELEMENT_ERROR',
        message: 'decode error 2',
      })
    ).resolves.toBeUndefined();

    // Missing token is a silent no-op
    client.setToken(null);
    await client.reportPlaybackError({
      error_code: 'VIDEO_ELEMENT_ERROR',
      message: 'no token',
    });
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });

  it('getPlaybackErrors and clearPlaybackErrors hit admin endpoints with query filters', async () => {
    const client = new ApiClient('http://localhost:8492');
    client.setToken('admin-jwt');

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ items: [] }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ items: [{ id: 5, error_code: 'HLS_JS_FATAL_ERROR' }] }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ deleted: 3 }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      );
    vi.stubGlobal('fetch', fetchMock);

    const allRes = await client.getPlaybackErrors();
    expect(allRes.items).toEqual([]);
    expect(fetchMock.mock.calls[0][0]).toBe(
      'http://localhost:8492/api/v1/system/playback-errors'
    );

    const filteredRes = await client.getPlaybackErrors({
      limit: 50,
      severity: 'error',
      source: 'client',
    });
    expect(filteredRes.items).toHaveLength(1);
    expect(fetchMock.mock.calls[1][0]).toBe(
      'http://localhost:8492/api/v1/system/playback-errors?limit=50&severity=error&source=client'
    );

    const clearRes = await client.clearPlaybackErrors();
    expect(clearRes).toEqual({ deleted: 3 });
    expect(fetchMock.mock.calls[2][0]).toBe(
      'http://localhost:8492/api/v1/system/playback-errors'
    );
    expect(fetchMock.mock.calls[2][1]?.method).toBe('DELETE');
  });
});

describe('User Lifecycle & Self-Service Profile API', () => {
  let client: ApiClient;
  let mockFetch: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    mockFetch = vi.fn();
    globalThis.fetch = mockFetch;
    client = new ApiClient();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('loginWithPin preserves has_pin and avatar_color from res.user', async () => {
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () =>
        JSON.stringify({
          token: 'pinless-jwt-1',
          user_id: 'kids-1',
          username: 'Kids',
          role: 'standard',
          user: {
            id: 'kids-1',
            username: 'Kids',
            role: 'standard',
            has_pin: false,
            avatar_color: '#10B981',
          },
        }),
    });

    const res = await client.loginWithPin('', 'kids-1');
    expect(res).toEqual({
      token: 'pinless-jwt-1',
      user: {
        id: 'kids-1',
        username: 'Kids',
        role: 'standard',
        has_pin: false,
        avatar_color: '#10B981',
      },
    });
    expect(client.getToken()).toBe('pinless-jwt-1');
    expect(client.getUser()).toEqual({
      id: 'kids-1',
      username: 'Kids',
      role: 'standard',
      has_pin: false,
      avatar_color: '#10B981',
    });
  });

  it('updateMyProfile sends PATCH /api/v1/users/me and updates localStorage token and user', async () => {
    client.setToken('old-token');
    client.setUser({ id: 'u-1', username: 'oldname', role: 'standard', has_pin: true });

    const responsePayload = {
      profile: {
        id: 'u-1',
        username: 'Layla',
        role: 'standard' as const,
        has_pin: false,
        avatar_color: '#E50914',
      },
      token: 'rotated-jwt-token',
      user: {
        id: 'u-1',
        username: 'Layla',
        role: 'standard' as const,
        has_pin: false,
        avatar_color: '#E50914',
      },
    };

    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () => JSON.stringify(responsePayload),
    });

    const res = await client.updateMyProfile({
      username: 'Layla',
      avatar_color: '#E50914',
      current_pin: '1234',
      clear_pin: true,
    });

    expect(res).toEqual(responsePayload);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    const [url, init] = mockFetch.mock.calls[0];
    expect(url).toBe('/api/v1/users/me');
    expect(init.method).toBe('PATCH');
    expect(JSON.parse(init.body as string)).toEqual({
      username: 'Layla',
      avatar_color: '#E50914',
      current_pin: '1234',
      clear_pin: true,
    });

    expect(client.getToken()).toBe('rotated-jwt-token');
    expect(client.getUser()).toEqual(responsePayload.user);
  });

  it('updateUser sends PATCH /api/v1/users/{id} and updates localStorage only when res.token is returned', async () => {
    client.setToken('admin-orig-token');
    client.setUser({ id: 'admin-1', username: 'admin', role: 'admin', has_pin: true });

    // 1. Editing another user: no token returned -> localStorage stays untouched
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () =>
        JSON.stringify({
          profile: {
            id: 'user/2',
            username: 'Guest',
            role: 'standard',
            has_pin: false,
          },
        }),
    });

    const otherRes = await client.updateUser('user/2', { username: 'Guest', clear_pin: true });
    expect(otherRes.profile.username).toBe('Guest');
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/users/user%2F2');
    expect(mockFetch.mock.calls[0][1]?.method).toBe('PATCH');
    expect(client.getToken()).toBe('admin-orig-token');
    expect(client.getUser()?.username).toBe('admin');

    // 2. Admin editing own profile: token & user returned -> localStorage updated
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () =>
        JSON.stringify({
          profile: {
            id: 'admin-1',
            username: 'ChiefAdmin',
            role: 'admin',
            has_pin: true,
            avatar_color: '#6366F1',
          },
          token: 'admin-rotated-token',
          user: {
            id: 'admin-1',
            username: 'ChiefAdmin',
            role: 'admin',
            has_pin: true,
            avatar_color: '#6366F1',
          },
        }),
    });

    const selfRes = await client.updateUser('admin-1', {
      username: 'ChiefAdmin',
      avatar_color: '#6366F1',
    });
    expect(selfRes.token).toBe('admin-rotated-token');
    expect(client.getToken()).toBe('admin-rotated-token');
    expect(client.getUser()).toEqual({
      id: 'admin-1',
      username: 'ChiefAdmin',
      role: 'admin',
      has_pin: true,
      avatar_color: '#6366F1',
    });
  });

  it('deleteUser sends DELETE /api/v1/users/{id}', async () => {
    client.setToken('admin-jwt');
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () => JSON.stringify({ deleted: true, id: 'user/2' }),
    });

    const res = await client.deleteUser('user/2');
    expect(res).toEqual({ deleted: true, id: 'user/2' });
    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/users/user%2F2');
    expect(mockFetch.mock.calls[0][1]?.method).toBe('DELETE');
  });

  it('preserves active session token and user when updateMyProfile returns 401 INVALID_CURRENT_PIN', async () => {
    client.setToken('active-jwt-token');
    client.setUser({ id: 'u-1', username: 'layla', role: 'standard', has_pin: true });

    mockFetch.mockResolvedValueOnce({
      ok: false,
      status: 401,
      statusText: 'Unauthorized',
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({
        error: 'Current PIN is incorrect',
        code: 'INVALID_CURRENT_PIN',
      }),
    });

    await expect(
      client.updateMyProfile({ current_pin: '0000', new_pin: '1111' })
    ).rejects.toThrow('Current PIN is incorrect');

    expect(client.getToken()).toBe('active-jwt-token');
    expect(client.getUser()?.username).toBe('layla');
  });

  it('getAdminUsers calls GET /api/v1/users and returns admin user views with library access', async () => {
    client.setToken('admin-jwt');
    const adminUsers: User[] = [
      {
        id: 'admin-1',
        username: 'admin',
        role: 'admin',
        has_pin: true,
        library_access_mode: 'all',
        allowed_library_ids: [],
        created_at: 1700000000,
      },
      {
        id: 'kids-1',
        username: 'Kids',
        role: 'standard',
        has_pin: false,
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids'],
        created_at: 1700000100,
      },
    ];

    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () => JSON.stringify(adminUsers),
    });

    const res = await client.getAdminUsers();
    expect(res).toEqual(adminUsers);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/users');
    expect(mockFetch.mock.calls[0][1]?.headers).toMatchObject({
      Authorization: 'Bearer admin-jwt',
    });
  });

  it('describeApiError maps LIBRARY_FORBIDDEN, ADMIN_CANNOT_BE_RESTRICTED, and UNKNOWN_LIBRARY to friendly messages', () => {
    expect(
      describeApiError(
        new ApiError(403, 'LIBRARY_FORBIDDEN', {
          error: 'LIBRARY_FORBIDDEN',
          code: 'LIBRARY_FORBIDDEN',
        })
      )
    ).toBe('This profile does not have access to that library.');

    expect(
      describeApiError(
        new ApiError(400, 'Administrator accounts cannot have restricted library access', {
          error: 'Administrator accounts cannot have restricted library access',
          code: 'ADMIN_CANNOT_BE_RESTRICTED',
        })
      )
    ).toBe('Administrator profiles always have access to all libraries.');

    expect(
      describeApiError(
        new ApiError(400, 'Unknown library: lib-missing', {
          error: 'Unknown library: lib-missing',
          code: 'UNKNOWN_LIBRARY',
        })
      )
    ).toBe('One or more selected libraries no longer exist.');

    expect(describeApiError(new ApiError(403, 'LIBRARY_FORBIDDEN'))).toBe(
      'This profile does not have access to that library.'
    );
  });
});

describe('Initial First-Run Setup API', () => {
  let client: ApiClient;
  let mockFetch: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    mockFetch = vi.fn();
    globalThis.fetch = mockFetch;
    client = new ApiClient();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('completeSetup sends POST /api/v1/setup, persists token and user, and returns InitialSetupResponse', async () => {
    const setupResponse = {
      token: 'setup-admin-jwt-123',
      user: {
        id: 'admin-uuid-1',
        username: 'Boody',
        role: 'admin' as const,
        has_pin: true,
        avatar_color: '#E50914',
        library_access_mode: 'all' as const,
      },
      server_name: 'Living Room Cinema',
    };

    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 201,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () => JSON.stringify(setupResponse),
    });

    const res = await client.completeSetup({
      username: 'Boody',
      pin: '4826',
      avatar_color: '#E50914',
      server_name: 'Living Room Cinema',
    });

    expect(res).toEqual(setupResponse);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    const [url, init] = mockFetch.mock.calls[0];
    expect(url).toBe('/api/v1/setup');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body as string)).toEqual({
      username: 'Boody',
      pin: '4826',
      avatar_color: '#E50914',
      server_name: 'Living Room Cinema',
    });

    expect(client.getToken()).toBe('setup-admin-jwt-123');
    expect(client.getUser()).toEqual(setupResponse.user);
  });

  it('clearToken clears both stored token and cached user from localStorage', () => {
    client.setToken('stale-jwt');
    client.setUser({ id: 'stale-1', username: 'admin', role: 'admin' });

    client.clearToken();

    expect(client.getToken()).toBeNull();
    expect(client.getUser()).toBeNull();
  });

  it('describeApiError maps SETUP_ALREADY_COMPLETED and INVALID_SERVER_NAME to clear messages', () => {
    expect(
      describeApiError(
        new ApiError(409, 'Initial server setup has already been completed', {
          error: 'Initial server setup has already been completed',
          code: 'SETUP_ALREADY_COMPLETED',
        })
      )
    ).toBe('Initial setup has already been completed. Please sign in with an existing profile.');

    expect(
      describeApiError(
        new ApiError(400, 'Server name must be 1..=80 characters', {
          error: 'Server name must be 1..=80 characters',
          code: 'INVALID_SERVER_NAME',
        })
      )
    ).toBe('Please enter a valid server name (1–80 characters).');
  });
});

describe('ApiClient maintenance, backups & cache GC', () => {
  let client: ApiClient;
  let mockFetch: ReturnType<typeof vi.fn>;

  const jsonResponse = (body: unknown, status = 200) => ({
    ok: status >= 200 && status < 300,
    status,
    statusText: 'OK',
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => body,
    text: async () => JSON.stringify(body),
  });

  beforeEach(() => {
    localStorage.clear();
    mockFetch = vi.fn();
    globalThis.fetch = mockFetch;
    client = new ApiClient();
    client.setToken('admin-jwt-token');
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('fetches maintenance status and updates maintenance settings', async () => {
    const statusPayload = {
      settings: {
        backup_schedule: 'off' as const,
        backup_retention: 7,
        last_scheduled_backup_at: null,
        last_gc_at: null,
      },
      storage: {
        database_bytes: 524288,
        backups_bytes: 262144,
        total_cache_bytes: 1048576,
        thumbnails: { bytes: 204800, file_count: 5 },
        artwork: { bytes: 409600, file_count: 4 },
        storyboards: { bytes: 307200, file_count: 2 },
        subtitles: { bytes: 81920, file_count: 3 },
        subtitles_cache: { bytes: 45056, file_count: 3 },
      },
      backups: [
        {
          filename: 'kadr-manual-20261211-200000.db',
          kind: 'manual' as const,
          size_bytes: 262144,
          created_at: 1797019200,
        },
      ],
    };

    mockFetch.mockResolvedValueOnce(jsonResponse(statusPayload));
    const status = await client.getMaintenanceStatus();
    expect(status).toEqual(statusPayload);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/maintenance/status');
    expect(mockFetch.mock.calls[0][1].headers.Authorization).toBe('Bearer admin-jwt-token');

    const updatedSettings = {
      backup_schedule: 'daily' as const,
      backup_retention: 14,
      last_scheduled_backup_at: null,
      last_gc_at: null,
    };
    mockFetch.mockResolvedValueOnce(jsonResponse(updatedSettings));
    const saved = await client.updateMaintenanceSettings({
      backup_schedule: 'daily',
      backup_retention: 14,
    });
    expect(saved).toEqual(updatedSettings);
    const [url, init] = mockFetch.mock.calls[1];
    expect(url).toBe('/api/v1/admin/maintenance/settings');
    expect(init.method).toBe('PUT');
    expect(JSON.parse(init.body)).toEqual({
      backup_schedule: 'daily',
      backup_retention: 14,
    });
  });

  it('creates, downloads, and deletes vault backups', async () => {
    const createdEntry = {
      backup: {
        filename: 'kadr-manual-20261211-210000.db',
        kind: 'manual' as const,
        size_bytes: 300000,
        created_at: 1797022800,
      },
    };
    mockFetch.mockResolvedValueOnce(jsonResponse(createdEntry, 201));
    const created = await client.createBackup();
    expect(created).toEqual(createdEntry);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/backups');
    expect(mockFetch.mock.calls[0][1].method).toBe('POST');

    const fakeBlob = new Blob(['SQLite format 3\0'], { type: 'application/vnd.sqlite3' });
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/vnd.sqlite3' }),
      blob: async () => fakeBlob,
    });
    const downloaded = await client.downloadBackup('kadr-manual-20261211-210000.db');
    expect(downloaded).toBe(fakeBlob);
    expect(mockFetch.mock.calls[1][0]).toBe(
      '/api/v1/admin/backups/kadr-manual-20261211-210000.db'
    );
    expect(mockFetch.mock.calls[1][1].method).toBe('GET');
    expect(mockFetch.mock.calls[1][1].headers.Authorization).toBe('Bearer admin-jwt-token');

    // Download error handling preserves ApiError status, details, and code
    mockFetch.mockResolvedValueOnce({
      ok: false,
      status: 404,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({ code: 'NOT_FOUND', error: 'Backup not found' }),
    });
    await expect(client.downloadBackup('missing.db')).rejects.toMatchObject({
      status: 404,
      code: 'NOT_FOUND',
      message: 'Backup not found',
      details: { code: 'NOT_FOUND', error: 'Backup not found' },
    });

    // Delete backup (204 No Content)
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 204,
      headers: new Headers(),
    });
    await client.deleteBackup('kadr-manual-20261211-210000.db');
    expect(mockFetch.mock.calls[3][0]).toBe(
      '/api/v1/admin/backups/kadr-manual-20261211-210000.db'
    );
    expect(mockFetch.mock.calls[3][1].method).toBe('DELETE');
  });

  it('restores from vault backup and from uploaded file (including error codes)', async () => {
    const restoreRes = {
      restored_from: 'kadr-manual-20261211-210000.db',
      safety_backup: {
        filename: 'kadr-pre-restore-20261211-211000.db',
        kind: 'pre_restore' as const,
        size_bytes: 310000,
        created_at: 1797023400,
      },
      reconciled_dangling_subtitles: 1,
      reconciled_dangling_artwork: 2,
      session_token: 'rotated-admin-jwt',
      requires_relogin: false,
    };

    mockFetch.mockResolvedValueOnce(jsonResponse(restoreRes));
    const res1 = await client.restoreBackup('kadr-manual-20261211-210000.db');
    expect(res1).toEqual(restoreRes);
    expect(mockFetch.mock.calls[0][0]).toBe(
      '/api/v1/admin/backups/kadr-manual-20261211-210000.db/restore'
    );
    expect(mockFetch.mock.calls[0][1].method).toBe('POST');

    const uploadBlob = new Blob(['SQLite format 3\0'], { type: 'application/octet-stream' });
    mockFetch.mockResolvedValueOnce({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({
        ...restoreRes,
        restored_from: 'my backup.db',
      }),
    });
    const res2 = await client.restoreBackupUpload(uploadBlob, 'my backup.db');
    expect(res2.restored_from).toBe('my backup.db');
    expect(mockFetch.mock.calls[1][0]).toBe(
      '/api/v1/admin/backups/restore-upload?filename=my%20backup.db'
    );
    expect(mockFetch.mock.calls[1][1].method).toBe('POST');
    expect(mockFetch.mock.calls[1][1].headers).toMatchObject({
      'Content-Type': 'application/octet-stream',
      Authorization: 'Bearer admin-jwt-token',
    });
    expect(mockFetch.mock.calls[1][1].body).toBe(uploadBlob);

    // Upload error preserves ApiError status and code
    mockFetch.mockResolvedValueOnce({
      ok: false,
      status: 400,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({
        code: 'BACKUP_NO_ADMIN',
        error: 'Backup contains no administrator user account',
      }),
    });
    await expect(client.restoreBackupUpload(uploadBlob)).rejects.toMatchObject({
      status: 400,
      code: 'BACKUP_NO_ADMIN',
      message: 'Backup contains no administrator user account',
    });
  });

  it('runs cache GC in dry-run and live cleanup modes', async () => {
    const gcReport = {
      dry_run: true,
      total_orphan_files: 6,
      total_reclaimed_bytes: 2097152,
      dangling_db_rows_cleaned: 0,
      thumbnails: { orphan_files: 2, reclaimed_bytes: 524288 },
      artwork: { orphan_files: 1, reclaimed_bytes: 524288 },
      storyboards: { orphan_files: 1, reclaimed_bytes: 524288 },
      subtitles: { orphan_files: 1, reclaimed_bytes: 262144 },
      subtitles_cache: { orphan_files: 1, reclaimed_bytes: 262144 },
    };

    mockFetch.mockResolvedValueOnce(jsonResponse(gcReport));
    const dryRes = await client.runCacheGc(true);
    expect(dryRes).toEqual(gcReport);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/v1/admin/cache/gc');
    expect(mockFetch.mock.calls[0][1].method).toBe('POST');
    expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ dry_run: true });

    mockFetch.mockResolvedValueOnce(jsonResponse({ ...gcReport, dry_run: false, dangling_db_rows_cleaned: 2 }));
    const liveRes = await client.runCacheGc(false);
    expect(liveRes.dry_run).toBe(false);
    expect(liveRes.dangling_db_rows_cleaned).toBe(2);
    expect(JSON.parse(mockFetch.mock.calls[1][1].body)).toEqual({ dry_run: false });
  });
});






