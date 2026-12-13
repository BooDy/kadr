import type { FavoritesFilterType, FavoritesSort } from '../types';

export type { FavoritesFilterType, FavoritesSort };

export type AppRoute =
  | { kind: 'home' }
  | {
      kind: 'library';
      libraryId: string;
      page: number; // >= 1
      viewMode: 'catalog' | 'folders';
      folderPath: string;
    }
  | {
      kind: 'favorites';
      page: number; // >= 1
      itemType: FavoritesFilterType;
      sort: FavoritesSort;
    }
  | { kind: 'playlists'; playlistId: string | null }
  | { kind: 'studio' }
  | { kind: 'admin' }
  | { kind: 'item'; itemId: number }
  | { kind: 'watch'; itemId: number; playlistId: string | null };

export const DEFAULT_FAVORITES_TYPE: FavoritesFilterType = 'all';
export const DEFAULT_FAVORITES_SORT: FavoritesSort = 'favorited_at:desc';

export const VALID_FAVORITES_TYPES = new Set<FavoritesFilterType>([
  'all',
  'movie',
  'show',
  'episode',
  'home_videos',
  'live_channel',
  'music',
  'audiobook',
  'anime',
]);

export const VALID_FAVORITES_SORTS = new Set<FavoritesSort>([
  'favorited_at:desc',
  'favorited_at:asc',
  'title:asc',
  'title:desc',
  'rating:desc',
  'release_year:desc',
  'added_at:desc',
  'duration_seconds:asc',
]);

export function parsePositiveInt(raw: string | null | undefined): number | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed) || parsed <= 0) return null;
  return parsed;
}

export function parsePageParam(raw: string | null | undefined): number {
  if (!raw) return 1;
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed) || parsed < 1) return 1;
  return Math.floor(parsed);
}

function safeDecodeURIComponent(segment: string): string | null {
  try {
    return decodeURIComponent(segment);
  } catch {
    return null;
  }
}

function normalizePathname(rawPathname: string): string {
  const qIdx = rawPathname.indexOf('?');
  const pathOnly = qIdx >= 0 ? rawPathname.slice(0, qIdx) : rawPathname;
  if (!pathOnly || pathOnly === '/') return '/';
  const collapsed = pathOnly.replace(/\/+/g, '/').replace(/\/+$/, '');
  return collapsed || '/';
}

export function parseAppRoute(pathname: string, search: string = ''): AppRoute {
  const inlineQIdx = pathname.indexOf('?');
  const effectiveSearch =
    search !== ''
      ? search
      : inlineQIdx >= 0
      ? pathname.slice(inlineQIdx)
      : '';
  const cleanPath = normalizePathname(pathname);
  const params = new URLSearchParams(
    effectiveSearch.startsWith('?') ? effectiveSearch.slice(1) : effectiveSearch
  );

  if (cleanPath === '/') {
    return { kind: 'home' };
  }

  if (cleanPath === '/studio') {
    return { kind: 'studio' };
  }

  if (cleanPath === '/admin') {
    return { kind: 'admin' };
  }

  if (cleanPath === '/favorites') {
    const rawType = params.get('type');
    const itemType =
      rawType && VALID_FAVORITES_TYPES.has(rawType as FavoritesFilterType)
        ? (rawType as FavoritesFilterType)
        : DEFAULT_FAVORITES_TYPE;

    const rawSort = params.get('sort');
    const sort =
      rawSort && VALID_FAVORITES_SORTS.has(rawSort as FavoritesSort)
        ? (rawSort as FavoritesSort)
        : DEFAULT_FAVORITES_SORT;

    const page = parsePageParam(params.get('page'));
    return {
      kind: 'favorites',
      page,
      itemType,
      sort,
    };
  }

  if (cleanPath === '/playlists') {
    return { kind: 'playlists', playlistId: null };
  }

  const segments = cleanPath.slice(1).split('/');

  if (segments.length === 2) {
    const [prefix, rawParam] = segments;

    if (prefix === 'libraries') {
      const libraryId = safeDecodeURIComponent(rawParam)?.trim() ?? '';
      if (!libraryId) {
        return { kind: 'home' };
      }
      const viewMode = params.get('view') === 'folders' ? 'folders' : 'catalog';
      const folderPath =
        viewMode === 'folders' ? (params.get('folder') ?? '').trim() : '';
      const page = parsePageParam(params.get('page'));
      return {
        kind: 'library',
        libraryId,
        page,
        viewMode,
        folderPath,
      };
    }

    if (prefix === 'playlists') {
      const playlistId = safeDecodeURIComponent(rawParam)?.trim() ?? '';
      if (!playlistId) {
        return { kind: 'playlists', playlistId: null };
      }
      return {
        kind: 'playlists',
        playlistId,
      };
    }

    if (prefix === 'items') {
      const itemId = parsePositiveInt(rawParam);
      if (itemId === null) {
        return { kind: 'home' };
      }
      return { kind: 'item', itemId };
    }

    if (prefix === 'watch') {
      const itemId = parsePositiveInt(rawParam);
      if (itemId === null) {
        return { kind: 'home' };
      }
      const rawPlaylist = params.get('playlist')?.trim() ?? '';
      return {
        kind: 'watch',
        itemId,
        playlistId: rawPlaylist ? rawPlaylist : null,
      };
    }
  }

  return { kind: 'home' };
}

