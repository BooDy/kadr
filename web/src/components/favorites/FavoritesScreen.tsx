import {
  useState,
  useEffect,
  useCallback,
  useRef,
  useId,
  type FC,
} from 'react';
import {
  Heart,
  Lock,
  Play,
  Shuffle,
  Film,
  Loader2,
  AlertCircle,
} from 'lucide-react';
import type {
  CardViewModel,
  FavoriteItemView,
  FavoritesFilterType,
  FavoritesSort,
  PlaylistItemView,
  User,
} from '../../types';
import { api, describeApiError } from '../../api/client';
import {
  SpaLink,
  buildFavoritesHref,
  buildItemHref,
  DEFAULT_FAVORITES_SORT,
  DEFAULT_FAVORITES_TYPE,
} from '../../router';
import { PaginationBar } from '../common/PaginationBar';
import { FavoriteButton } from './FavoriteButton';
import { WatchStateButton } from '../browse/WatchStateButton';
import { ItemDetailsModal } from '../browse/ItemDetailsModal';
import {
  applyWatchStateToCard,
  isCardWatched,
  onWatchStateChanged,
} from '../../utils/watchStateEvents';
import {
  applyFavoriteToCard,
  onFavoriteChanged,
} from '../../utils/favoriteEvents';

export interface FavoritesScreenProps {
  currentUser?: User | null;
  page?: number;
  initialItemType?: FavoritesFilterType;
  initialSort?: FavoritesSort;
  onQueryChange?: (
    next: {
      page: number;
      itemType: FavoritesFilterType;
      sort: FavoritesSort;
    },
    options?: { replace?: boolean }
  ) => void;
  onInspectItem?: (itemId: number) => void;
  onPlayItem: (itemId: number) => void;
  onPlayQueue: (items: PlaylistItemView[], startIndex?: number) => void;
  onNavigateToFolder?: (libraryId: string, folderPath: string) => void;
}

const TYPE_FILTER_PILLS: { value: FavoritesFilterType; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'movie', label: 'Movies' },
  { value: 'show', label: 'TV Shows' },
  { value: 'episode', label: 'Episodes' },
  { value: 'home_videos', label: 'Home Videos' },
  { value: 'live_channel', label: 'Live Channels' },
];

const PAGE_SIZE = 24;

const FAVORITES_SORT_OPTIONS: { value: FavoritesSort; label: string }[] = [
  { value: 'favorited_at:desc', label: 'Recently Favorited' },
  { value: 'favorited_at:asc', label: 'Oldest Favorited' },
  { value: 'title:asc', label: 'Title (A–Z)' },
  { value: 'release_year:desc', label: 'Release Year' },
  { value: 'rating:desc', label: 'Rating' },
  { value: 'duration_seconds:asc', label: 'Duration (Shortest)' },
];

function dedupeFavoriteItems(items: FavoriteItemView[]): FavoriteItemView[] {
  const seen = new Set<number>();
  const out: FavoriteItemView[] = [];
  for (const item of items) {
    if (!seen.has(item.card.id)) {
      seen.add(item.card.id);
      out.push(item);
    }
  }
  return out;
}

function isPlayableFavorite(item: FavoriteItemView): boolean {
  return item.card.media_type !== 'show' && item.card.media_type !== 'season';
}

function toPlaylistQueue(items: FavoriteItemView[]): PlaylistItemView[] {
  return items.map((item, idx) => ({
    position: idx,
    added_at: item.favorited_at,
    duration_seconds: item.duration_seconds,
    ...(item.resume_position_seconds !== undefined
      ? { resume_position_seconds: item.resume_position_seconds }
      : {}),
    card: item.card,
  }));
}

interface FavoritePosterCardProps {
  card: CardViewModel;
  onSelect: () => void;
}

