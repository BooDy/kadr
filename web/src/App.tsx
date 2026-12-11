import { useState, useEffect, useCallback, type FC } from 'react';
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
import { api } from './api/client';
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
  const [currentView, setCurrentView] = useState<NavView>('home');
  const [previousView, setPreviousView] = useState<Exclude<NavView, 'player'>>('home');
  const [activePlaylistId, setActivePlaylistId] = useState<string | null>(null);
  const [currentUser, setCurrentUser] = useState<User | null>(() => api.getUser());
  const [isSetupRequired, setIsSetupRequired] = useState(false);
  const [initialServerName, setInitialServerName] = useState('Kadr Media Server');
  const [isAuthModalOpen, setIsAuthModalOpen] = useState(false);
  const [isProfileSettingsOpen, setIsProfileSettingsOpen] = useState(false);
  const [activePlayingItemId, setActivePlayingItemId] = useState<number | null>(null);
  const [playerQueue, setPlayerQueue] = useState<PlaylistItemView[] | null>(null);
  const [playerQueueIndex, setPlayerQueueIndex] = useState<number>(0);

  // Library and unlock state
  const [libraries, setLibraries] = useState<Library[]>([]);
  const [unlockedLibraryIds, setUnlockedLibraryIds] = useState<string[]>(() => api.getUnlockedLibraryIds());
  const [libraryToUnlock, setLibraryToUnlock] = useState<Library | null>(null);
  const [activeLibrary, setActiveLibrary] = useState<Library | null>(null);
  const [pendingFolderNav, setPendingFolderNav] = useState<{ libraryId: string; folderPath: string } | null>(null);
  const [activeFolderNav, setActiveFolderNav] = useState<{ libraryId: string; folderPath: string } | null>(null);
  const [isSearchOpen, setIsSearchOpen] = useState(false);
  const [searchSelectedItemId, setSearchSelectedItemId] = useState<number | null>(null);

  const refreshLibraries = useCallback(() => {
    api.getLibraries().then(setLibraries).catch(() => []);
    setUnlockedLibraryIds(api.getUnlockedLibraryIds());
  }, []);

  const enterSetupMode = useCallback(() => {
    api.clearToken();
    api.clearUnlockedTokens();
    setUnlockedLibraryIds([]);
    setLibraries([]);
    setActiveLibrary(null);
    setLibraryToUnlock(null);
    setPendingFolderNav(null);
    setActiveFolderNav(null);
    setActivePlaylistId(null);
    setActivePlayingItemId(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setPreviousView('home');
    setCurrentView('home');
    setIsSearchOpen(false);
    setSearchSelectedItemId(null);
    setIsAuthModalOpen(false);
    setIsProfileSettingsOpen(false);
    setCurrentUser(null);
    setIsSetupRequired(true);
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
      typeof api.getDiscoveryInfo === 'function' ? api.getDiscoveryInfo() : undefined;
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
            Boolean(el.closest?.('[contenteditable="true"], [contenteditable=""]'))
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
          searchSelectedItemId !== null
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
    searchSelectedItemId,
  ]);

  const handleAuthSuccess = (token: string, user: User) => {
    api.clearUnlockedTokens();
    setUnlockedLibraryIds([]);
    setActiveLibrary(null);
    setLibraryToUnlock(null);
    setPendingFolderNav(null);
    setActiveFolderNav(null);
    setActivePlaylistId(null);
    setActivePlayingItemId(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setIsSearchOpen(false);
    setSearchSelectedItemId(null);
    setPreviousView('home');
    setCurrentView('home');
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
      setCurrentView((prev) => (prev === 'admin' ? 'home' : prev));
      setPreviousView((prev) => (prev === 'admin' ? 'home' : prev));
    }
  }, []);

  const handleLogout = () => {
    api.logout();
    setCurrentUser(null);
    setUnlockedLibraryIds([]);
    setActiveLibrary(null);
    setLibraryToUnlock(null);
    setPendingFolderNav(null);
    setActiveFolderNav(null);
    setActivePlaylistId(null);
    setActivePlayingItemId(null);
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setIsSearchOpen(false);
    setSearchSelectedItemId(null);
    setPreviousView('home');
    setCurrentView('home');
    setIsAuthModalOpen(false);
    setIsProfileSettingsOpen(false);
  };

  const handleSelectLibrary = (lib: Library) => {
    if (lib.is_private && !api.isLibraryUnlocked(lib.id) && !unlockedLibraryIds.includes(lib.id)) {
      setLibraryToUnlock(lib);
      return;
    }
    setActiveFolderNav(null);
    setActiveLibrary(lib);
    setCurrentView(`library-${lib.id}`);
  };

  const handleNavigate = (view: NavView) => {
    setActiveFolderNav(null);
    setActiveLibrary(null);
    setCurrentView(view);
  };

  const handleNavigateToFolder = (libraryId: string, folderPath: string) => {
    const lib = libraries.find((l) => l.id === libraryId);
    if (!lib) return;

    const isLocked = lib.is_private && !api.isLibraryUnlocked(lib.id) && !unlockedLibraryIds.includes(lib.id);
    if (isLocked) {
      setPendingFolderNav({ libraryId, folderPath });
      setLibraryToUnlock(lib);
      return;
    }

    setActiveFolderNav({ libraryId, folderPath });
    setActiveLibrary(lib);
    setCurrentView(`library-${lib.id}`);
  };

  const handleUnlockSuccess = (unlockedLib: Library) => {
    if (pendingFolderNav && pendingFolderNav.libraryId === unlockedLib.id) {
      setActiveFolderNav(pendingFolderNav);
      setPendingFolderNav(null);
    } else {
      setActiveFolderNav(null);
    }
    setActiveLibrary(unlockedLib);
    setCurrentView(`library-${unlockedLib.id}`);
    setLibraryToUnlock(null);
  };

  const handlePlayItem = (itemId: number) => {
    if (currentView !== 'player') {
      setPreviousView(currentView);
    }
    setPlayerQueue(null);
    setPlayerQueueIndex(0);
    setActivePlayingItemId(itemId);
    setCurrentView('player');
  };

  const handlePlayQueue = (items: PlaylistItemView[], startIndex = 0) => {
    if (items.length === 0) return;
    const clamped = Math.max(0, Math.min(startIndex, items.length - 1));
    if (currentView !== 'player') {
      setPreviousView(currentView);
    }
    setPlayerQueue(items);
    setPlayerQueueIndex(clamped);
    setActivePlayingItemId(items[clamped].card.id);
    setCurrentView('player');
  };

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
            <button
              onClick={() => handleNavigate('home')}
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
            </button>

            {/* Navigation Links */}
            <nav aria-label="Primary" className="hidden md:flex items-center gap-1 text-sm font-medium">
              <button
                type="button"
                aria-current={currentView === 'home' ? 'page' : undefined}
                onClick={() => handleNavigate('home')}
                className={navItemClass(currentView === 'home')}
              >
                <Home aria-hidden="true" className="h-4 w-4" />
                Home
              </button>

              {currentUser && !isSetupRequired && (
                <>
                  <button
                    type="button"
                    aria-current={currentView === 'playlists' ? 'page' : undefined}
                    onClick={() => {
                      setActivePlaylistId(null);
                      handleNavigate('playlists');
                    }}
                    className={navItemClass(currentView === 'playlists')}
                  >
                    <ListVideo aria-hidden="true" className="h-4 w-4" />
                    Playlists
                  </button>

                  <button
                    type="button"
                    aria-current={currentView === 'favorites' ? 'page' : undefined}
                    onClick={() => handleNavigate('favorites')}
                    className={navItemClass(currentView === 'favorites')}
                  >
                    <Heart aria-hidden="true" className="h-4 w-4" />
                    Favorites
                  </button>

                  <button
                    type="button"
                    aria-current={currentView === 'studio' ? 'page' : undefined}
                    onClick={() => handleNavigate('studio')}
                    className={navItemClass(currentView === 'studio')}
                  >
                    <Layers aria-hidden="true" className="h-4 w-4" />
                    Studio
                  </button>
                </>
              )}

              {/* Dynamic Library Navigation Tabs */}
              {!isSetupRequired &&
                libraries.map((lib) => {
                  const isUnlocked = unlockedLibraryIds.includes(lib.id) || api.isLibraryUnlocked(lib.id);
                  const isCurrent = currentView === `library-${lib.id}`;
                  return (
                    <button
                      key={lib.id}
                      onClick={() => handleSelectLibrary(lib)}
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
                          {isUnlocked ? <Unlock className="w-2.5 h-2.5" /> : <Lock className="w-2.5 h-2.5" />}
                          {isUnlocked ? 'Unlocked' : 'Private'}
                        </span>
                      )}
                    </button>
                  );
                })}

              {currentUser?.role === 'admin' && !isSetupRequired && (
                <button
                  onClick={() => handleNavigate('admin')}
                  className={navItemClass(currentView === 'admin')}
                >
                  <Settings className="h-4 w-4" />
                  Admin
                </button>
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
            {currentView === 'home' && (
              <BrowseScreen
                screenId="home"
                onPlayItem={handlePlayItem}
                onNavigateToFolder={handleNavigateToFolder}
              />
            )}

            {activeLibrary && currentView === `library-${activeLibrary.id}` && (
              <BrowseScreen
                key={`screen-${activeLibrary.id}-${activeFolderNav?.libraryId === activeLibrary.id ? activeFolderNav.folderPath : 'default'}`}
                screenId={activeLibrary.id}
                onPlayItem={handlePlayItem}
                initialViewMode={activeFolderNav?.libraryId === activeLibrary.id ? 'folders' : undefined}
                initialFolder={activeFolderNav?.libraryId === activeLibrary.id ? activeFolderNav.folderPath : undefined}
                onNavigateToFolder={handleNavigateToFolder}
              />
            )}

            {currentView === 'playlists' && (
              <PlaylistsScreen
                currentUser={currentUser}
                activePlaylistId={activePlaylistId}
                onSelectPlaylist={setActivePlaylistId}
                onPlayItem={handlePlayItem}
                onPlayQueue={handlePlayQueue}
                onNavigateToFolder={handleNavigateToFolder}
              />
            )}

            {currentView === 'favorites' && (
              <FavoritesScreen
                key={`favorites-${currentUser.id}-${unlockedLibraryIds.join(',')}`}
                currentUser={currentUser}
                onPlayItem={handlePlayItem}
                onPlayQueue={handlePlayQueue}
                onNavigateToFolder={handleNavigateToFolder}
              />
            )}

            {currentView === 'studio' && (
              <LayoutStudio
                key={`studio-${currentUser.id}`}
                currentUser={currentUser}
                defaultScope="personal"
                onPlayItem={handlePlayItem}
              />
            )}

            {currentView === 'player' && activePlayingItemId !== null && (
              <CinemaPlayer
                itemId={activePlayingItemId}
                returnLabel={
                  previousView === 'playlists'
                    ? 'Back to Playlist'
                    : previousView === 'favorites'
                    ? 'Back to Favorites'
                    : previousView === 'studio'
                    ? 'Back to Studio'
                    : 'Back to Browse'
                }
                queue={playerQueue ?? undefined}
                currentIndex={playerQueue ? playerQueueIndex : undefined}
                onSelectQueueIndex={(idx) => {
                  if (playerQueue && playerQueue[idx]) {
                    setPlayerQueueIndex(idx);
                    setActivePlayingItemId(playerQueue[idx].card.id);
                  }
                }}
                onClose={() => {
                  setActivePlayingItemId(null);
                  setPlayerQueue(null);
                  setPlayerQueueIndex(0);
                  setCurrentView(previousView);
                }}
              />
            )}

            {currentView === 'admin' && currentUser?.role === 'admin' && (
              <AdminDashboard
                currentUser={currentUser}
                onCurrentUserUpdated={handleCurrentUserUpdated}
                onPlayItem={handlePlayItem}
                onLibrariesChange={refreshLibraries}
                onRequiresRelogin={handleLogout}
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
              setSearchSelectedItemId(item.id);
            }}
          />
        )}

        {/* Item Details Modal launched from Global Search */}
        {currentUser && searchSelectedItemId !== null && (
          <ItemDetailsModal
            itemId={searchSelectedItemId}
            isOpen={true}
            currentUser={currentUser}
            onClose={() => setSearchSelectedItemId(null)}
            onPlayItem={(id) => {
              setSearchSelectedItemId(null);
              handlePlayItem(id);
            }}
            onNavigateToFolder={(libId, folderPath) => {
              setSearchSelectedItemId(null);
              handleNavigateToFolder(libId, folderPath);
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
                  handleUnlockSuccess(libraryToUnlock);
                }}
                onSuccess={() => {}}
                onCancel={() => {
                  setLibraryToUnlock(null);
                  setPendingFolderNav(null);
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
