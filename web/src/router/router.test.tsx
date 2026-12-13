import { describe, it, expect, beforeEach } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, act } from '@testing-library/react';
import {
  parseAppRoute,
  formatAppRoute,
  buildItemHref,
  buildWatchHref,
  buildLibraryHref,
  buildFavoritesHref,
  buildPlaylistHref,
  type AppRoute,
} from './routes';
import {
  useAppRoute,
  useAppLocation,
  navigateToHref,
  navigateToRoute,
  canNavigateBackInTab,
  goBackOrFallback,
  resetHistoryTrackingForTests,
} from './history';
import { SpaLink } from './SpaLink';

function splitUrl(url: string): { pathname: string; search: string } {
  const qIdx = url.indexOf('?');
  if (qIdx < 0) {
    return { pathname: url, search: '' };
  }
  return {
    pathname: url.slice(0, qIdx),
    search: url.slice(qIdx),
  };
}

describe('router codec (parseAppRoute & formatAppRoute)', () => {
  it('round-trips canonical routes across all app views and deep links', () => {
    const cases: Array<{ url: string; expected: AppRoute }> = [
      { url: '/', expected: { kind: 'home' } },
      {
        url: '/libraries/movies',
        expected: {
          kind: 'library',
          libraryId: 'movies',
          page: 1,
          viewMode: 'catalog',
          folderPath: '',
        },
      },
      {
        url: '/libraries/movies?page=3',
        expected: {
          kind: 'library',
          libraryId: 'movies',
          page: 3,
          viewMode: 'catalog',
          folderPath: '',
        },
      },
      {
        url: '/libraries/home%20videos?view=folders&folder=2026%2FTrips&page=2',
        expected: {
          kind: 'library',
          libraryId: 'home videos',
          page: 2,
          viewMode: 'folders',
          folderPath: '2026/Trips',
        },
      },
      {
        url: '/favorites',
        expected: {
          kind: 'favorites',
          page: 1,
          itemType: 'all',
          sort: 'favorited_at:desc',
        },
      },
      {
        url: '/favorites?type=movie&sort=rating%3Adesc&page=4',
        expected: {
          kind: 'favorites',
          page: 4,
          itemType: 'movie',
          sort: 'rating:desc',
        },
      },
      { url: '/playlists', expected: { kind: 'playlists', playlistId: null } },
      {
        url: '/playlists/pl-abc',
        expected: { kind: 'playlists', playlistId: 'pl-abc' },
      },
      { url: '/studio', expected: { kind: 'studio' } },
      { url: '/admin', expected: { kind: 'admin' } },
      { url: '/items/42', expected: { kind: 'item', itemId: 42 } },
      {
        url: '/watch/42',
        expected: { kind: 'watch', itemId: 42, playlistId: null },
      },
      {
        url: '/watch/42?playlist=pl-abc',
        expected: { kind: 'watch', itemId: 42, playlistId: 'pl-abc' },
      },
    ];

    for (const { url, expected } of cases) {
      const { pathname, search } = splitUrl(url);
      const parsed = parseAppRoute(pathname, search);
      expect(parsed).toEqual(expected);
      expect(formatAppRoute(parsed)).toBe(url);
    }
  });

  it('normalizes trailing slashes, falls back to home on invalid IDs or unknown paths, and clamps non-positive page params to 1', () => {
    expect(parseAppRoute('/items/0')).toEqual({ kind: 'home' });
    expect(parseAppRoute('/watch/-5')).toEqual({ kind: 'home' });
    expect(parseAppRoute('/items/abc')).toEqual({ kind: 'home' });
    expect(parseAppRoute('/watch/3.14')).toEqual({ kind: 'home' });
    expect(parseAppRoute('/unknown/path')).toEqual({ kind: 'home' });
    expect(parseAppRoute('/items/42/')).toEqual({ kind: 'item', itemId: 42 });

    expect(parseAppRoute('/libraries/movies', '?page=0')).toEqual({
      kind: 'library',
      libraryId: 'movies',
      page: 1,
      viewMode: 'catalog',
      folderPath: '',
    });
    expect(parseAppRoute('/favorites', '?page=-2&type=invalid&sort=bogus')).toEqual({
      kind: 'favorites',
      page: 1,
      itemType: 'all',
      sort: 'favorited_at:desc',
    });
    expect(parseAppRoute('/favorites', '?sort=duration_seconds%3Aasc&page=2')).toEqual({
      kind: 'favorites',
      page: 2,
      itemType: 'all',
      sort: 'duration_seconds:asc',
    });
  });

  it('formats hrefs cleanly with helper builders', () => {
    expect(buildItemHref(42)).toBe('/items/42');
    expect(buildWatchHref(42)).toBe('/watch/42');
    expect(buildWatchHref(42, null)).toBe('/watch/42');
    expect(buildWatchHref(42, 'pl-1')).toBe('/watch/42?playlist=pl-1');
    expect(buildLibraryHref('movies')).toBe('/libraries/movies');
    expect(buildLibraryHref('movies', { page: 1 })).toBe('/libraries/movies');
    expect(buildLibraryHref('movies', { page: 3 })).toBe('/libraries/movies?page=3');
    expect(
      buildLibraryHref('home videos', {
        viewMode: 'folders',
        folderPath: '2026/Trips',
        page: 2,
      })
    ).toBe('/libraries/home%20videos?view=folders&folder=2026%2FTrips&page=2');
    expect(buildFavoritesHref()).toBe('/favorites');
    expect(
      buildFavoritesHref({ itemType: 'movie', sort: 'rating:desc', page: 4 })
    ).toBe('/favorites?type=movie&sort=rating%3Adesc&page=4');
    expect(buildPlaylistHref()).toBe('/playlists');
    expect(buildPlaylistHref('pl-abc')).toBe('/playlists/pl-abc');
  });
});