const FavoritePosterCard: FC<FavoritePosterCardProps> = ({ card, onSelect }) => {
  const [imageFailed, setImageFailed] = useState(false);

  const posterUrl =
    card.poster_url || (card.id ? api.getArtworkUrl(card.id, 'poster') : undefined);

  useEffect(() => {
    setImageFailed(false);
  }, [posterUrl]);

  const watched = isCardWatched(card);
  const hasProgress =
    typeof card.playback_progress === 'number' && card.playback_progress > 0;
  const progressPercent = hasProgress
    ? Math.min(100, Math.max(0, Math.round((card.playback_progress || 0) * 100)))
    : 0;

  return (
    <div className="group relative flex flex-col cursor-pointer rounded-xl overflow-hidden border border-border-subtle bg-panel hover:bg-panel-hover transition-all duration-200 focus-within:ring-3 focus-within:ring-highlight p-2">
      {card.id > 0 ? (
        <SpaLink
          href={buildItemHref(card.id)}
          aria-label={card.title}
          onPlainClick={(e) => {
            e.preventDefault();
            onSelect();
          }}
          className="flex flex-col flex-1 min-w-0 focus:outline-none after:content-[''] after:absolute after:inset-0 after:z-10"
        >
          <div className="relative aspect-[2/3] w-full rounded-lg overflow-hidden bg-canvas">
            {!imageFailed && posterUrl ? (
              <img
                src={posterUrl}
                alt={card.title}
                onError={() => setImageFailed(true)}
                className="w-full h-full object-cover filter brightness-95 group-hover:brightness-105 transition-all duration-200"
              />
            ) : (
              <div className="w-full h-full bg-gradient-to-br from-canvas via-panel to-canvas flex flex-col items-center justify-center p-4 text-center">
                <Film
                  aria-hidden="true"
                  className="w-10 h-10 text-muted mb-2 group-hover:text-accent transition-colors"
                />
                <span className="text-xs font-semibold text-text-main line-clamp-3">
                  {card.title}
                </span>
              </div>
            )}

            <div className="absolute inset-0 bg-canvas/40 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity duration-200 pointer-events-none">
              <div className="w-11 h-11 rounded-full bg-cta text-white flex items-center justify-center shadow-lg shadow-cta/30 transform scale-90 group-hover:scale-100 transition-transform duration-200">
                <Play aria-hidden="true" className="w-5 h-5 fill-white text-white ml-0.5" />
              </div>
            </div>

            {card.badge && (
              <div className="absolute top-2 left-2 pointer-events-none">
                <span className="px-2 py-0.5 rounded text-[10px] font-bold tracking-wider uppercase bg-highlight/20 text-highlight border border-highlight/40 shadow-xs">
                  {card.badge}
                </span>
              </div>
            )}

            {hasProgress && !watched && (
              <div className="absolute bottom-0 inset-x-0 h-1.5 bg-muted pointer-events-none">
                <div
                  className="h-full bg-accent"
                  style={{ width: `${progressPercent}%` }}
                />
              </div>
            )}
          </div>

          <div className="mt-2.5 px-0.5 space-y-0.5 min-w-0">
            <h3 className="text-sm font-medium text-text-main truncate group-hover:text-white transition-colors">
              {card.title}
            </h3>
            <div className="flex items-center gap-1.5 text-xs text-muted truncate">
              {card.release_year && <span>{card.release_year}</span>}
              {card.release_year && card.subtitle && <span>•</span>}
              {card.subtitle && <span className="truncate">{card.subtitle}</span>}
            </div>
          </div>
        </SpaLink>
      ) : (
        <button
          type="button"
          aria-label={card.title}
          onClick={onSelect}
          className="flex flex-col flex-1 w-full text-left min-w-0 cursor-pointer focus:outline-none after:content-[''] after:absolute after:inset-0 after:z-10"
        >
          <div className="relative aspect-[2/3] w-full rounded-lg overflow-hidden bg-canvas">
            {!imageFailed && posterUrl ? (
              <img
                src={posterUrl}
                alt={card.title}
                onError={() => setImageFailed(true)}
                className="w-full h-full object-cover filter brightness-95 group-hover:brightness-105 transition-all duration-200"
              />
            ) : (
              <div className="w-full h-full bg-gradient-to-br from-canvas via-panel to-canvas flex flex-col items-center justify-center p-4 text-center">
                <Film
                  aria-hidden="true"
                  className="w-10 h-10 text-muted mb-2 group-hover:text-accent transition-colors"
                />
                <span className="text-xs font-semibold text-text-main line-clamp-3">
                  {card.title}
                </span>
              </div>
            )}
          </div>
          <div className="mt-2.5 px-0.5 space-y-0.5 min-w-0">
            <h3 className="text-sm font-medium text-text-main truncate group-hover:text-white transition-colors">
              {card.title}
            </h3>
          </div>
        </button>
      )}

      {/* Sibling Quick Toggles above stretched link via z-20 */}
      <div className="absolute top-4 right-4 z-20 flex items-center gap-1.5 pointer-events-auto">
        <FavoriteButton
          itemId={card.id}
          title={card.title}
          mediaType={card.media_type}
          isFavorite={card.is_favorite ?? true}
          variant="icon"
          alwaysVisible
        />
        {card.media_type !== 'show' &&
          card.media_type !== 'season' &&
          card.media_type !== 'live_channel' && (
            <WatchStateButton
              itemId={card.id}
              title={card.title}
              mediaType={card.media_type}
              watched={watched}
              variant="icon"
            />
          )}
      </div>
    </div>
  );
};

