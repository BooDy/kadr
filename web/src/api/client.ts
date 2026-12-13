import type {
  AddPlaylistItemsPayload,
  AddPlaylistItemsResponse,
  AdminUpdateUserPayload,
  AdminUpdateUserResponse,
  ApplyTmdbPayload,
  ApprovePluginResponse,
  AudioStreamInfo,
  AutoEnrichItemResponse,
  BackupEntry,
  BatchWatchStateResponse,
  CacheGcReport,
  CardViewModel,
  CatalogFacets,
  CreateLibraryPayload,
  CreatePlaylistPayload,
  CreateScreenPayload,
  CreateUserPayload,
  DiscoveryResponse,
  DownloadSubtitleRequest,
  EnrichLibraryResponse,
  FavoriteStatusResponse,
  FavoritesListResponse,
  FavoritesQueryParams,
  FsBrowseResponse,
  HlsUrlOptions,
  InitialSetupPayload,
  InitialSetupResponse,
  ItemDetailsPayload,
  Library,
  LibraryFolderResponse,
  MaintenanceSettings,
  MaintenanceStatusResponse,
  MetadataSettings,
  OnlineSubtitleSearchResponse,
  PlaybackErrorRecord,
  PlaybackErrorReport,
  PlaybackErrorsQueryParams,
  PlaybackSessionResponse,
  PlaybackState,
  PlaylistDetail,
  PlaylistSummary,
  PluginConnection,
  PluginPermission,
  PluginRecord,
  PluginSettings,
  RegisterPluginResponse,
  RestoreBackupResponse,
  InstallPluginPayload,
  InstallPluginResponse,
  UpdatePluginResponse,
  ScanResultResponse,
  ScreenLayout,
  ScreenRequestOptions,
  ScreenScopeOptions,
  ScreenSummary,
  SearchParams,
  SearchResponse,
  StoryboardFetchResult,
  StoryboardManifest,
  StoryboardSheet,
  SubtitleSettings,
  SubtitleTrack,
  SystemConfig,
  TargetDevice,
  TelemetrySnapshot,
  TmdbSearchResponse,
  UnlockLibraryResponse,
  UpdateConfigPayload,
  UpdateItemMetadataPayload,
  UpdateLibraryPayload,
  UpdateMaintenanceSettingsPayload,
  UpdateMetadataSettingsPayload,
  UpdatePlaylistPayload,
  UpdatePluginSettingsPayload,
  UpdateSelfProfilePayload,
  UpdateSelfProfileResponse,
  UpdateSubtitleSettingsPayload,
  User,
  WidgetDataResponse,
  WidgetPreviewRequest,
  WidgetPreviewResponse,
} from '../types';

export class ApiError extends Error {
  public status: number;
  public details?: unknown;
  public code?: string;

  constructor(status: number, message: string, details?: unknown, code?: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.details = details;
    this.code =
      code ??
      (details &&
      typeof details === 'object' &&
      'code' in details &&
      typeof (details as { code: unknown }).code === 'string'
        ? (details as { code: string }).code
        : undefined);
  }
}

export function extractLockedLibraryId(err: unknown): string | null {
  if (!(err instanceof ApiError) || err.status !== 403) {
    return null;
  }
  const detailsObj =
    err.details && typeof err.details === 'object'
      ? (err.details as Record<string, unknown>)
      : null;
  const code =
    err.code ??
    (typeof detailsObj?.code === 'string' ? detailsObj.code : undefined) ??
    (typeof detailsObj?.error === 'string' ? detailsObj.error : undefined);
  if (code !== 'LIBRARY_LOCKED' && err.message !== 'LIBRARY_LOCKED') {
    return null;
  }
  const libraryId =
    typeof detailsObj?.library_id === 'string' ? detailsObj.library_id.trim() : '';
  return libraryId ? libraryId : null;
}

export const TOKEN_STORAGE_KEY = 'kadr_token';
export const USER_STORAGE_KEY = 'kadr_user';
export const UNLOCKED_LIBRARIES_STORAGE_KEY = 'kadr_unlocked_libraries';

