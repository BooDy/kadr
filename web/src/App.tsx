import { useState, useEffect, useCallback, useRef, type FC } from 'react';
import {
  Film,
  Heart,
  Home,
  Layers,
  ListVideo,
  Tv,
  Sparkles,
  Music,
  Video,
  BookOpen,
  Folder,
  LogOut,
  Users,
  Settings,
  Lock,
  Unlock,
  Search,
} from 'lucide-react';
import { api, extractLockedLibraryId } from './api/client';
import {
  SpaLink,
  type AppRoute,
  buildFavoritesHref,
  buildLibraryHref,
  buildPlaylistHref,
  canNavigateBackInTab,
  formatAppRoute,
  goBackOrFallback,
  navigateToRoute,
  useAppRoute,
} from './router';
import type { Library, MediaType, PlaylistItemView, User } from './types';
import { ProfileSelect } from './components/auth/ProfileSelect';
import { SetupWizard } from './components/auth/SetupWizard';
import { ProfileSettingsModal } from './components/auth/ProfileSettingsModal';
import { PinKeypad } from './components/auth/PinKeypad';
import { BrowseScreen } from './components/browse/BrowseScreen';
import { ItemDetailsModal } from './components/browse/ItemDetailsModal';
import { CinemaPlayer } from './components/player/CinemaPlayer';
import { AdminDashboard } from './components/admin/AdminDashboard';
import { LayoutStudio } from './components/studio/LayoutStudio';
import { PlaylistsScreen } from './components/playlists/PlaylistsScreen';
import { FavoritesScreen } from './components/favorites/FavoritesScreen';
import { GlobalSearchModal } from './components/search/GlobalSearchModal';

export type NavView =
  | 'home'
  | `library-${string}`
  | 'playlists'
  | 'favorites'
  | 'studio'
  | 'player'
  | 'admin';

type BrowseRoute = Exclude<AppRoute, { kind: 'item' } | { kind: 'watch' }>;

function isBrowseRoute(route: AppRoute): route is BrowseRoute {
  return route.kind !== 'item' && route.kind !== 'watch';
}

const getLibraryIcon = (mediaType: MediaType | string) => {
  switch (mediaType) {
    case 'movie':
    case 'Movie' as unknown:
      return <Film className="h-4 w-4" />;
    case 'show':
    case 'Show' as unknown:
      return <Tv className="h-4 w-4" />;
    case 'anime':
    case 'Anime' as unknown:
      return <Sparkles className="h-4 w-4" />;
    case 'music':
    case 'Music' as unknown:
      return <Music className="h-4 w-4" />;
    case 'home_videos':
    case 'HomeVideos' as unknown:
      return <Video className="h-4 w-4" />;
    case 'audiobook':
    case 'Audiobook' as unknown:
      return <BookOpen className="h-4 w-4" />;
    default:
      return <Folder className="h-4 w-4" />;
  }
};