interface FavoritesState {
  items: FavoriteItemView[];
  totalCount: number;
  lockedCount: number;
}

export const FavoritesScreen: FC<FavoritesScreenProps> = ({
  currentUser,
  page: propPage,
  initialItemType,
  initialSort,
  onQueryChange,
  onInspectItem,
  onPlayItem,
  onPlayQueue,
  onNavigateToFolder,
}) => {
  const sortSelectId = useId();
  const [itemType, setItemType] = useState<FavoritesFilterType>(
    initialItemType ?? DEFAULT_FAVORITES_TYPE
  );
  const [sort, setSort] = useState<FavoritesSort>(
    initialSort ?? DEFAULT_FAVORITES_SORT
  );
  const [currentPage, setCurrentPage] = useState<number>(() =>
    Math.max(1, Math.floor(propPage || 1))
  );
  const [data, setData] = useState<FavoritesState>({
    items: [],
    totalCount: 0,
    lockedCount: 0,
  });
  const [loading, setLoading] = useState<boolean>(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedItemId, setSelectedItemId] = useState<number | null>(null);

  const requestIdRef = useRef(0);
  const mountedRef = useRef(true);
  const itemsRef = useRef<FavoriteItemView[]>([]);
  itemsRef.current = data.items;
  const totalCountRef = useRef<number>(0);
  totalCountRef.current = data.totalCount;
  const onQueryChangeRef = useRef(onQueryChange);
  onQueryChangeRef.current = onQueryChange;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (propPage !== undefined) {
      const normalized = Math.max(1, Math.floor(propPage || 1));
      setCurrentPage(normalized);
    }
  }, [propPage]);

  useEffect(() => {
    if (initialItemType !== undefined) {
      setItemType(initialItemType);
    }
  }, [initialItemType]);

  useEffect(() => {
    if (initialSort !== undefined) {
      setSort(initialSort);
    }
  }, [initialSort]);

  const loadFavorites = useCallback(
    async (opts?: { silent?: boolean }) => {
      if (typeof api.getFavorites !== 'function') {
        setLoading(false);
        return;
      }
      const reqId = ++requestIdRef.current;
      if (!opts?.silent) {
        setLoading(true);
      }
      setError(null);
      const targetPage = Math.max(1, Math.floor(currentPage || 1));
      const offset = (targetPage - 1) * PAGE_SIZE;

      try {
        const res = await api.getFavorites({
          ...(itemType !== 'all' ? { item_type: itemType } : {}),
          sort,
          limit: PAGE_SIZE,
          offset,
        });
        if (!mountedRef.current || reqId !== requestIdRef.current) return;

        const totalCount = res.total_count ?? 0;
        const maxPages = Math.max(1, Math.ceil(totalCount / PAGE_SIZE));
        if (targetPage > maxPages) {
          setCurrentPage(maxPages);
          onQueryChangeRef.current?.(
            {
              page: maxPages,
              itemType,
              sort,
            },
            { replace: true }
          );
          return;
        }

        const incoming = res.items || [];
        setData({
          items: dedupeFavoriteItems(incoming),
          totalCount,
          lockedCount: res.locked_item_count ?? 0,
        });
        setLoading(false);
      } catch (err) {
        if (!mountedRef.current || reqId !== requestIdRef.current) return;
        if (!opts?.silent) {
          setError(describeApiError(err));
        }
        setLoading(false);
      }
    },
    [itemType, sort, currentPage]
  );

  useEffect(() => {
    void loadFavorites();
  }, [loadFavorites]);

  useEffect(() => {
    return onFavoriteChanged(({ itemId, isFavorite }) => {
      if (!isFavorite) {
        const currentItems = itemsRef.current;
        const exists = currentItems.some((i) => i.card.id === itemId);
        if (!exists) return;

        const prevTotalCount = totalCountRef.current;
        const remainingLength = currentItems.length - 1;
        setData((prev) => {
          const nextTotal = Math.max(0, prev.totalCount - 1);
          const nextItems = prev.items.filter((i) => i.card.id !== itemId);
          return {
            ...prev,
            items: nextItems,
            totalCount: nextTotal,
          };
        });

        if (remainingLength === 0 && currentPage > 1) {
          const prevPage = currentPage - 1;
          setCurrentPage(prevPage);
          onQueryChangeRef.current?.(
            {
              page: prevPage,
              itemType,
              sort,
            },
            { replace: true }
          );
        } else if (prevTotalCount > currentPage * PAGE_SIZE) {
          void loadFavorites({ silent: true });
        }
        return;
      }

      if (!itemsRef.current.some((i) => i.card.id === itemId)) {
        void loadFavorites();
        return;
      }

      setData((prev) => ({
        ...prev,
        items: prev.items.map((i) =>
          i.card.id === itemId
            ? { ...i, card: applyFavoriteToCard(i.card, true) }
            : i
        ),
      }));
    });
  }, [loadFavorites, currentPage, itemType, sort]);

  useEffect(() => {
    return onWatchStateChanged(({ itemIds, watched }) => {
      setData((prev) => ({
        ...prev,
        items: prev.items.map((item) =>
          itemIds.has(item.card.id)
            ? {
                ...item,
                resume_position_seconds: undefined,
                card: applyWatchStateToCard(item.card, watched),
              }
            : item
        ),
      }));
    });
  }, []);

  const handleFilterChange = (nextType: FavoritesFilterType) => {
    if (nextType === itemType && currentPage === 1) return;
    setItemType(nextType);
    setCurrentPage(1);
    onQueryChange?.({
      page: 1,
      itemType: nextType,
      sort,
    });
  };

  const handleSortChange = (nextSort: FavoritesSort) => {
    if (nextSort === sort && currentPage === 1) return;
    setSort(nextSort);
    setCurrentPage(1);
    onQueryChange?.({
      page: 1,
      itemType,
      sort: nextSort,
    });
  };

  const handlePageChange = (nextPage: number) => {
    const safeNext = Math.max(1, Math.floor(nextPage));
    if (safeNext === currentPage) return;
    setCurrentPage(safeNext);
    onQueryChange?.({
      page: safeNext,
      itemType,
      sort,
    });
  };

  const handleCardSelect = (id: number) => {
    if (onInspectItem) {
      onInspectItem(id);
    } else {
      setSelectedItemId(id);
    }
  };

  const playableItems = data.items.filter(isPlayableFavorite);

  const handlePlayAll = () => {
    if (playableItems.length === 0) return;
    onPlayQueue(toPlaylistQueue(playableItems), 0);
  };

  const handleShuffle = () => {
    if (playableItems.length === 0) return;
    const shuffled = [...playableItems];
    for (let i = shuffled.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]];
    }
    onPlayQueue(toPlaylistQueue(shuffled), 0);
  };

  return (
    <div className="max-w-7xl mx-auto p-4 sm:p-6 lg:p-8 space-y-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex flex-wrap items-center gap-3">
          <Heart aria-hidden="true" className="w-7 h-7 text-cta fill-cta/20" />
          <h1 className="text-2xl sm:text-3xl font-semibold text-text-main">
            My Favorites
          </h1>
          <span
            data-testid="favorites-total-count"
            className="px-2.5 py-0.5 rounded-lg bg-panel border border-border-subtle text-xs font-mono font-semibold text-muted"
          >
            {data.totalCount}
          </span>
          {data.lockedCount > 0 && (
            <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-panel border border-highlight/40 text-xs font-medium text-highlight">
              <Lock aria-hidden="true" className="w-3.5 h-3.5 shrink-0" />
              <span>{data.lockedCount} in locked libraries</span>
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <button
            type="button"
            disabled={playableItems.length === 0}
            onClick={handlePlayAll}
            className="min-w-7 min-h-7 inline-flex items-center gap-2 px-5 py-2.5 rounded-xl bg-cta hover:bg-cta-hover text-text-main text-sm font-semibold transition-colors disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            <Play aria-hidden="true" className="w-4 h-4 fill-current" />
            <span>Play All</span>
          </button>

          <button
            type="button"
            disabled={playableItems.length === 0}
            onClick={handleShuffle}
            className="min-w-7 min-h-7 inline-flex items-center gap-2 px-4 py-2.5 rounded-xl bg-panel hover:bg-panel-hover border border-border-subtle text-text-main text-sm font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            <Shuffle aria-hidden="true" className="w-4 h-4 text-accent" />
            <span>Shuffle</span>
          </button>
        </div>
      </div>

      {/* Filter Pills & Sort Controls */}
      <div className="flex flex-wrap items-center justify-between gap-4 pb-2 border-b border-border-subtle">
        <div className="flex flex-wrap items-center gap-2">
          {TYPE_FILTER_PILLS.map((pill) => {
            const active = itemType === pill.value;
            return (
              <button
                key={pill.value}
                type="button"
                aria-pressed={active}
                onClick={() => handleFilterChange(pill.value)}
                className={`min-w-7 min-h-7 px-3.5 py-1.5 rounded-xl text-xs font-semibold transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                  active
                    ? 'bg-accent text-canvas shadow-xs'
                    : 'bg-panel hover:bg-panel-hover border border-border-subtle text-muted hover:text-text-main'
                }`}
              >
                {pill.label}
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-2.5">
          <label
            htmlFor={sortSelectId}
            className="text-xs font-semibold uppercase tracking-wider text-muted"
          >
            Sort
          </label>
          <select
            id={sortSelectId}
            value={sort}
            onChange={(e) => handleSortChange(e.target.value as FavoritesSort)}
            className="min-h-7 bg-panel border border-border-subtle rounded-xl px-3 py-1.5 text-xs font-medium text-text-main transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            {FAVORITES_SORT_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Content Area */}
      {loading ? (
        <div className="flex flex-col items-center justify-center py-20 text-muted space-y-3">
          <Loader2 aria-hidden="true" className="w-8 h-8 animate-spin text-accent" />
          <p className="text-xs font-mono uppercase tracking-wider">
            Loading favorites...
          </p>
        </div>
      ) : error ? (
        <div className="p-8 rounded-xl bg-panel border border-border-subtle flex flex-col items-center text-center space-y-3">
          <AlertCircle aria-hidden="true" className="w-8 h-8 text-highlight" />
          <p className="text-sm text-text-main">{error}</p>
          <button
            type="button"
            onClick={() => void loadFavorites()}
            className="min-w-7 min-h-7 px-4 py-2 rounded-xl bg-cta hover:bg-cta-hover text-text-main text-xs font-semibold cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            Retry
          </button>
        </div>
      ) : data.items.length === 0 ? (
        <div className="p-12 rounded-xl bg-panel border border-border-subtle flex flex-col items-center justify-center text-center space-y-3">
          <Heart aria-hidden="true" className="w-10 h-10 text-muted" />
          <h2 className="text-base font-medium text-text-main">
            {itemType === 'all' ? 'No favorites yet' : 'No matching favorites'}
          </h2>
          <p className="text-sm text-muted max-w-md">
            Click the heart icon on any movie, TV show, episode, home video, or live
            channel across your libraries to build your personal watchlist.
          </p>
        </div>
      ) : (
        <>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-4 sm:gap-6">
            {data.items.map((item) => (
              <FavoritePosterCard
                key={item.card.id}
                card={item.card}
                onSelect={() => handleCardSelect(item.card.id)}
              />
            ))}
          </div>

          <PaginationBar
            currentPage={currentPage}
            totalItems={data.totalCount}
            pageSize={PAGE_SIZE}
            loading={loading}
            onPageChange={handlePageChange}
            getPageHref={(targetPage) =>
              buildFavoritesHref({
                page: targetPage,
                itemType,
                sort,
              })
            }
          />
        </>
      )}

      {!onInspectItem && (
        <ItemDetailsModal
          itemId={selectedItemId}
          isOpen={selectedItemId !== null}
          currentUser={currentUser}
          onClose={() => setSelectedItemId(null)}
          onPlayItem={(id) => {
            setSelectedItemId(null);
            onPlayItem(id);
          }}
          onNavigateToFolder={
            onNavigateToFolder
              ? (libId, folderPath) => {
                  setSelectedItemId(null);
                  onNavigateToFolder(libId, folderPath);
                }
              : undefined
          }
        />
      )}
    </div>
  );
};

export default FavoritesScreen;