export function sanitizeDiagnosticText(input: string): string {
  return input.replace(/((?:unlock_)?tokens?|unlocked)=([^&\s"'|]+)/gi, '$1=[REDACTED]');
}

const AUTO_ENRICH_MEDIA_TYPES = new Set(['movie', 'show', 'anime']);
const AUTO_ENRICH_BATCH_CHUNK_SIZE = 24;

export function collectCardsNeedingEnrich(cards: CardViewModel[]): number[] {
  const seen = new Set<number>();
  const ids: number[] = [];
  for (const card of cards) {
    if (!card || !Number.isInteger(card.id) || card.id <= 0) continue;
    if (seen.has(card.id)) continue;
    const mt = (card.media_type || '').toLowerCase();
    if (!AUTO_ENRICH_MEDIA_TYPES.has(mt)) continue;
    const needsPoster =
      !card.poster_url ||
      card.poster_url.trim() === '' ||
      Boolean(card.poster_is_placeholder);
    if (needsPoster) {
      seen.add(card.id);
      ids.push(card.id);
    }
  }
  return ids;
}

export class ApiClient {
  private baseUrl: string;
  private autoEnrichCheckedIds = new Set<number>();

  constructor(baseUrl: string = '') {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
  }

  // Token & User Management
  public getToken(): string | null {
    if (typeof localStorage === 'undefined') return null;
    return localStorage.getItem(TOKEN_STORAGE_KEY);
  }

  public setToken(token: string | null): void {
    if (typeof localStorage === 'undefined') return;
    if (token) {
      localStorage.setItem(TOKEN_STORAGE_KEY, token);
    } else {
      localStorage.removeItem(TOKEN_STORAGE_KEY);
    }
  }

  public getUser(): User | null {
    if (typeof localStorage === 'undefined') return null;
    const raw = localStorage.getItem(USER_STORAGE_KEY);
    if (!raw) return null;
    try {
      return JSON.parse(raw) as User;
    } catch {
      return null;
    }
  }

  public setUser(user: User | null): void {
    if (typeof localStorage === 'undefined') return;
    if (user) {
      localStorage.setItem(USER_STORAGE_KEY, JSON.stringify(user));
    } else {
      localStorage.removeItem(USER_STORAGE_KEY);
    }
  }

  public clearToken(): void {
    this.setToken(null);
    this.setUser(null);
  }

  // Unlocked Libraries Management (sessionStorage)
  public getUnlockedTokens(): Record<string, string> {
    if (typeof sessionStorage === 'undefined') return {};
    const raw = sessionStorage.getItem(UNLOCKED_LIBRARIES_STORAGE_KEY);
    if (!raw) return {};
    try {
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed === 'object') {
        if (Array.isArray(parsed)) {
          const result: Record<string, string> = {};
          for (const item of parsed) {
            if (typeof item === 'string') {
              result[item] = item;
            } else if (item && typeof item === 'object' && item.library_id && item.token) {
              result[item.library_id] = item.token;
            }
          }
          return result;
        }
        const result: Record<string, string> = {};
        for (const [key, val] of Object.entries(parsed)) {
          if (typeof val === 'string') {
            result[key] = val;
          } else if (val && typeof val === 'object' && 'token' in val && typeof (val as { token: unknown }).token === 'string') {
            result[key] = (val as { token: string }).token;
          }
        }
        return result;
      }
    } catch {
      return {};
    }
    return {};
  }

  public getUnlockedLibraryIds(): string[] {
    return Object.keys(this.getUnlockedTokens());
  }

  public isLibraryUnlocked(libraryId: string): boolean {
    return Boolean(this.getUnlockedTokens()[libraryId]);
  }

  public getUnlockToken(libraryId: string): string | null {
    return this.getUnlockedTokens()[libraryId] || null;
  }

  public storeUnlockToken(libraryId: string, token: string): void {
    if (typeof sessionStorage === 'undefined') return;
    const current = this.getUnlockedTokens();
    current[libraryId] = token;
    sessionStorage.setItem(UNLOCKED_LIBRARIES_STORAGE_KEY, JSON.stringify(current));
  }

  public clearUnlockedToken(libraryId: string): void {
    if (typeof sessionStorage === 'undefined') return;
    const current = this.getUnlockedTokens();
    delete current[libraryId];
    sessionStorage.setItem(UNLOCKED_LIBRARIES_STORAGE_KEY, JSON.stringify(current));
  }

  public clearUnlockedTokens(): void {
    if (typeof sessionStorage === 'undefined') return;
    sessionStorage.removeItem(UNLOCKED_LIBRARIES_STORAGE_KEY);
  }

  public logout(): void {
    this.setToken(null);
    this.setUser(null);
    this.clearUnlockedTokens();
    this.autoEnrichCheckedIds.clear();
  }

  // HTTP Request Helper
  public async request<T>(
    endpoint: string,
    options: RequestInit = {}
  ): Promise<T> {
    const url = `${this.baseUrl}${endpoint}`;
    const headers: Record<string, string> = {
      Accept: 'application/json',
    };

    if (
      options.body &&
      typeof options.body === 'string'
    ) {
      headers['Content-Type'] = 'application/json';
    }

    if (options.headers) {
      if (typeof Headers !== 'undefined' && options.headers instanceof Headers) {
        options.headers.forEach((val, key) => {
          headers[key] = val;
        });
      } else if (Array.isArray(options.headers)) {
        options.headers.forEach(([key, val]) => {
          headers[key] = val;
        });
      } else {
        Object.assign(headers, options.headers);
      }
    }

    const token = this.getToken();
    if (token && !headers['Authorization'] && !headers['authorization']) {
      headers['Authorization'] = `Bearer ${token}`;
    }

    const unlockedTokens = Object.values(this.getUnlockedTokens()).filter(Boolean);
    if (unlockedTokens.length > 0 && !headers['X-Kadr-Unlocked'] && !headers['x-kadr-unlocked']) {
      headers['X-Kadr-Unlocked'] = unlockedTokens.join(',');
    }

    const response = await fetch(url, {
      ...options,
      headers,
    });

    if (!response.ok) {
      let errorMessage = `HTTP error ${response.status}: ${response.statusText}`;
      let errorDetails: unknown = undefined;
      let errorCode: string | undefined = undefined;

      try {
        const contentType = response.headers.get('content-type') || '';
        if (contentType.includes('application/json')) {
          const json = await response.json();
          errorDetails = json;
          if (json && typeof json === 'object') {
            if ('code' in json && typeof json.code === 'string') {
              errorCode = json.code;
            }
            if ('error' in json && typeof json.error === 'string') {
              errorMessage = json.error;
            } else if ('message' in json && typeof json.message === 'string') {
              errorMessage = json.message;
            }
          }
        } else {
          const text = await response.text();
          if (text) {
            errorMessage = text;
          }
        }
      } catch {
        // Fall back to default error message
      }

      if (
        response.status === 401 &&
        errorCode !== 'INVALID_CURRENT_PIN' &&
        errorCode !== 'INVALID_PIN'
      ) {
        this.logout();
      }

      throw new ApiError(response.status, errorMessage, errorDetails, errorCode);
    }

    if (response.status === 204) {
      return undefined as unknown as T;
    }

    if (typeof response.text === 'function') {
      const text = await response.text();
      return (text ? JSON.parse(text) : undefined) as T;
    }

    if (typeof response.json === 'function') {
      return (await response.json()) as T;
    }

    return undefined as unknown as T;
  }

  // URL Resolution Methods
  public appendMediaAuthParams(pathOrUrl: string, unlockedOverride?: string): string {
    const prefixed =
      pathOrUrl.startsWith('http://') || pathOrUrl.startsWith('https://')
        ? pathOrUrl
        : `${this.baseUrl}${pathOrUrl.startsWith('/') ? pathOrUrl : `/${pathOrUrl}`}`;

    const qIdx = prefixed.indexOf('?');
    const basePath = qIdx >= 0 ? prefixed.slice(0, qIdx) : prefixed;
    const params = new URLSearchParams(qIdx >= 0 ? prefixed.slice(qIdx + 1) : '');

    const token = this.getToken();
    if (token && !params.has('token')) {
      params.set('token', token);
    }

    const unlockedTokens = unlockedOverride
      ? [unlockedOverride]
      : Object.values(this.getUnlockedTokens()).filter(Boolean);
    if (unlockedTokens.length > 0 && !params.has('unlocked')) {
      params.set('unlocked', unlockedTokens.join(','));
    }

    const qs = params.toString();
    return qs ? `${basePath}?${qs}` : basePath;
  }

  public getStreamUrl(itemId: number, unlocked?: string): string {
    return this.appendMediaAuthParams(`/api/v1/stream/${itemId}`, unlocked);
  }

  public getHlsMasterUrl(itemId: number, opts: HlsUrlOptions = {}): string {
    const params = new URLSearchParams();
    params.set('video_codec', opts.videoCodec ?? 'h264');
    params.set('audio_codec', opts.audioCodec ?? 'aac');
    if (opts.maxHeight !== undefined && opts.maxHeight > 0) {
      params.set('max_height', String(Math.floor(opts.maxHeight)));
    }
    if (opts.startTime !== undefined && opts.startTime > 0) {
      params.set('start_time', String(Math.round(opts.startTime * 100) / 100));
    }
    if (opts.audioTrack !== undefined && opts.audioTrack >= 0) {
      params.set('audio_track', String(opts.audioTrack));
    }
    return this.appendMediaAuthParams(
      `/api/v1/media/${itemId}/hls/master.m3u8?${params.toString()}`
    );
  }

  public getStoryboardSheetUrl(sheetUrl: StoryboardSheet['url']): string {
    return this.appendMediaAuthParams(sheetUrl);
  }

  public getFramePreviewUrl(
    itemId: number,
    seconds: number,
    width: number = 320
  ): string {
    const safeSecs = Number.isFinite(seconds) && seconds > 0 ? seconds : 0;
    const snapped = Math.max(0, Math.floor(safeSecs / 2) * 2);
    return this.appendMediaAuthParams(
      `/api/v1/media/${itemId}/frame?t=${snapped}&w=${width}`
    );
  }

  public getSubtitleStreamUrl(subtitleId: number): string {
    return this.appendMediaAuthParams(`/api/v1/subtitles/${subtitleId}/stream.vtt`);
  }

  public getArtworkUrl(
    itemId: number,
    type: 'poster' | 'backdrop'
  ): string {
    return `${this.baseUrl}/api/v1/artwork/${itemId}/${type}`;
  }

  // Authentication
  public async getProfiles(): Promise<User[]> {
    return this.request<User[]>('/api/v1/users/profiles');
  }

  public async getAdminUsers(): Promise<User[]> {
    return this.request<User[]>('/api/v1/users');
  }

  public async loginWithPin(
    pin: string,
    userId: string = 'admin'
  ): Promise<{ token: string; user: User }> {
    const res = await this.request<{
      token: string;
      user_id: string;
      username: string;
      role: 'admin' | 'standard';
      user?: User;
    }>('/api/v1/auth/pin', {
      method: 'POST',
      body: JSON.stringify({ user_id: userId, pin }),
    });

    const user: User = {
      id: res.user?.id ?? res.user_id,
      username: res.user?.username ?? res.username,
      role: res.user?.role ?? res.role,
      ...(res.user?.has_pin !== undefined ? { has_pin: res.user.has_pin } : {}),
      ...(res.user?.avatar_color !== undefined
        ? { avatar_color: res.user.avatar_color }
        : {}),
      ...(res.user?.library_access_mode !== undefined
        ? { library_access_mode: res.user.library_access_mode }
        : {}),
      ...(res.user?.allowed_library_ids !== undefined
        ? { allowed_library_ids: res.user.allowed_library_ids }
        : {}),
    };

    this.setToken(res.token);
    this.setUser(user);

    return { token: res.token, user };
  }

  public async getCurrentUser(): Promise<User> {
    return this.request<User>('/api/v1/auth/me');
  }

  // Screens & Widgets
  public async getScreens(): Promise<ScreenSummary[]> {
    return this.request<ScreenSummary[]>('/api/v1/screens');
  }

  public async getScreen(
    screenId: string,
    unhydrated?: boolean,
    options?: ScreenRequestOptions
  ): Promise<ScreenLayout> {
    const params = new URLSearchParams();
    if (unhydrated) {
      params.set('unhydrated', 'true');
    }
    if (options?.scopeUserId) {
      params.set('scope_user_id', options.scopeUserId);
    }
    if (options?.targetDevice) {
      params.set('target_device', options.targetDevice);
    }
    if (options?.localTime) {
      params.set('local_time', options.localTime);
    }
    const qs = params.toString();
    return this.request<ScreenLayout>(
      `/api/v1/screens/${encodeURIComponent(screenId)}${qs ? `?${qs}` : ''}`
    );
  }

  public async saveScreen(
    id: string,
    layout: ScreenLayout,
    options?: ScreenScopeOptions
  ): Promise<ScreenLayout> {
    const params = new URLSearchParams();
    if (options?.scopeUserId) {
      params.set('scope_user_id', options.scopeUserId);
    }
    if (options?.targetDevice) {
      params.set('target_device', options.targetDevice);
    }
    const qs = params.toString();
    return this.request<ScreenLayout>(
      `/api/v1/screens/${encodeURIComponent(id)}${qs ? `?${qs}` : ''}`,
      {
        method: 'PUT',
        body: JSON.stringify(layout),
      }
    );
  }

  public async createScreen(payload: CreateScreenPayload): Promise<ScreenLayout> {
    return this.request<ScreenLayout>('/api/v1/screens', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  }

  public async resetScreen(
    id: string,
    options?: ScreenScopeOptions
  ): Promise<ScreenLayout> {
    const params = new URLSearchParams();
    if (options?.scopeUserId) {
      params.set('scope_user_id', options.scopeUserId);
    }
    if (options?.targetDevice) {
      params.set('target_device', options.targetDevice);
    }
    const qs = params.toString();
    return this.request<ScreenLayout>(
      `/api/v1/screens/${encodeURIComponent(id)}${qs ? `?${qs}` : ''}`,
      {
        method: 'DELETE',
      }
    );
  }

  public async deleteScreen(
    id: string,
    options?: ScreenScopeOptions
  ): Promise<{ message: string } | void> {
    const params = new URLSearchParams();
    if (options?.scopeUserId) {
      params.set('scope_user_id', options.scopeUserId);
    }
    if (options?.targetDevice) {
      params.set('target_device', options.targetDevice);
    }
    const qs = params.toString();
    return this.request<{ message: string } | void>(
      `/api/v1/screens/${encodeURIComponent(id)}${qs ? `?${qs}` : ''}`,
      {
        method: 'DELETE',
      }
    );
  }

  public async getWidgetDataPage(
    widgetId: string,
    page: number = 0,
    limit: number = 20,
    sort?: string,
    screenId?: string,
    targetDevice?: TargetDevice
  ): Promise<WidgetDataResponse> {
    const offset = page * limit;
    let url = `/api/v1/widgets/${encodeURIComponent(widgetId)}/data?offset=${offset}&limit=${limit}`;
    if (sort) {
      url += `&sort=${encodeURIComponent(sort)}`;
    }
    if (screenId) {
      url += `&screen_id=${encodeURIComponent(screenId)}`;
    }
    if (targetDevice) {
      url += `&target_device=${encodeURIComponent(targetDevice)}`;
    }
    const res = await this.request<WidgetDataResponse>(url);
    return {
      ...res,
      items: res.items || [],
    };
  }

  public async getWidgetData(
    widgetId: string,
    page: number = 0,
    limit: number = 20,
    sort?: string,
    screenId?: string,
    targetDevice?: TargetDevice
  ): Promise<CardViewModel[]> {
    const res = await this.getWidgetDataPage(
      widgetId,
      page,
      limit,
      sort,
      screenId,
      targetDevice
    );
    return res.items;
  }

  public async getCatalogFacets(libraryId?: string): Promise<CatalogFacets> {
    const qs = libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : '';
    return this.request<CatalogFacets>(`/api/v1/catalog/facets${qs}`);
  }

  public async previewWidget(
    payload: WidgetPreviewRequest,
    signal?: AbortSignal
  ): Promise<WidgetPreviewResponse> {
    return this.request<WidgetPreviewResponse>('/api/v1/widgets/preview', {
      method: 'POST',
      body: JSON.stringify(payload),
      signal,
    });
  }

  public async getItemDetails(itemId: number): Promise<ItemDetailsPayload> {
    return this.request<ItemDetailsPayload>(`/api/v1/items/${itemId}/details`);
  }

  public async search(params: SearchParams): Promise<SearchResponse> {
    const query = new URLSearchParams();
    query.set('q', params.q);
    if (params.item_type && params.item_type !== 'all') {
      query.set('item_type', params.item_type);
    }
    if (params.library_id) {
      query.set('library_id', params.library_id);
    }
    if (params.limit !== undefined) {
      query.set('limit', String(params.limit));
    }
    return this.request<SearchResponse>(`/api/v1/search?${query.toString()}`);
  }

  // Metadata & TMDb
  public async updateItemMetadata(
    itemId: number,
    payload: UpdateItemMetadataPayload
  ): Promise<ItemDetailsPayload> {
    return this.request<ItemDetailsPayload>(`/api/v1/items/${itemId}/metadata`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
  }

  public async getMetadataSettings(): Promise<MetadataSettings> {
    return this.request<MetadataSettings>('/api/v1/admin/settings/metadata');
  }

  public async updateMetadataSettings(
    payload: UpdateMetadataSettingsPayload
  ): Promise<MetadataSettings> {
    return this.request<MetadataSettings>('/api/v1/admin/settings/metadata', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  public async searchItemTmdb(
    itemId: number,
    params?: { q?: string; year?: number; media_type?: 'movie' | 'tv' | string }
  ): Promise<TmdbSearchResponse> {
    const qs = new URLSearchParams();
    if (params?.q !== undefined && params.q.trim() !== '') {
      qs.set('q', params.q.trim());
    }
    if (params?.year !== undefined && Number.isFinite(params.year)) {
      qs.set('year', String(params.year));
    }
    if (params?.media_type) {
      qs.set('media_type', params.media_type);
    }
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return this.request<TmdbSearchResponse>(
      `/api/v1/items/${itemId}/tmdb/search${suffix}`
    );
  }

  public async applyItemTmdb(
    itemId: number,
    payload: ApplyTmdbPayload
  ): Promise<ItemDetailsPayload> {
    return this.request<ItemDetailsPayload>(
      `/api/v1/items/${itemId}/tmdb/apply`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      }
    );
  }

  public async enrichLibraryTmdb(
    libraryId: string
  ): Promise<EnrichLibraryResponse> {
    return this.request<EnrichLibraryResponse>(
      `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}/tmdb/enrich`,
      {
        method: 'POST',
      }
    );
  }

  public collectCardsNeedingEnrich(cards: CardViewModel[]): number[] {
    return collectCardsNeedingEnrich(cards);
  }

  public async autoEnrichItem(
    itemId: number,
    force = false
  ): Promise<AutoEnrichItemResponse> {
    return this.request<AutoEnrichItemResponse>(
      `/api/v1/items/${itemId}/auto-enrich`,
      {
        method: 'POST',
        body: JSON.stringify({ force }),
      }
    );
  }

  public async autoEnrichBatch(
    itemIds: number[]
  ): Promise<{ queued: number }> {
    const unseen: number[] = [];
    const seenInPass = new Set<number>();
    for (const id of itemIds) {
      if (
        Number.isInteger(id) &&
        id > 0 &&
        !this.autoEnrichCheckedIds.has(id) &&
        !seenInPass.has(id)
      ) {
        seenInPass.add(id);
        unseen.push(id);
      }
    }
    const batch = unseen.slice(0, AUTO_ENRICH_BATCH_CHUNK_SIZE);
    if (batch.length === 0) {
      return { queued: 0 };
    }
    for (const id of batch) {
      this.autoEnrichCheckedIds.add(id);
    }
    try {
      const res = await this.request<{ queued: number }>(
        '/api/v1/items/auto-enrich-batch',
        {
          method: 'POST',
          body: JSON.stringify({ item_ids: batch }),
        }
      );
      return { queued: res?.queued ?? 0 };
    } catch {
      // Swallow background auto-enrichment errors
      return { queued: 0 };
    }
  }

  public async autoEnrichLibrary(
    libraryId: string
  ): Promise<EnrichLibraryResponse> {
    return this.request<EnrichLibraryResponse>(
      `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}/auto-enrich`,
      {
        method: 'POST',
      }
    );
  }

  // Subtitles
  public async getSubtitles(itemId: number): Promise<SubtitleTrack[]> {
    return this.request<SubtitleTrack[]>(`/api/v1/items/${itemId}/subtitles`);
  }

  public async searchSubtitles(
    itemId: number,
    languages?: string
  ): Promise<OnlineSubtitleSearchResponse> {
    const query = languages ? `?languages=${encodeURIComponent(languages)}` : '';
    return this.request<OnlineSubtitleSearchResponse>(
      `/api/v1/subtitles/${itemId}/search${query}`
    );
  }

  public async downloadSubtitle(
    itemId: number,
    req: DownloadSubtitleRequest
  ): Promise<SubtitleTrack> {
    return this.request<SubtitleTrack>(`/api/v1/subtitles/${itemId}/download`, {
      method: 'POST',
      body: JSON.stringify(req),
    });
  }

  public async deleteSubtitle(
    subtitleId: number
  ): Promise<{ deleted: boolean }> {
    return this.request<{ deleted: boolean }>(`/api/v1/subtitles/${subtitleId}`, {
      method: 'DELETE',
    });
  }

  public async getSubtitleSettings(): Promise<SubtitleSettings> {
    return this.request<SubtitleSettings>('/api/v1/admin/settings/subtitles');
  }

  public async updateSubtitleSettings(
    payload: UpdateSubtitleSettingsPayload
  ): Promise<SubtitleSettings> {
    return this.request<SubtitleSettings>('/api/v1/admin/settings/subtitles', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  // Playback Sessions & Heartbeat
  public async createPlaybackSession(
    itemId: number
  ): Promise<PlaybackSessionResponse> {
    return this.request<PlaybackSessionResponse>('/api/v1/playback/sessions', {
      method: 'POST',
      body: JSON.stringify({ media_item_id: itemId }),
    });
  }

  public async sendPlaybackHeartbeat(
    sessionId: string,
    positionSeconds: number
  ): Promise<void> {
    await this.request<void>(
      `/api/v1/playback/${encodeURIComponent(sessionId)}/progress`,
      {
        method: 'POST',
        body: JSON.stringify({ position_seconds: positionSeconds }),
      }
    );
  }

  public async closePlaybackSession(sessionId: string): Promise<void> {
    await this.request<void>(
      `/api/v1/playback/sessions/${encodeURIComponent(sessionId)}`,
      {
        method: 'DELETE',
      }
    );
  }

  public async getPlaybackState(itemId: number): Promise<PlaybackState> {
    return this.request<PlaybackState>(`/api/v1/playback/states/${itemId}`);
  }

  public async setPlaybackState(
    itemId: number,
    watched: boolean
  ): Promise<PlaybackState> {
    return this.request<PlaybackState>(`/api/v1/playback/states/${itemId}`, {
      method: 'PUT',
      body: JSON.stringify({ watched }),
    });
  }

  public async setPlaybackStatesBatch(
    itemIds: number[],
    watched: boolean
  ): Promise<BatchWatchStateResponse> {
    const uniqueIds = Array.from(
      new Set(itemIds.filter((id) => Number.isInteger(id) && id > 0))
    );
    if (uniqueIds.length === 0) {
      return { updated: 0, watched };
    }
    let totalUpdated = 0;
    for (let offset = 0; offset < uniqueIds.length; offset += 500) {
      const slice = uniqueIds.slice(offset, offset + 500);
      const res = await this.request<BatchWatchStateResponse>(
        '/api/v1/playback/states',
        {
          method: 'PUT',
          body: JSON.stringify({ item_ids: slice, watched }),
        }
      );
      totalUpdated += res?.updated ?? 0;
    }
    return { updated: totalUpdated, watched };
  }

  public async getAudioTracks(itemId: number): Promise<AudioStreamInfo[]> {
    return this.request<AudioStreamInfo[]>(`/api/v1/items/${itemId}/audio-tracks`);
  }

  public async deleteHlsSession(itemId: number, sessionId: string): Promise<void> {
    await this.request<void>(
      `/api/v1/media/${itemId}/hls/sessions/${encodeURIComponent(sessionId)}`,
      { method: 'DELETE' }
    );
  }

  public async getStoryboard(
    itemId: number,
    signal?: AbortSignal
  ): Promise<StoryboardFetchResult> {
    const url = `${this.baseUrl}/api/v1/media/${itemId}/storyboard`;
    const headers: Record<string, string> = { Accept: 'application/json' };
    const token = this.getToken();
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }
    const unlockedTokens = Object.values(this.getUnlockedTokens()).filter(Boolean);
    if (unlockedTokens.length > 0) {
      headers['X-Kadr-Unlocked'] = unlockedTokens.join(',');
    }

    const response = await fetch(url, { method: 'GET', headers, signal });
    if (response.status === 401) {
      this.logout();
      return { status: 'unavailable' };
    }
    if (response.status === 202) {
      const retryHeader = response.headers.get('Retry-After');
      const retrySecs = retryHeader ? Number(retryHeader) : NaN;
      const retryAfterMs =
        Number.isFinite(retrySecs) && retrySecs > 0 ? retrySecs * 1000 : 5000;
      return { status: 'generating', retryAfterMs };
    }
    if (response.status === 200) {
      const manifest = (await response.json()) as StoryboardManifest;
      return { status: 'ready', manifest };
    }
    return { status: 'unavailable' };
  }

  // System Telemetry
  public async getTelemetry(): Promise<TelemetrySnapshot> {
    return this.request<TelemetrySnapshot>('/api/v1/system/telemetry');
  }

  public async reportPlaybackError(report: PlaybackErrorReport): Promise<void> {
    try {
      const token = this.getToken();
      if (!token || typeof fetch !== 'function') return;
      const sanitized: PlaybackErrorReport = {
        ...report,
        message: sanitizeDiagnosticText(report.message),
        details: report.details ? sanitizeDiagnosticText(report.details) : undefined,
      };
      await fetch(`${this.baseUrl}/api/v1/playback/errors`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
        },
        body: JSON.stringify(sanitized),
      });
    } catch {
      // Never disrupt playback on telemetry network failure
    }
  }

  public async getPlaybackErrors(
    params?: PlaybackErrorsQueryParams
  ): Promise<{ items: PlaybackErrorRecord[] }> {
    const query = new URLSearchParams();
    if (params?.limit !== undefined) query.set('limit', String(params.limit));
    if (params?.severity) query.set('severity', params.severity);
    if (params?.source) query.set('source', params.source);
    const qs = query.toString();
    return this.request<{ items: PlaybackErrorRecord[] }>(
      `/api/v1/system/playback-errors${qs ? `?${qs}` : ''}`
    );
  }

  public async clearPlaybackErrors(): Promise<{ deleted: number }> {
    return this.request<{ deleted: number }>('/api/v1/system/playback-errors', {
      method: 'DELETE',
    });
  }

  // Libraries Management
  public async getLibraries(): Promise<Library[]> {
    return this.request<Library[]>('/api/v1/libraries');
  }

  public async getLibraryFolders(
    libraryId: string,
    path?: string
  ): Promise<LibraryFolderResponse> {
    const query = path ? `?path=${encodeURIComponent(path)}` : '';
    return this.request<LibraryFolderResponse>(
      `/api/v1/libraries/${encodeURIComponent(libraryId)}/folders${query}`
    );
  }

  public async unlockLibrary(
    id: string,
    pin: string
  ): Promise<UnlockLibraryResponse> {
    const res = await this.request<UnlockLibraryResponse>(
      `/api/v1/libraries/${encodeURIComponent(id)}/unlock`,
      {
        method: 'POST',
        body: JSON.stringify({ pin }),
      }
    );
    this.storeUnlockToken(res.library_id, res.token);
    return res;
  }

  public async createLibrary(payload: CreateLibraryPayload): Promise<Library> {
    return this.request<Library>('/api/v1/libraries', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  }

  public async updateLibrary(id: string, payload: UpdateLibraryPayload): Promise<Library> {
    return this.request<Library>(`/api/v1/libraries/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
  }

  public async deleteLibrary(id: string): Promise<void> {
    await this.request<void>(`/api/v1/libraries/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  }

  public async scanLibrary(id: string): Promise<ScanResultResponse> {
    return this.request<ScanResultResponse>(
      `/api/v1/libraries/${encodeURIComponent(id)}/scan`,
      {
        method: 'POST',
      }
    );
  }

  public async addLibraryPath(libraryId: string, path: string): Promise<void> {
    await this.request<void>(`/api/v1/libraries/${encodeURIComponent(libraryId)}/paths`, {
      method: 'POST',
      body: JSON.stringify({ path }),
    });
  }

  public async removeLibraryPath(libraryId: string, path: string): Promise<void> {
    await this.request<void>(
      `/api/v1/libraries/${encodeURIComponent(libraryId)}/paths?path=${encodeURIComponent(path)}`,
      {
        method: 'DELETE',
      }
    );
  }

  // Filesystem Browsing
  public async browseFilesystem(path?: string): Promise<FsBrowseResponse> {
    const query = path ? `?path=${encodeURIComponent(path)}` : '';
    return this.request<FsBrowseResponse>(`/api/v1/system/fs${query}`);
  }

  // System Configuration
  public async getSystemConfig(): Promise<SystemConfig> {
    return this.request<SystemConfig>('/api/v1/system/config');
  }

  public async updateSystemConfig(
    payload: UpdateConfigPayload
  ): Promise<SystemConfig> {
    return this.request<SystemConfig>('/api/v1/system/config', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  // Autodiscovery & First-Run Setup
  public async getDiscoveryInfo(): Promise<DiscoveryResponse> {
    return this.request<DiscoveryResponse>('/api/v1/discovery');
  }

  public async completeSetup(payload: InitialSetupPayload): Promise<InitialSetupResponse> {
    const res = await this.request<InitialSetupResponse>('/api/v1/setup', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
    this.setToken(res.token);
    this.setUser(res.user);
    return res;
  }

  // User Management
  public async createUser(payload: CreateUserPayload): Promise<User> {
    return this.request<User>('/api/v1/users', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  }

  public async updateMyProfile(
    payload: UpdateSelfProfilePayload
  ): Promise<UpdateSelfProfileResponse> {
    const res = await this.request<UpdateSelfProfileResponse>('/api/v1/users/me', {
      method: 'PATCH',
      body: JSON.stringify(payload),
    });
    this.setToken(res.token);
    this.setUser(res.user);
    return res;
  }

  public async updateUser(
    id: string,
    payload: AdminUpdateUserPayload
  ): Promise<AdminUpdateUserResponse> {
    const res = await this.request<AdminUpdateUserResponse>(
      `/api/v1/users/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(payload),
      }
    );
    if (res.token && res.user) {
      this.setToken(res.token);
      this.setUser(res.user);
    }
    return res;
  }

  public async deleteUser(id: string): Promise<{ deleted: boolean; id: string }> {
    return this.request<{ deleted: boolean; id: string }>(
      `/api/v1/users/${encodeURIComponent(id)}`,
      {
        method: 'DELETE',
      }
    );
  }

  // Plugin Management
  public async getPluginSettings(): Promise<PluginSettings> {
    return this.request<PluginSettings>('/api/v1/admin/plugins/settings');
  }

  public async updatePluginSettings(payload: UpdatePluginSettingsPayload): Promise<PluginSettings> {
    return this.request<PluginSettings>('/api/v1/admin/plugins/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  public async listPlugins(): Promise<PluginRecord[]> {
    return this.request<PluginRecord[]>('/api/v1/admin/plugins');
  }

  public async registerPlugin(baseUrl: string): Promise<RegisterPluginResponse> {
    return this.request<RegisterPluginResponse>('/api/v1/admin/plugins', {
      method: 'POST',
      body: JSON.stringify({ base_url: baseUrl }),
    });
  }

  public async installPlugin(payload: InstallPluginPayload): Promise<InstallPluginResponse> {
    return this.request<InstallPluginResponse>('/api/v1/admin/plugins/install', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  }

  public async updatePlugin(id: string, tag?: string): Promise<UpdatePluginResponse> {
    return this.request<UpdatePluginResponse>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}/update`,
      {
        method: 'POST',
        body: tag ? JSON.stringify({ tag }) : undefined,
      }
    );
  }

  public async approvePlugin(
    id: string,
    permissions?: PluginPermission[]
  ): Promise<ApprovePluginResponse> {
    return this.request<ApprovePluginResponse>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}/approve`,
      {
        method: 'POST',
        body: permissions ? JSON.stringify({ permissions }) : undefined,
      }
    );
  }

  public async setPluginEnabled(id: string, enabled: boolean): Promise<PluginRecord> {
    return this.request<PluginRecord>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}/${enabled ? 'enable' : 'disable'}`,
      { method: 'POST' }
    );
  }

  public async removePlugin(id: string, purge = false): Promise<void> {
    await this.request<void>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}${purge ? '?purge=true' : ''}`,
      { method: 'DELETE' }
    );
  }

  public async getPluginConnection(id: string): Promise<PluginConnection> {
    return this.request<PluginConnection>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}/connection`
    );
  }

  public async issuePluginToken(id: string): Promise<{ token: string }> {
    return this.request<{ token: string }>(
      `/api/v1/admin/plugins/${encodeURIComponent(id)}/token`,
      { method: 'POST' }
    );
  }

  // Playlists
  public async getPlaylists(
    containsItemId?: number
  ): Promise<{ playlists: PlaylistSummary[] }> {
    const query =
      containsItemId !== undefined
        ? `?contains_item_id=${encodeURIComponent(String(containsItemId))}`
        : '';
    return this.request<{ playlists: PlaylistSummary[] }>(`/api/v1/playlists${query}`);
  }

  public async createPlaylist(
    payload: CreatePlaylistPayload
  ): Promise<PlaylistDetail> {
    return this.request<PlaylistDetail>('/api/v1/playlists', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  }

  public async getPlaylist(id: string): Promise<PlaylistDetail> {
    return this.request<PlaylistDetail>(
      `/api/v1/playlists/${encodeURIComponent(id)}`
    );
  }

  public async updatePlaylist(
    id: string,
    payload: UpdatePlaylistPayload
  ): Promise<PlaylistSummary> {
    return this.request<PlaylistSummary>(
      `/api/v1/playlists/${encodeURIComponent(id)}`,
      {
        method: 'PATCH',
        body: JSON.stringify(payload),
      }
    );
  }

  public async deletePlaylist(id: string): Promise<void> {
    await this.request<void>(`/api/v1/playlists/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    });
  }

  public async addPlaylistItems(
    id: string,
    payload: AddPlaylistItemsPayload
  ): Promise<AddPlaylistItemsResponse> {
    return this.request<AddPlaylistItemsResponse>(
      `/api/v1/playlists/${encodeURIComponent(id)}/items`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      }
    );
  }

  public async removePlaylistItem(
    id: string,
    mediaItemId: number
  ): Promise<PlaylistSummary> {
    return this.request<PlaylistSummary>(
      `/api/v1/playlists/${encodeURIComponent(id)}/items/${encodeURIComponent(String(mediaItemId))}`,
      {
        method: 'DELETE',
      }
    );
  }

  public async reorderPlaylistItems(
    id: string,
    itemIds: number[]
  ): Promise<PlaylistSummary> {
    return this.request<PlaylistSummary>(
      `/api/v1/playlists/${encodeURIComponent(id)}/items/order`,
      {
        method: 'PUT',
        body: JSON.stringify({ item_ids: itemIds }),
      }
    );
  }

  // Favorites / Watchlist
  public async getFavorites(
    params?: FavoritesQueryParams
  ): Promise<FavoritesListResponse> {
    const query = new URLSearchParams();
    if (params?.item_type && params.item_type !== 'all') {
      query.set('item_type', params.item_type);
    }
    if (params?.library_id) {
      query.set('library_id', params.library_id);
    }
    if (params?.sort) {
      query.set('sort', params.sort);
    }
    if (params?.limit !== undefined) {
      query.set('limit', String(params.limit));
    }
    if (params?.offset !== undefined) {
      query.set('offset', String(params.offset));
    }
    const qs = query.toString();
    return this.request<FavoritesListResponse>(
      `/api/v1/favorites${qs ? `?${qs}` : ''}`
    );
  }

  public async addFavorite(itemId: number): Promise<FavoriteStatusResponse> {
    return this.request<FavoriteStatusResponse>(
      `/api/v1/favorites/${encodeURIComponent(String(itemId))}`,
      {
        method: 'PUT',
      }
    );
  }

  public async removeFavorite(itemId: number): Promise<FavoriteStatusResponse> {
    return this.request<FavoriteStatusResponse>(
      `/api/v1/favorites/${encodeURIComponent(String(itemId))}`,
      {
        method: 'DELETE',
      }
    );
  }

  // Database Backups, Live Restore & Orphan Cache GC (Admin)
  public async getMaintenanceStatus(): Promise<MaintenanceStatusResponse> {
    return this.request<MaintenanceStatusResponse>('/api/v1/admin/maintenance/status');
  }

  public async updateMaintenanceSettings(
    payload: UpdateMaintenanceSettingsPayload
  ): Promise<MaintenanceSettings> {
    return this.request<MaintenanceSettings>('/api/v1/admin/maintenance/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  public async createBackup(): Promise<{ backup: BackupEntry }> {
    return this.request<{ backup: BackupEntry }>('/api/v1/admin/backups', {
      method: 'POST',
    });
  }

  public async downloadBackup(filename: string): Promise<Blob> {
    const token = this.getToken();
    const headers: Record<string, string> = {};
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }
    const response = await fetch(
      `${this.baseUrl}/api/v1/admin/backups/${encodeURIComponent(filename)}`,
      { method: 'GET', headers }
    );
    if (!response.ok) {
      let msg = `HTTP ${response.status}`;
      let errJson: { error?: string; code?: string } | null = null;
      try {
        errJson = await response.json();
        if (errJson?.error) msg = errJson.error;
      } catch {
        // ignore non-json error body
      }
      throw new ApiError(response.status, msg, errJson, errJson?.code);
    }
    return response.blob();
  }

  public async deleteBackup(filename: string): Promise<void> {
    await this.request<void>(
      `/api/v1/admin/backups/${encodeURIComponent(filename)}`,
      { method: 'DELETE' }
    );
  }

  public async restoreBackup(filename: string): Promise<RestoreBackupResponse> {
    return this.request<RestoreBackupResponse>(
      `/api/v1/admin/backups/${encodeURIComponent(filename)}/restore`,
      { method: 'POST' }
    );
  }

  public async restoreBackupUpload(file: Blob, filename?: string): Promise<RestoreBackupResponse> {
    const token = this.getToken();
    const headers: Record<string, string> = {
      'Content-Type': 'application/octet-stream',
    };
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }
    const query = filename ? `?filename=${encodeURIComponent(filename)}` : '';
    const response = await fetch(
      `${this.baseUrl}/api/v1/admin/backups/restore-upload${query}`,
      {
        method: 'POST',
        headers,
        body: file,
      }
    );
    const data = await response.json().catch(() => null);
    if (!response.ok) {
      throw new ApiError(
        response.status,
        data?.error || `Restore upload failed (HTTP ${response.status})`,
        data,
        data?.code
      );
    }
    return data as RestoreBackupResponse;
  }

  public async runCacheGc(dryRun: boolean): Promise<CacheGcReport> {
    return this.request<CacheGcReport>('/api/v1/admin/cache/gc', {
      method: 'POST',
      body: JSON.stringify({ dry_run: dryRun }),
    });
  }
}

const FRIENDLY_API_ERROR_MESSAGES: Record<string, string> = {
  LIBRARY_FORBIDDEN: 'This profile does not have access to that library.',
  ADMIN_CANNOT_BE_RESTRICTED: 'Administrator profiles always have access to all libraries.',
  UNKNOWN_LIBRARY: 'One or more selected libraries no longer exist.',
  SETUP_ALREADY_COMPLETED:
    'Initial setup has already been completed. Please sign in with an existing profile.',
  INVALID_SERVER_NAME: 'Please enter a valid server name (1–80 characters).',
};

/** Human-readable text for an API error: prefers the server's `message` over its `error` code. */
export function describeApiError(err: unknown): string {
  if (err instanceof ApiError) {
    const details = err.details;
    if (details && typeof details === 'object') {
      if (
        'message' in details &&
        typeof (details as { message: unknown }).message === 'string'
      ) {
        return (details as { message: string }).message;
      }
      const rawCode =
        ('code' in details && typeof (details as { code: unknown }).code === 'string'
          ? (details as { code: string }).code
          : undefined) ??
        ('error' in details && typeof (details as { error: unknown }).error === 'string'
          ? (details as { error: string }).error
          : undefined);
      if (rawCode && rawCode in FRIENDLY_API_ERROR_MESSAGES) {
        return FRIENDLY_API_ERROR_MESSAGES[rawCode];
      }
    }
    if (err.code && err.code in FRIENDLY_API_ERROR_MESSAGES) {
      return FRIENDLY_API_ERROR_MESSAGES[err.code];
    }
    if (err.message in FRIENDLY_API_ERROR_MESSAGES) {
      return FRIENDLY_API_ERROR_MESSAGES[err.message];
    }
    return err.message;
  }
  if (err instanceof Error) {
    return err.message;
  }
  return 'Unexpected error';
}

export type { ScreenRequestOptions, ScreenScopeOptions } from '../types';
export {
  detectClientTargetDevice,
  formatDurationCompact,
  formatLocalTimeHHMM,
  isTimeWindowActive,
} from '../utils/layoutScope';

export const api = new ApiClient();

export function subscribeToMetadataUpdates(
  onRefresh: (libraryId?: string) => void
): () => void {
  const handleWindowEvent = () => {
    onRefresh(undefined);
  };
  if (typeof window !== 'undefined') {
    window.addEventListener('kadr:metadata-updated', handleWindowEvent);
  }

  let es: EventSource | null = null;
  const handleLibraryUpdated = (e: MessageEvent) => {
    let libId: string | undefined;
    try {
      if (typeof e.data === 'string' && e.data) {
        const parsed = JSON.parse(e.data);
        if (parsed && typeof parsed === 'object') {
          if (
            'payload' in parsed &&
            parsed.payload &&
            typeof parsed.payload === 'object' &&
            typeof (parsed.payload as { library_id?: unknown }).library_id === 'string'
          ) {
            libId = (parsed.payload as { library_id: string }).library_id;
          } else if (
            'library_id' in parsed &&
            typeof (parsed as { library_id?: unknown }).library_id === 'string'
          ) {
            libId = (parsed as { library_id: string }).library_id;
          }
        }
      }
    } catch {
      // Ignore malformed payload and still trigger refresh
    }
    onRefresh(libId);
  };

  if (typeof EventSource !== 'undefined') {
    try {
      const token = typeof api.getToken === 'function' ? api.getToken() : null;
      const url = token
        ? `/api/v1/events?token=${encodeURIComponent(token)}`
        : '/api/v1/events';
      es = new EventSource(url);
      if (typeof es.addEventListener === 'function') {
        es.addEventListener(
          'library:updated',
          handleLibraryUpdated as EventListener
        );
      }
    } catch {
      es = null;
    }
  }

  return () => {
    if (typeof window !== 'undefined') {
      window.removeEventListener('kadr:metadata-updated', handleWindowEvent);
    }
    if (es) {
      if (typeof es.removeEventListener === 'function') {
        es.removeEventListener(
          'library:updated',
          handleLibraryUpdated as EventListener
        );
      }
      if (typeof es.close === 'function') {
        es.close();
      }
    }
  };
}
