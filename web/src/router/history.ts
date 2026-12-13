import { useMemo, useSyncExternalStore } from 'react';
import { formatAppRoute, parseAppRoute, type AppRoute } from './routes';

export interface AppLocation {
  pathname: string;
  search: string;
}

const SERVER_LOCATION: AppLocation = { pathname: '/', search: '' };

function readHistoryIdxFromState(state: unknown): number {
  if (
    state &&
    typeof state === 'object' &&
    '__kadrIdx' in state &&
    typeof (state as { __kadrIdx: unknown }).__kadrIdx === 'number' &&
    Number.isFinite((state as { __kadrIdx: number }).__kadrIdx)
  ) {
    return Math.max(0, Math.floor((state as { __kadrIdx: number }).__kadrIdx));
  }
  return 0;
}

let currentHistoryIdx =
  typeof window !== 'undefined' ? readHistoryIdxFromState(window.history.state) : 0;
let popstateBound = false;
let cachedKey = '';
let cachedLocation: AppLocation = SERVER_LOCATION;
const listeners = new Set<() => void>();

function readCurrentLocation(): AppLocation {
  if (typeof window === 'undefined') {
    return SERVER_LOCATION;
  }
  const pathname = window.location.pathname || '/';
  const search = window.location.search || '';
  const key = `${pathname}${search}`;
  if (key !== cachedKey) {
    cachedKey = key;
    cachedLocation = { pathname, search };
  }
  return cachedLocation;
}

function notifyListeners(): void {
  readCurrentLocation();
  for (const listener of Array.from(listeners)) {
    listener();
  }
}

function handlePopState(event: PopStateEvent): void {
  const nextState =
    event && event.state !== undefined
      ? event.state
      : typeof window !== 'undefined'
      ? window.history.state
      : null;
  currentHistoryIdx = readHistoryIdxFromState(nextState);
  notifyListeners();
}

function ensurePopStateListener(): void {
  if (popstateBound || typeof window === 'undefined') return;
  window.addEventListener('popstate', handlePopState);
  popstateBound = true;
}

function subscribe(listener: () => void): () => void {
  ensurePopStateListener();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot(): AppLocation {
  ensurePopStateListener();
  return readCurrentLocation();
}

function getServerSnapshot(): AppLocation {
  return SERVER_LOCATION;
}

function normalizeTargetHref(href: string): {
  pathname: string;
  search: string;
  full: string;
} {
  if (typeof window !== 'undefined') {
    try {
      const resolved = new URL(href, window.location.origin);
      const pathname = resolved.pathname || '/';
      const search = resolved.search || '';
      return { pathname, search, full: `${pathname}${search}${resolved.hash || ''}` };
    } catch {
      // Fall back to string splitting below
    }
  }
  const trimmed = href.trim() || '/';
  const hashIdx = trimmed.indexOf('#');
  const withoutHash = hashIdx >= 0 ? trimmed.slice(0, hashIdx) : trimmed;
  const hash = hashIdx >= 0 ? trimmed.slice(hashIdx) : '';
  const qIdx = withoutHash.indexOf('?');
  const rawPath = qIdx >= 0 ? withoutHash.slice(0, qIdx) : withoutHash;
  const pathname = rawPath.startsWith('/') ? rawPath : `/${rawPath}`;
  const search = qIdx >= 0 ? withoutHash.slice(qIdx) : '';
  return { pathname, search, full: `${pathname}${search}${hash}` };
}

function buildStateWithIdx(idx: number): { __kadrIdx: number } {
  const existing =
    typeof window !== 'undefined' &&
    window.history.state &&
    typeof window.history.state === 'object'
      ? (window.history.state as Record<string, unknown>)
      : null;
  return existing ? { ...existing, __kadrIdx: idx } : { __kadrIdx: idx };
}

export function navigateToHref(
  href: string,
  opts?: { replace?: boolean }
): void {
  if (typeof window === 'undefined') return;
  ensurePopStateListener();

  const target = normalizeTargetHref(href);
  const currentPathname = window.location.pathname || '/';
  const currentSearch = window.location.search || '';
  const isSameUrl =
    target.pathname === currentPathname && target.search === currentSearch;

  if (isSameUrl) {
    if (opts?.replace) {
      window.history.replaceState(
        buildStateWithIdx(currentHistoryIdx),
        '',
        target.full
      );
      notifyListeners();
    }
    return;
  }

  if (opts?.replace) {
    window.history.replaceState(
      buildStateWithIdx(currentHistoryIdx),
      '',
      target.full
    );
  } else {
    currentHistoryIdx += 1;
    window.history.pushState(
      { __kadrIdx: currentHistoryIdx },
      '',
      target.full
    );
  }

  notifyListeners();
}

export function navigateToRoute(
  route: AppRoute,
  opts?: { replace?: boolean }
): void {
  navigateToHref(formatAppRoute(route), opts);
}

export function canNavigateBackInTab(): boolean {
  return currentHistoryIdx > 0;
}

export function goBackInTab(): boolean {
  if (typeof window === 'undefined' || currentHistoryIdx <= 0) {
    return false;
  }
  currentHistoryIdx = Math.max(0, currentHistoryIdx - 1);
  window.history.back();
  return true;
}

export function goBackOrFallback(fallbackRoute: AppRoute): void {
  if (!goBackInTab()) {
    navigateToRoute(fallbackRoute, { replace: true });
  }
}

export function resetHistoryTrackingForTests(): void {
  currentHistoryIdx = 0;
  if (typeof window !== 'undefined') {
    const currentUrl = `${window.location.pathname || '/'}${window.location.search || ''}${window.location.hash || ''}`;
    window.history.replaceState({ __kadrIdx: 0 }, '', currentUrl);
  }
  cachedKey = '';
  cachedLocation =
    typeof window !== 'undefined'
      ? {
          pathname: window.location.pathname || '/',
          search: window.location.search || '',
        }
      : SERVER_LOCATION;
  notifyListeners();
}

export function useAppLocation(): AppLocation {
  return useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot);
}

export function useAppRoute(): AppRoute {
  const { pathname, search } = useAppLocation();
  return useMemo(() => parseAppRoute(pathname, search), [pathname, search]);
}