export function formatAppRoute(route: AppRoute): string {
  switch (route.kind) {
    case 'home':
      return '/';

    case 'studio':
      return '/studio';

    case 'admin':
      return '/admin';

    case 'item':
      return `/items/${Math.max(1, Math.floor(route.itemId))}`;

    case 'watch': {
      const base = `/watch/${Math.max(1, Math.floor(route.itemId))}`;
      const playlistId = route.playlistId?.trim();
      if (!playlistId) return base;
      const params = new URLSearchParams();
      params.set('playlist', playlistId);
      return `${base}?${params.toString()}`;
    }

    case 'playlists': {
      const playlistId = route.playlistId?.trim();
      if (!playlistId) return '/playlists';
      return `/playlists/${encodeURIComponent(playlistId)}`;
    }

    case 'library': {
      const base = `/libraries/${encodeURIComponent(route.libraryId)}`;
      const params = new URLSearchParams();
      if (route.viewMode === 'folders') {
        params.set('view', 'folders');
        const folder = route.folderPath.trim();
        if (folder) {
          params.set('folder', folder);
        }
      }
      const page = Math.max(1, Math.floor(route.page || 1));
      if (page > 1) {
        params.set('page', String(page));
      }
      const qs = params.toString();
      return qs ? `${base}?${qs}` : base;
    }

    case 'favorites': {
      const params = new URLSearchParams();
      if (route.itemType && route.itemType !== DEFAULT_FAVORITES_TYPE) {
        params.set('type', route.itemType);
      }
      if (route.sort && route.sort !== DEFAULT_FAVORITES_SORT) {
        params.set('sort', route.sort);
      }
      const page = Math.max(1, Math.floor(route.page || 1));
      if (page > 1) {
        params.set('page', String(page));
      }
      const qs = params.toString();
      return qs ? `/favorites?${qs}` : '/favorites';
    }
  }
}

export function buildItemHref(itemId: number): string {
  return formatAppRoute({ kind: 'item', itemId });
}

export function buildWatchHref(itemId: number, playlistId?: string | null): string {
  return formatAppRoute({
    kind: 'watch',
    itemId,
    playlistId: playlistId ?? null,
  });
}

export function buildLibraryHref(
  libraryId: string,
  opts?: {
    page?: number;
    viewMode?: 'catalog' | 'folders';
    folderPath?: string;
  }
): string {
  const viewMode = opts?.viewMode ?? 'catalog';
  return formatAppRoute({
    kind: 'library',
    libraryId,
    page: opts?.page ?? 1,
    viewMode,
    folderPath: viewMode === 'folders' ? (opts?.folderPath ?? '') : '',
  });
}

export function buildFavoritesHref(opts?: {
  page?: number;
  itemType?: FavoritesFilterType;
  sort?: FavoritesSort;
}): string {
  return formatAppRoute({
    kind: 'favorites',
    page: opts?.page ?? 1,
    itemType: opts?.itemType ?? DEFAULT_FAVORITES_TYPE,
    sort: opts?.sort ?? DEFAULT_FAVORITES_SORT,
  });
}

export function buildPlaylistHref(playlistId?: string | null): string {
  return formatAppRoute({
    kind: 'playlists',
    playlistId: playlistId ?? null,
  });
}