describe('history store & <SpaLink />', () => {
  beforeEach(() => {
    window.history.replaceState(null, '', '/');
    resetHistoryTrackingForTests();
  });

  it('plain left-click prevents default, navigates in-app, updates useAppRoute subscribers, and tracks in-tab history', () => {
    function RouteProbe() {
      const route = useAppRoute();
      const loc = useAppLocation();
      return (
        <div>
          <span data-testid="route-json">{JSON.stringify(route)}</span>
          <span data-testid="loc-path">{loc.pathname + loc.search}</span>
          <SpaLink href="/watch/42">Play Movie</SpaLink>
        </div>
      );
    }

    render(<RouteProbe />);
    expect(screen.getByTestId('loc-path')).toHaveTextContent('/');
    expect(canNavigateBackInTab()).toBe(false);

    const link = screen.getByRole('link', { name: 'Play Movie' });
    expect(link).toHaveAttribute('href', '/watch/42');

    const clickEvent = new MouseEvent('click', {
      bubbles: true,
      cancelable: true,
      button: 0,
    });
    const notCancelled = fireEvent(link, clickEvent);

    expect(notCancelled).toBe(false);
    expect(clickEvent.defaultPrevented).toBe(true);
    expect(window.location.pathname).toBe('/watch/42');
    expect(canNavigateBackInTab()).toBe(true);
    expect(screen.getByTestId('loc-path')).toHaveTextContent('/watch/42');
    expect(JSON.parse(screen.getByTestId('route-json').textContent || '{}')).toEqual({
      kind: 'watch',
      itemId: 42,
      playlistId: null,
    });
  });

  it('allows native browser behavior without preventDefault or JS location mutation on modifier clicks, middle-click, and target="_blank"', () => {
    render(
      <div>
        <SpaLink href="/watch/42">Normal Link</SpaLink>
        <SpaLink href="/items/99" target="_blank">
          New Tab Link
        </SpaLink>
      </div>
    );

    const normalLink = screen.getByRole('link', { name: 'Normal Link' });
    const blankLink = screen.getByRole('link', { name: 'New Tab Link' });

    // Prevent jsdom's unimplemented navigation console error at window capture boundary
    // after <SpaLink /> finishes bubbling without calling preventDefault().
    const observedAtWindow: boolean[] = [];
    const preventJsdomNav = (e: MouseEvent) => {
      observedAtWindow.push(e.defaultPrevented);
      e.preventDefault();
    };
    window.addEventListener('click', preventJsdomNav);

    try {
      const nonInterceptedInits: MouseEventInit[] = [
        { button: 0, ctrlKey: true },
        { button: 0, metaKey: true },
        { button: 0, shiftKey: true },
        { button: 0, altKey: true },
        { button: 1 },
      ];

      for (const init of nonInterceptedInits) {
        observedAtWindow.length = 0;
        const ev = new MouseEvent('click', {
          bubbles: true,
          cancelable: true,
          ...init,
        });
        fireEvent(normalLink, ev);
        expect(observedAtWindow).toEqual([false]);
        expect(window.location.pathname).toBe('/');
        expect(canNavigateBackInTab()).toBe(false);
      }

      observedAtWindow.length = 0;
      const blankEv = new MouseEvent('click', {
        bubbles: true,
        cancelable: true,
        button: 0,
      });
      fireEvent(blankLink, blankEv);
      expect(observedAtWindow).toEqual([false]);
      expect(window.location.pathname).toBe('/');
      expect(canNavigateBackInTab()).toBe(false);
    } finally {
      window.removeEventListener('click', preventJsdomNav);
    }
  });

  it('reacts to direct window.history state before render, popstate events, replace navigation, and goBackOrFallback', () => {
    window.history.replaceState(null, '', '/items/77');

    function Probe() {
      const route = useAppRoute();
      return <div data-testid="probe">{JSON.stringify(route)}</div>;
    }

    render(<Probe />);
    expect(JSON.parse(screen.getByTestId('probe').textContent || '{}')).toEqual({
      kind: 'item',
      itemId: 77,
    });
    expect(canNavigateBackInTab()).toBe(false);

    // Fresh tab fallback replaces with fallbackRoute when no in-tab push history exists
    act(() => {
      goBackOrFallback({
        kind: 'library',
        libraryId: 'movies',
        page: 1,
        viewMode: 'catalog',
        folderPath: '',
      });
    });
    expect(window.location.pathname).toBe('/libraries/movies');
    expect(canNavigateBackInTab()).toBe(false);

    // Pushing a new route increments depth; popstate updates subscribers
    act(() => {
      navigateToRoute({ kind: 'item', itemId: 88 });
    });
    expect(window.location.pathname).toBe('/items/88');
    expect(canNavigateBackInTab()).toBe(true);

    act(() => {
      navigateToHref('/favorites?page=2', { replace: true });
    });
    expect(window.location.pathname + window.location.search).toBe('/favorites?page=2');

    act(() => {
      window.history.replaceState(null, '', '/studio');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });
    expect(JSON.parse(screen.getByTestId('probe').textContent || '{}')).toEqual({
      kind: 'studio',
    });
  });

  it('respects user onClick calling e.preventDefault() without navigating', () => {
    render(
      <SpaLink
        href="/items/42"
        onClick={(e) => {
          e.preventDefault();
        }}
      >
        Guarded Link
      </SpaLink>
    );

    fireEvent.click(screen.getByRole('link', { name: 'Guarded Link' }));
    expect(window.location.pathname).toBe('/');
    expect(canNavigateBackInTab()).toBe(false);
  });

  it('syncs canNavigateBackInTab() via __kadrIdx across native browser Back/Forward popstate events', () => {
    expect(canNavigateBackInTab()).toBe(false);

    act(() => {
      navigateToHref('/items/42');
    });
    expect(window.location.pathname).toBe('/items/42');
    expect(window.history.state).toMatchObject({ __kadrIdx: 1 });
    expect(canNavigateBackInTab()).toBe(true);

    act(() => {
      navigateToHref('/watch/42', { replace: true });
    });
    expect(window.location.pathname).toBe('/watch/42');
    expect(window.history.state).toMatchObject({ __kadrIdx: 1 });
    expect(canNavigateBackInTab()).toBe(true);

    // Simulate native browser Back button returning to initial entry (__kadrIdx: 0 / null)
    act(() => {
      window.history.replaceState({ __kadrIdx: 0 }, '', '/');
      window.dispatchEvent(new PopStateEvent('popstate', { state: { __kadrIdx: 0 } }));
    });
    expect(window.location.pathname).toBe('/');
    expect(canNavigateBackInTab()).toBe(false);

    // Simulate native browser Forward button advancing back to __kadrIdx: 1
    act(() => {
      window.history.replaceState({ __kadrIdx: 1 }, '', '/watch/42');
      window.dispatchEvent(new PopStateEvent('popstate', { state: { __kadrIdx: 1 } }));
    });
    expect(window.location.pathname).toBe('/watch/42');
    expect(canNavigateBackInTab()).toBe(true);
  });
});