export const App: FC = () => {
  const route = useAppRoute();
  const [backgroundRoute, setBackgroundRoute] = useState<BrowseRoute>(() =>
    isBrowseRoute(route) ? route : { kind: 'home' }
  );
  const [hasVisitedBrowseInTab, setHasVisitedBrowseInTab] = useState<boolean>(
    () => isBrowseRoute(route)
  );
  const [resolvedModalLibraryId, setResolvedModalLibraryId] = useState<
    string | null
  >(null);

  const [currentUser, setCurrentUser] = useState<User | null>(() =>
    api.getUser()
  );
  const [isSetupRequired, setIsSetupRequired] = useState(false);
  const [initialServerName, setInitialServerName] = useState(
    'Kadr Media Server'
  );
  const [isAuthModalOpen, setIsAuthModalOpen] = useState(false);
  const [isProfileSettingsOpen, setIsProfileSettingsOpen] = useState(false);

  const [playerQueue, setPlayerQueue] = useState<PlaylistItemView[] | null>(
    null
  );
  const [playerQueueIndex, setPlayerQueueIndex] = useState<number>(0);
  const [activeQueuePlaylistId, setActiveQueuePlaylistId] = useState<
    string | null
  >(null);

  // Library and unlock state
  const [libraries, setLibraries] = useState<Library[]>([]);
  const [hasLoadedLibraries, setHasLoadedLibraries] = useState<boolean>(false);
  const librariesRef = useRef<Library[]>([]);
  librariesRef.current = libraries;
  const [unlockedLibraryIds, setUnlockedLibraryIds] = useState<string[]>(() =>
    api.getUnlockedLibraryIds()
  );
  const [unlockRevision, setUnlockRevision] = useState<number>(0);
  const [libraryToUnlock, setLibraryToUnlock] = useState<Library | null>(null);
  const [pendingUnlockRoute, setPendingUnlockRoute] =
    useState<AppRoute | null>(null);
  const [isSearchOpen, setIsSearchOpen] = useState(false);

  useEffect(() => {
    if (isBrowseRoute(route)) {
      setBackgroundRoute(route);
      setHasVisitedBrowseInTab(true);
    }
  }, [route]);

  useEffect(() => {
    if (route.kind !== 'item') {
      setResolvedModalLibraryId(null);
    }
  }, [route]);

  // Keep non-admin users out of /admin
  useEffect(() => {
    if (currentUser && currentUser.role !== 'admin' && route.kind === 'admin') {
      navigateToRoute({ kind: 'home' }, { replace: true });
      setBackgroundRoute({ kind: 'home' });
    }
  }, [currentUser, route.kind]);

  const refreshLibraries = useCallback(() => {
    Promise.resolve(api.getLibraries())
      .then((libs) => {
        if (Array.isArray(libs)) {
          setLibraries(libs);
          setLibraryToUnlock((prev) => {
            if (!prev) return null;
            const match = libs.find((l) => l.id === prev.id);
            return match ? match : prev;
          });
        }
      })
      .catch(() => [])
      .finally(() => {
        setHasLoadedLibraries(true);
      });
    setUnlockedLibraryIds(api.getUnlockedLibraryIds());
  }, []);

  const promptLibraryUnlock = useCallback(
    (libraryId: string, nextRouteOnUnlock?: AppRoute | null) => {
      if (nextRouteOnUnlock !== undefined) {
        setPendingUnlockRoute(nextRouteOnUnlock);
      }
      const existing = librariesRef.current.find((l) => l.id === libraryId);
      if (existing) {
        setLibraryToUnlock(existing);
        return;
      }

      const fallbackLib: Library = {
        id: libraryId,
        name: 'Private Library',
        path: '',
        media_type: 'movie',
        is_private: true,
        created_at: 0,
      };
      setLibraryToUnlock(fallbackLib);

      if (typeof api.getLibraries === 'function') {
        Promise.resolve(api.getLibraries())
          .then((libs) => {
            if (!Array.isArray(libs)) return;
            setLibraries(libs);
            const found = libs.find((l) => l.id === libraryId);
            if (found) {
              setLibraryToUnlock((prev) =>
                prev && prev.id === libraryId ? found : prev
              );
            }
          })
          .catch(() => {});
      }
    },
    []
  );

  const handleLibraryLocked = useCallback(
    (libraryId: string) => {
      if (!libraryId) return;
      promptLibraryUnlock(libraryId, null);
    },
    [promptLibraryUnlock]
  );

  // Hydrate playlist queue when opening /watch/:itemId?playlist=:playlistId directly in a fresh tab
  const watchItemId = route.kind === 'watch' ? route.itemId : null;
  const watchPlaylistId = route.kind === 'watch' ? route.playlistId : null;
  const hasMatchingInMemoryQueue =
    watchItemId !== null &&
    watchPlaylistId !== null &&
    playerQueue !== null &&
    activeQueuePlaylistId === watchPlaylistId &&
    playerQueue.some((it) => it.card.id === watchItemId);

  useEffect(() => {
    if (
      !currentUser ||
      isSetupRequired ||
      watchItemId === null ||
      !watchPlaylistId ||
      hasMatchingInMemoryQueue ||
      typeof api.getPlaylist !== 'function'
    ) {
      return;
    }

    let isCancelled = false;
    Promise.resolve(api.getPlaylist(watchPlaylistId))
      .then((detail) => {
        if (isCancelled || !detail?.items || detail.items.length === 0) return;
        const matchedIdx = detail.items.findIndex(
          (it) => it.card.id === watchItemId
        );
        setPlayerQueue(detail.items);
        setPlayerQueueIndex(matchedIdx >= 0 ? matchedIdx : 0);
        setActiveQueuePlaylistId(watchPlaylistId);
      })
      .catch((err: unknown) => {
        if (isCancelled) return;
        const lockedLibId = extractLockedLibraryId(err);
        if (lockedLibId) {
          handleLibraryLocked(lockedLibId);
        }
      });

    return () => {
      isCancelled = true;
    };
    // Note: playerQueue is intentionally not a dependency (only checked via
    // hasMatchingInMemoryQueue when true) so a partial mixed playlist response
    // before PIN unlock does not cause a duplicate fetch until unlockRevision bumps.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    currentUser?.id,
    isSetupRequired,
    watchItemId,
    watchPlaylistId,
    unlockRevision,
    handleLibraryLocked,
  ]);

  const enterSetupMode = useCallback(() => {
    api.clearToken();
    api.clearUnlockedTokens();
    setUnlockedLibraryIds([]);
    setUnlockRevision(0);
    setLibraries([]);
    setHasLoadedLibraries(false);
    setLibraryToUnlock(null);
    setPendingUnlockRoute(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setActiveQueuePlaylistId(null);
    setBackgroundRoute({ kind: 'home' });
    setHasVisitedBrowseInTab(true);
    setIsSearchOpen(false);
    setIsAuthModalOpen(false);
    setIsProfileSettingsOpen(false);
    setCurrentUser(null);
    setIsSetupRequired(true);
    navigateToRoute({ kind: 'home' }, { replace: true });
  }, []);

  useEffect(() => {
    const user = api.getUser();
    if (user) {
      setCurrentUser(user);
      refreshLibraries();
    }
  }, [refreshLibraries]);

  useEffect(() => {
    let isMounted = true;
    const maybe =
      typeof api.getDiscoveryInfo === 'function'
        ? api.getDiscoveryInfo()
        : undefined;
    if (maybe && typeof maybe.then === 'function') {
      maybe
        .then((res) => {
          if (!isMounted || !res) return;
          if (res.name) {
            setInitialServerName(res.name);
          }
          if (res.setup_completed === false) {
            enterSetupMode();
          }
        })
        .catch(() => {
          // Ignore discovery errors; ProfileSelect or normal auth handles offline state
        });
    }
    return () => {
      isMounted = false;
    };
  }, [enterSetupMode]);

  useEffect(() => {
    if (!currentUser || isSetupRequired) return;

    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setIsSearchOpen((prev) => !prev);
        return;
      }

      if (!e.ctrlKey && !e.metaKey && !e.altKey && e.key === '/') {
        const target = e.target as HTMLElement | null;
        const active =
          typeof document !== 'undefined'
            ? (document.activeElement as HTMLElement | null)
            : null;
        const isEditableElement = (el: HTMLElement | null): boolean => {
          if (!el || typeof el.tagName !== 'string') return false;
          const tag = el.tagName.toLowerCase();
          if (tag === 'input' || tag === 'textarea' || tag === 'select') {
            return true;
          }
          if (
            el.isContentEditable ||
            el.getAttribute?.('contenteditable') === 'true' ||
            el.getAttribute?.('contenteditable') === '' ||
            Boolean(
              el.closest?.('[contenteditable="true"], [contenteditable=""]')
            )
          ) {
            return true;
          }
          return false;
        };

        if (isEditableElement(target) || isEditableElement(active)) {
          return;
        }

        if (
          isSearchOpen ||
          isAuthModalOpen ||
          isProfileSettingsOpen ||
          libraryToUnlock !== null ||
          route.kind === 'item' ||
          route.kind === 'watch'
        ) {
          return;
        }

        e.preventDefault();
        setIsSearchOpen(true);
      }
    };

    window.addEventListener('keydown', handleGlobalKeyDown);
    return () => window.removeEventListener('keydown', handleGlobalKeyDown);
  }, [
    currentUser,
    isSetupRequired,
    isSearchOpen,
    isAuthModalOpen,
    isProfileSettingsOpen,
    libraryToUnlock,
    route.kind,
  ]);

  const handleAuthSuccess = (token: string, user: User) => {
    const wasSwitchingActiveProfile = currentUser !== null || isAuthModalOpen;
    api.clearUnlockedTokens();
    setUnlockedLibraryIds([]);
    setUnlockRevision(0);
    setLibraryToUnlock(null);
    setPendingUnlockRoute(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setActiveQueuePlaylistId(null);
    setIsSearchOpen(false);
    if (wasSwitchingActiveProfile) {
      setBackgroundRoute({ kind: 'home' });
      setHasVisitedBrowseInTab(true);
      navigateToRoute({ kind: 'home' }, { replace: true });
    }
    api.setToken(token);
    api.setUser(user);
    setCurrentUser(user);
    setIsAuthModalOpen(false);
    setIsProfileSettingsOpen(false);
    refreshLibraries();
  };

  const handleCurrentUserUpdated = useCallback((updated: User) => {
    setCurrentUser(updated);
    if (updated.role !== 'admin') {
      setBackgroundRoute((prev) =>
        prev.kind === 'admin' ? { kind: 'home' } : prev
      );
      if (window.location.pathname.startsWith('/admin')) {
        navigateToRoute({ kind: 'home' }, { replace: true });
      }
    }
  }, []);

  const handleLogout = () => {
    api.logout();
    setCurrentUser(null);
    setUnlockedLibraryIds([]);
    setUnlockRevision(0);
    setHasLoadedLibraries(false);
    setLibraryToUnlock(null);
    setPendingUnlockRoute(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setActiveQueuePlaylistId(null);
    setIsSearchOpen(false);
    setBackgroundRoute({ kind: 'home' });
    setHasVisitedBrowseInTab(true);
    setIsAuthModalOpen(false);
    setIsProfileSettingsOpen(false);
    navigateToRoute({ kind: 'home' }, { replace: true });
  };

  const isLibraryUnlockedNow = useCallback(
    (libraryId: string): boolean =>
      unlockedLibraryIds.includes(libraryId) || api.isLibraryUnlocked(libraryId),
    [unlockedLibraryIds]
  );

  // Prompt PIN automatically when opening /libraries/<privateId> directly in a fresh tab or via history
  useEffect(() => {
    if (!currentUser || isSetupRequired || route.kind !== 'library') return;
    const lib = libraries.find((l) => l.id === route.libraryId);
    if (
      lib?.is_private &&
      !isLibraryUnlockedNow(lib.id) &&
      libraryToUnlock?.id !== lib.id
    ) {
      setPendingUnlockRoute(null);
      setLibraryToUnlock(lib);
    }
  }, [
    currentUser,
    isSetupRequired,
    route,
    libraries,
    unlockedLibraryIds,
    libraryToUnlock,
    isLibraryUnlockedNow,
  ]);

  const handleSelectLibrary = (lib: Library) => {
    const targetRoute: AppRoute = {
      kind: 'library',
      libraryId: lib.id,
      page: 1,
      viewMode: 'catalog',
      folderPath: '',
    };
    if (lib.is_private && !isLibraryUnlockedNow(lib.id)) {
      promptLibraryUnlock(lib.id, targetRoute);
      return;
    }
    navigateToRoute(targetRoute);
  };

  const handleNavigateToFolder = (libraryId: string, folderPath: string) => {
    const lib = libraries.find((l) => l.id === libraryId);
    const targetRoute: AppRoute = {
      kind: 'library',
      libraryId,
      page: 1,
      viewMode: 'folders',
      folderPath,
    };

    if (lib && lib.is_private && !isLibraryUnlockedNow(lib.id)) {
      promptLibraryUnlock(lib.id, targetRoute);
      return;
    }

    navigateToRoute(targetRoute);
  };

  const handleUnlockSuccess = () => {
    const target = pendingUnlockRoute;
    setPendingUnlockRoute(null);
    setLibraryToUnlock(null);
    setUnlockRevision((r) => r + 1);
    if (target) {
      navigateToRoute(target);
    }
  };

  const handleInspectItem = useCallback((itemId: number) => {
    if (itemId <= 0) return;
    navigateToRoute({ kind: 'item', itemId });
  }, []);

  const handlePlayItem = useCallback(
    (itemId: number) => {
      if (itemId <= 0) return;
      setPlayerQueue(null);
      setPlayerQueueIndex(0);
      setActiveQueuePlaylistId(null);
      navigateToRoute(
        { kind: 'watch', itemId, playlistId: null },
        { replace: route.kind === 'item' }
      );
    },
    [route.kind]
  );

  const handlePlayQueue = useCallback(
    (
      items: PlaylistItemView[],
      startIndex = 0,
      playlistId: string | null = null
    ) => {
      if (items.length === 0) return;
      const clamped = Math.max(0, Math.min(startIndex, items.length - 1));
      const effectivePlaylistId =
        playlistId ??
        (route.kind === 'playlists' ? route.playlistId : null) ??
        (backgroundRoute.kind === 'playlists'
          ? backgroundRoute.playlistId
          : null);
      setPlayerQueue(items);
      setPlayerQueueIndex(clamped);
      setActiveQueuePlaylistId(effectivePlaylistId);
      navigateToRoute({
        kind: 'watch',
        itemId: items[clamped].card.id,
        playlistId: effectivePlaylistId,
      });
    },
    [route, backgroundRoute]
  );

  const activeNavRoute: BrowseRoute = isBrowseRoute(route)
    ? route
    : backgroundRoute;

  const activeLibraryRecord =
    activeNavRoute.kind === 'library'
      ? libraries.find((l) => l.id === activeNavRoute.libraryId)
      : undefined;
  const isActiveLibraryPendingResolution =
    activeNavRoute.kind === 'library' &&
    !activeLibraryRecord &&
    !hasLoadedLibraries;
  const isActiveLibraryLocked =
    activeNavRoute.kind === 'library' &&
    Boolean(activeLibraryRecord?.is_private) &&
    !isLibraryUnlockedNow(activeNavRoute.libraryId);

  const shouldRenderBackgroundBrowse =
    route.kind !== 'watch' &&
    (route.kind !== 'item' || hasVisitedBrowseInTab);

  const unlockedKey = `${unlockedLibraryIds.join(',')}-${unlockRevision}`;

  const navItemClass = (isActive: boolean) =>
    `flex items-center gap-2 px-3 py-2 rounded-xl transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
      isActive
        ? 'text-accent bg-canvas/70 font-semibold border border-border-subtle'
        : 'text-muted hover:text-text-main hover:bg-panel-hover border border-transparent'
    }`;

  return (
    <div className="min-h-screen bg-canvas text-text-main flex flex-col font-sans selection:bg-accent selection:text-white">
      {/* Cinema App Header */}
      <header className="sticky top-0 z-40 w-full border-b border-border-subtle bg-panel/95 backdrop-blur-md">
        <div className="mx-auto flex h-16 max-w-7xl items-center justify-between px-4 sm:px-6 lg:px-8">
          {/* Logo & Brand */}
          <div className="flex items-center gap-8">
            <SpaLink
              href="/"
              className="flex items-center gap-2.5 text-left group focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none rounded-xl"
            >
              <img
                src="/kadr-logo-ui.png"
                alt="KADR Logo"
                className="h-9 w-9 object-contain drop-shadow group-hover:scale-105 transition-transform duration-200"
              />
              <span className="text-xl font-bold tracking-tight text-text-main group-hover:text-accent transition-colors">
                KADR
              </span>
            </SpaLink>

            {/* Navigation Links */}
            <nav
              aria-label="Primary"
              className="hidden md:flex items-center gap-1 text-sm font-medium"
            >
              <SpaLink
                href="/"
                aria-current={
                  activeNavRoute.kind === 'home' ? 'page' : undefined
                }
                className={navItemClass(activeNavRoute.kind === 'home')}
              >
                <Home aria-hidden="true" className="h-4 w-4" />
                Home
              </SpaLink>

              {currentUser && !isSetupRequired && (
                <>
                  <SpaLink
                    href={buildPlaylistHref()}
                    aria-current={
                      activeNavRoute.kind === 'playlists' ? 'page' : undefined
                    }
                    className={navItemClass(
                      activeNavRoute.kind === 'playlists'
                    )}
                  >
                    <ListVideo aria-hidden="true" className="h-4 w-4" />
                    Playlists
                  </SpaLink>

                  <SpaLink
                    href={buildFavoritesHref()}
                    aria-current={
                      activeNavRoute.kind === 'favorites' ? 'page' : undefined
                    }
                    className={navItemClass(
                      activeNavRoute.kind === 'favorites'
                    )}
                  >
                    <Heart aria-hidden="true" className="h-4 w-4" />
                    Favorites
                  </SpaLink>

                  <SpaLink
                    href={formatAppRoute({ kind: 'studio' })}
                    aria-current={
                      activeNavRoute.kind === 'studio' ? 'page' : undefined
                    }
                    className={navItemClass(activeNavRoute.kind === 'studio')}
                  >
                    <Layers aria-hidden="true" className="h-4 w-4" />
                    Studio
                  </SpaLink>
                </>
              )}

              {/* Dynamic Library Navigation Tabs */}
              {!isSetupRequired &&
                libraries.map((lib) => {
                  const isUnlocked = isLibraryUnlockedNow(lib.id);
                  const isCurrent =
                    activeNavRoute.kind === 'library' &&
                    activeNavRoute.libraryId === lib.id;
                  return (
                    <SpaLink
                      key={lib.id}
                      href={buildLibraryHref(lib.id)}
                      aria-current={isCurrent ? 'page' : undefined}
                      onPlainClick={(e) => {
                        e.preventDefault();
                        handleSelectLibrary(lib);
                      }}
                      className={navItemClass(isCurrent)}
                    >
                      {lib.is_private ? (
                        isUnlocked ? (
                          <Unlock className="h-4 w-4 text-accent" />
                        ) : (
                          <Lock className="h-4 w-4 text-highlight" />
                        )
                      ) : (
                        getLibraryIcon(lib.media_type)
                      )}
                      <span>{lib.name}</span>
                      {lib.is_private && (
                        <span
                          className={`text-[10px] px-1.5 py-0.5 rounded-md font-medium border flex items-center gap-1 ${
                            isUnlocked
                              ? 'bg-panel text-accent border-border-subtle'
                              : 'bg-panel text-highlight border-border-subtle'
                          }`}
                        >
                          {isUnlocked ? (
                            <Unlock className="w-2.5 h-2.5" />
                          ) : (
                            <Lock className="w-2.5 h-2.5" />
                          )}
                          {isUnlocked ? 'Unlocked' : 'Private'}
                        </span>
                      )}
                    </SpaLink>
                  );
                })}

              {currentUser?.role === 'admin' && !isSetupRequired && (
                <SpaLink
                  href={formatAppRoute({ kind: 'admin' })}
                  aria-current={
                    activeNavRoute.kind === 'admin' ? 'page' : undefined
                  }
                  className={navItemClass(activeNavRoute.kind === 'admin')}
                >
                  <Settings className="h-4 w-4" />
                  Admin
                </SpaLink>
              )}
            </nav>
          </div>

          {/* User Profile / Auth Area */}
          <div className="flex items-center gap-3">
            {currentUser && !isSetupRequired ? (
              <div className="flex items-center gap-2 sm:gap-3">
                {/* Global Search Trigger */}
                <button
                  type="button"
                  onClick={() => setIsSearchOpen(true)}
                  aria-label="Search"
                  title="Search (Ctrl+K or /)"
                  className="flex items-center gap-2 px-3 py-1.5 rounded-xl text-xs font-medium text-text-main hover:text-accent bg-canvas/60 hover:bg-panel-hover border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                >
                  <Search className="h-3.5 w-3.5 text-accent" />
                  <span className="hidden sm:inline">Search</span>
                  <kbd className="hidden lg:inline-block rounded bg-panel px-1.5 py-0.5 font-mono text-[10px] text-muted border border-border-subtle">
                    /
                  </kbd>
                </button>

                {/* Active user avatar chip */}
                <button
                  type="button"
                  onClick={() => setIsProfileSettingsOpen(true)}
                  aria-label="Edit Profile"
                  title="Edit Profile"
                  className="flex items-center gap-2.5 px-3 py-1.5 rounded-full bg-panel hover:bg-panel-hover border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                >
                  <div
                    style={
                      currentUser.avatar_color
                        ? { backgroundColor: currentUser.avatar_color }
                        : undefined
                    }
                    className={`h-6 w-6 rounded-full ${
                      currentUser.avatar_color
                        ? ''
                        : 'bg-gradient-to-tr from-accent to-highlight'
                    } flex items-center justify-center text-xs font-bold text-white uppercase shadow-sm`}
                  >
                    {currentUser.username[0] || 'U'}
                  </div>
                  <span className="text-xs font-medium text-text-main">
                    {currentUser.username}
                  </span>
                  {currentUser.role === 'admin' && (
                    <span className="rounded bg-accent/20 px-1.5 py-0.5 text-[10px] font-semibold text-accent border border-accent/30">
                      ADMIN
                    </span>
                  )}
                </button>

                {/* Switch Profile Button */}
                <button
                  onClick={() => setIsAuthModalOpen(true)}
                  title="Switch Profile"
                  className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl text-xs font-medium text-text-main hover:text-white bg-panel hover:bg-panel-hover border border-border-subtle transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                >
                  <Users className="h-3.5 w-3.5 text-muted" />
                  <span className="hidden sm:inline">Switch Profile</span>
                </button>

                {/* Sign Out Button */}
                <button
                  onClick={handleLogout}
                  title="Sign out"
                  className="p-2 rounded-xl text-muted hover:text-accent hover:bg-panel-hover border border-transparent hover:border-border-subtle transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                >
                  <LogOut className="h-4 w-4" />
                </button>
              </div>
            ) : null}
          </div>
        </div>
      </header>

      {/* Main Content Area */}
      <main className="flex-1 w-full mx-auto max-w-7xl px-4 sm:px-6 lg:px-8 py-8">
        {isSetupRequired ? (
          <div className="flex flex-col items-center justify-center min-h-[60vh]">
            <SetupWizard
              initialServerName={initialServerName}
              onComplete={(token, user) => {
                setIsSetupRequired(false);
                handleAuthSuccess(token, user);
              }}
              onAlreadyConfigured={() => {
                api.clearToken();
                api.clearUnlockedTokens();
                setCurrentUser(null);
                setIsSetupRequired(false);
              }}
            />
          </div>
        ) : !currentUser ? (
          <div className="flex flex-col items-center justify-center min-h-[60vh]">
            <ProfileSelect
              onSuccess={handleAuthSuccess}
              onSetupRequired={() => enterSetupMode()}
            />
          </div>
        ) : (
          <>
            {shouldRenderBackgroundBrowse && activeNavRoute.kind === 'home' && (
              <BrowseScreen
                key={`home-${currentUser.id}-${unlockedKey}`}
                screenId="home"
                onPlayItem={handlePlayItem}
                onInspectItem={handleInspectItem}
                onNavigateToFolder={handleNavigateToFolder}
                onLibraryLocked={handleLibraryLocked}
              />
            )}

            {shouldRenderBackgroundBrowse &&
              activeNavRoute.kind === 'library' &&
              !isActiveLibraryPendingResolution &&
              !isActiveLibraryLocked && (
                <BrowseScreen
                  key={`screen-${activeNavRoute.libraryId}-${unlockedKey}`}
                  screenId={activeNavRoute.libraryId}
                  page={activeNavRoute.page}
                  initialViewMode={activeNavRoute.viewMode}
                  initialFolder={activeNavRoute.folderPath}
                  onPlayItem={handlePlayItem}
                  onInspectItem={handleInspectItem}
                  onPageChange={(nextPage, options) =>
                    navigateToRoute(
                      {
                        kind: 'library',
                        libraryId: activeNavRoute.libraryId,
                        page: nextPage,
                        viewMode: 'catalog',
                        folderPath: '',
                      },
                      options?.replace ? { replace: true } : undefined
                    )
                  }
                  getPageHref={(targetPage) =>
                    buildLibraryHref(activeNavRoute.libraryId, {
                      page: targetPage,
                      viewMode: 'catalog',
                    })
                  }
                  onViewModeChange={(nextMode) =>
                    navigateToRoute({
                      kind: 'library',
                      libraryId: activeNavRoute.libraryId,
                      page: 1,
                      viewMode: nextMode,
                      folderPath: '',
                    })
                  }
                  onFolderStateChange={(nextFolder, nextPage, options) =>
                    navigateToRoute(
                      {
                        kind: 'library',
                        libraryId: activeNavRoute.libraryId,
                        page: nextPage,
                        viewMode: 'folders',
                        folderPath: nextFolder,
                      },
                      options?.replace ? { replace: true } : undefined
                    )
                  }
                  getFolderPageHref={(targetFolder, targetPage) =>
                    buildLibraryHref(activeNavRoute.libraryId, {
                      page: targetPage,
                      viewMode: 'folders',
                      folderPath: targetFolder,
                    })
                  }
                  onNavigateToFolder={handleNavigateToFolder}
                  onLibraryLocked={handleLibraryLocked}
                />
              )}

            {shouldRenderBackgroundBrowse &&
              activeNavRoute.kind === 'playlists' && (
                <PlaylistsScreen
                  key={`playlists-${currentUser.id}-${unlockedKey}`}
                  currentUser={currentUser}
                  activePlaylistId={activeNavRoute.playlistId}
                  onSelectPlaylist={(playlistId) =>
                    navigateToRoute({
                      kind: 'playlists',
                      playlistId,
                    })
                  }
                  onInspectItem={handleInspectItem}
                  onPlayItem={handlePlayItem}
                  onPlayQueue={handlePlayQueue}
                  onNavigateToFolder={handleNavigateToFolder}
                />
              )}

            {shouldRenderBackgroundBrowse &&
              activeNavRoute.kind === 'favorites' && (
                <FavoritesScreen
                  key={`favorites-${currentUser.id}-${unlockedKey}`}
                  currentUser={currentUser}
                  page={activeNavRoute.page}
                  initialItemType={activeNavRoute.itemType}
                  initialSort={activeNavRoute.sort}
                  onQueryChange={(next, options) =>
                    navigateToRoute(
                      {
                        kind: 'favorites',
                        page: next.page,
                        itemType: next.itemType,
                        sort: next.sort,
                      },
                      options?.replace ? { replace: true } : undefined
                    )
                  }
                  onInspectItem={handleInspectItem}
                  onPlayItem={handlePlayItem}
                  onPlayQueue={handlePlayQueue}
                  onNavigateToFolder={handleNavigateToFolder}
                />
              )}

            {shouldRenderBackgroundBrowse &&
              activeNavRoute.kind === 'studio' && (
                <LayoutStudio
                  key={`studio-${currentUser.id}`}
                  currentUser={currentUser}
                  defaultScope="personal"
                  onPlayItem={handlePlayItem}
                />
              )}

            {shouldRenderBackgroundBrowse &&
              activeNavRoute.kind === 'admin' &&
              currentUser.role === 'admin' && (
                <AdminDashboard
                  currentUser={currentUser}
                  onCurrentUserUpdated={handleCurrentUserUpdated}
                  onPlayItem={handlePlayItem}
                  onLibrariesChange={refreshLibraries}
                  onRequiresRelogin={handleLogout}
                />
              )}

            {route.kind === 'item' && (
              <ItemDetailsModal
                key={`item-modal-${route.itemId}-${unlockedKey}`}
                itemId={route.itemId}
                isOpen={true}
                closeOnPlay={false}
                currentUser={currentUser}
                onLibraryLocked={handleLibraryLocked}
                onResolvedLibraryId={setResolvedModalLibraryId}
                onClose={() => {
                  if (canNavigateBackInTab()) {
                    goBackOrFallback(backgroundRoute);
                  } else if (resolvedModalLibraryId) {
                    navigateToRoute(
                      {
                        kind: 'library',
                        libraryId: resolvedModalLibraryId,
                        page: 1,
                        viewMode: 'catalog',
                        folderPath: '',
                      },
                      { replace: true }
                    );
                  } else {
                    navigateToRoute(backgroundRoute, { replace: true });
                  }
                }}
                onPlayItem={(targetId) => {
                  setPlayerQueue(null);
                  setPlayerQueueIndex(0);
                  setActiveQueuePlaylistId(null);
                  navigateToRoute(
                    { kind: 'watch', itemId: targetId, playlistId: null },
                    { replace: true }
                  );
                }}
                onNavigateToFolder={(libId, folderPath) => {
                  handleNavigateToFolder(libId, folderPath);
                }}
              />
            )}

            {route.kind === 'watch' && (
              <CinemaPlayer
                key={`player-${unlockedKey}`}
                itemId={route.itemId}
                onLibraryLocked={handleLibraryLocked}
                returnLabel={
                  backgroundRoute.kind === 'playlists' ||
                  route.playlistId !== null
                    ? 'Back to Playlist'
                    : backgroundRoute.kind === 'favorites'
                    ? 'Back to Favorites'
                    : backgroundRoute.kind === 'studio'
                    ? 'Back to Studio'
                    : 'Back to Browse'
                }
                queue={playerQueue ?? undefined}
                currentIndex={playerQueue ? playerQueueIndex : undefined}
                onSelectQueueIndex={(idx) => {
                  if (playerQueue && playerQueue[idx]) {
                    const nextCardId = playerQueue[idx].card.id;
                    setPlayerQueueIndex(idx);
                    navigateToRoute(
                      {
                        kind: 'watch',
                        itemId: nextCardId,
                        playlistId:
                          activeQueuePlaylistId ?? route.playlistId ?? null,
                      },
                      { replace: true }
                    );
                  }
                }}
                onClose={() => {
                  const fallbackRoute: AppRoute =
                    !hasVisitedBrowseInTab && route.playlistId
                      ? { kind: 'playlists', playlistId: route.playlistId }
                      : backgroundRoute;
                  setPlayerQueue(null);
                  setPlayerQueueIndex(0);
                  setActiveQueuePlaylistId(null);
                  goBackOrFallback(fallbackRoute);
                }}
              />
            )}
          </>
        )}

        {/* Global Search Modal */}
        {currentUser && (
          <GlobalSearchModal
            isOpen={isSearchOpen}
            onClose={() => setIsSearchOpen(false)}
            onSelectItem={(item) => {
              setIsSearchOpen(false);
              navigateToRoute({ kind: 'item', itemId: item.id });
            }}
          />
        )}

        {/* Switch Profile Modal (when already authenticated and user clicked Switch Profile) */}
        {currentUser && isAuthModalOpen && (
          <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 backdrop-blur-sm p-4">
            <div className="relative w-full max-w-2xl rounded-2xl border border-border-subtle bg-panel/95 p-6 sm:p-8 shadow-2xl backdrop-blur-md">
              <ProfileSelect
                currentUser={currentUser}
                onSuccess={handleAuthSuccess}
                onCancel={() => setIsAuthModalOpen(false)}
                onSignOut={handleLogout}
                onSetupRequired={() => enterSetupMode()}
              />
            </div>
          </div>
        )}

        {/* Self-Service Profile Settings Modal */}
        {currentUser && isProfileSettingsOpen && (
          <ProfileSettingsModal
            user={currentUser}
            onClose={() => setIsProfileSettingsOpen(false)}
            onUpdated={handleCurrentUserUpdated}
          />
        )}

        {/* PinKeypad Modal for Private Library Unlock */}
        {libraryToUnlock && (
          <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 backdrop-blur-sm p-4">
            <div className="relative w-full max-w-md rounded-2xl border border-border-subtle bg-panel/95 p-6 sm:p-8 shadow-2xl backdrop-blur-md">
              <PinKeypad
                title={`Unlock ${libraryToUnlock.name}`}
                subtitle="Enter 4-digit library PIN"
                onSubmitPin={async (pin) => {
                  const res = await api.unlockLibrary(libraryToUnlock.id, pin);
                  api.storeUnlockToken(res.library_id, res.token);
                  setUnlockedLibraryIds(api.getUnlockedLibraryIds());
                  handleUnlockSuccess();
                }}
                onSuccess={() => {}}
                onCancel={() => {
                  setLibraryToUnlock(null);
                  setPendingUnlockRoute(null);
                  if (
                    route.kind === 'library' &&
                    !isLibraryUnlockedNow(route.libraryId)
                  ) {
                    setBackgroundRoute({ kind: 'home' });
                    if (canNavigateBackInTab()) {
                      goBackOrFallback({ kind: 'home' });
                    } else {
                      navigateToRoute({ kind: 'home' }, { replace: true });
                    }
                  } else if (
                    (route.kind === 'watch' || route.kind === 'item') &&
                    !canNavigateBackInTab()
                  ) {
                    navigateToRoute({ kind: 'home' }, { replace: true });
                  }
                }}
              />
            </div>
          </div>
        )}
      </main>

      {/* Cinema Footer */}
      <footer className="border-t border-border-subtle py-6 text-center text-xs text-muted">
        <p>Kadr Cinema Server &copy; 2026. Built with Vite, React & Axum.</p>
      </footer>
    </div>
  );
};

export default App;
