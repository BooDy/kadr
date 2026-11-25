import { useState, useEffect, type FC } from 'react';
import { Film, Loader2, Play } from 'lucide-react';
import type { CardViewModel, TargetDevice } from '../../types';
import { api } from '../../api/client';
import { WatchStateButton } from './WatchStateButton';
import { FavoriteButton } from '../favorites/FavoriteButton';
import {
  applyWatchStateToCard,
  isCardWatched,
  onWatchStateChanged,
} from '../../utils/watchStateEvents';
import {
  applyFavoriteToCard,
  onFavoriteChanged,
} from '../../utils/favoriteEvents';

export interface GridWidgetProps {
  title?: string;
  columns?: number;
  items?: CardViewModel[];
  widgetId?: string;
  screenId?: string;
  targetDevice?: TargetDevice;
  totalCount?: number;
  nextCursor?: string;
  onSelectItem: (item: CardViewModel) => void;
  onPlayItem?: (itemId: number) => void;
}

interface GridCardProps {
  item: CardViewModel;
  onClick: () => void;
}

const GridCard: FC<GridCardProps> = ({ item, onClick }) => {
  const [imageFailed, setImageFailed] = useState(false);

  const posterUrl =
    item.poster_url || (item.id ? api.getArtworkUrl(item.id, 'poster') : undefined);

  useEffect(() => {
    setImageFailed(false);
  }, [posterUrl]);

  const watched = isCardWatched(item);
  const hasProgress =
    typeof item.playback_progress === 'number' && item.playback_progress > 0;
  const progressPercent = hasProgress
    ? Math.min(100, Math.max(0, Math.round((item.playback_progress || 0) * 100)))
    : 0;

  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onClick}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onClick();
        }
      }}
      className="group relative flex flex-col cursor-pointer rounded-xl overflow-hidden border border-border-subtle bg-panel hover:bg-panel-hover transition-all duration-200 focus-visible:ring-3 focus-visible:ring-highlight focus:outline-none p-2"
    >
      {/* Poster Container */}
      <div className="relative aspect-[2/3] w-full rounded-lg overflow-hidden bg-canvas">
        {!imageFailed && posterUrl ? (
          <img
            src={posterUrl}
            alt={item.title}
            onError={() => setImageFailed(true)}
            className="w-full h-full object-cover filter brightness-95 group-hover:brightness-105 transition-all duration-200"
          />
        ) : (
          <div className="w-full h-full bg-gradient-to-br from-canvas via-panel to-canvas flex flex-col items-center justify-center p-4 text-center">
            <Film className="w-10 h-10 text-muted mb-2 group-hover:text-accent transition-colors" />
            <span className="text-xs font-semibold text-text-main line-clamp-3">
              {item.title}
            </span>
          </div>
        )}

        {/* Hover Action Overlay: Lightens card & reveals #D43F15 Accent Red Play icon */}
        <div className="absolute inset-0 bg-canvas/40 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity duration-200 pointer-events-none">
          <div className="w-11 h-11 rounded-full bg-cta text-white flex items-center justify-center shadow-lg shadow-cta/30 transform scale-90 group-hover:scale-100 transition-transform duration-200">
            <Play className="w-5 h-5 fill-white text-white ml-0.5" />
          </div>
        </div>

        {/* Badge Overlay */}
        {item.badge && (
          <div className="absolute top-2 left-2">
            <span className="px-2 py-0.5 rounded text-[10px] font-bold tracking-wider uppercase bg-highlight/20 text-highlight border border-highlight/40 shadow-xs">
              {item.badge}
            </span>
          </div>
        )}

        {/* Favorite & Watch State Toggles */}
        <div className="absolute top-2 right-2 z-20 flex items-center gap-1.5">
          <FavoriteButton
            itemId={item.id}
            title={item.title}
            mediaType={item.media_type}
            isFavorite={Boolean(item.is_favorite)}
            variant="icon"
          />
          {item.media_type !== 'show' && item.media_type !== 'live_channel' && (
            <WatchStateButton
              itemId={item.id}
              title={item.title}
              mediaType={item.media_type}
              watched={watched}
              variant="icon"
            />
          )}
        </div>

        {/* Resume Progress Bar */}
        {hasProgress && !watched && (
          <div className="absolute bottom-0 inset-x-0 h-1.5 bg-muted">
            <div
              className="h-full bg-accent"
              style={{ width: `${progressPercent}%` }}
            />
          </div>
        )}
      </div>

      {/* Card Metadata */}
      <div className="mt-2.5 px-0.5 space-y-0.5 min-w-0">
        <h3 className="text-sm font-medium text-text-main truncate group-hover:text-white transition-colors">
          {item.title}
        </h3>
        <div className="flex items-center gap-1.5 text-xs text-muted truncate">
          {item.release_year && <span>{item.release_year}</span>}
          {item.release_year && item.subtitle && <span>•</span>}
          {item.subtitle && <span className="truncate">{item.subtitle}</span>}
        </div>
      </div>
    </div>
  );
};

export const GridWidget: FC<GridWidgetProps> = ({
  title,
  columns = 6,
  items: initialItems,
  widgetId,
  screenId,
  targetDevice,
  totalCount,
  onSelectItem,
}) => {
  const [items, setItems] = useState<CardViewModel[]>(initialItems || []);
  const [page, setPage] = useState(0);
  const [loading, setLoading] = useState(false);
  const [hasMore, setHasMore] = useState(true);

  useEffect(() => {
    if (initialItems) {
      const seen = new Set<number>();
      const deduped: CardViewModel[] = [];
      for (const item of initialItems) {
        if (!seen.has(item.id)) {
          seen.add(item.id);
          deduped.push(item);
        }
      }
      setItems(deduped);
      return;
    }

    if (!widgetId) return;

    let isMounted = true;
    setLoading(true);

    api
      .getWidgetData(
        widgetId,
        0,
        24,
        undefined,
        screenId,
        ...(targetDevice ? [targetDevice] : [])
      )
      .then((data) => {
        if (isMounted) {
          const seen = new Set<number>();
          const deduped = data.filter((item) => {
            if (seen.has(item.id)) return false;
            seen.add(item.id);
            return true;
          });
          setItems(deduped);
          if (deduped.length < 24) setHasMore(false);
          setLoading(false);
        }
      })
      .catch(() => {
        if (isMounted) setLoading(false);
      });

    return () => {
      isMounted = false;
    };
  }, [initialItems, widgetId, screenId, targetDevice]);

  useEffect(() => {
    return onWatchStateChanged(({ itemIds, watched }) => {
      setItems((prev) =>
        prev.map((it) =>
          itemIds.has(it.id) ? applyWatchStateToCard(it, watched) : it
        )
      );
    });
  }, []);

  useEffect(() => {
    return onFavoriteChanged(({ itemId, isFavorite }) => {
      setItems((prev) =>
        prev.map((it) =>
          it.id === itemId ? applyFavoriteToCard(it, isFavorite) : it
        )
      );
    });
  }, []);

  const loadMore = async () => {
    if (!widgetId || loading) return;
    const nextPage = page + 1;
    setLoading(true);
    try {
      const moreItems = await api.getWidgetData(
        widgetId,
        nextPage,
        24,
        undefined,
        screenId,
        ...(targetDevice ? [targetDevice] : [])
      );
      if (moreItems.length < 24) {
        setHasMore(false);
      }
      setItems((prev) => {
        const seenIds = new Set(prev.map((i) => i.id));
        const unique = moreItems.filter((i) => !seenIds.has(i.id));
        if (unique.length === 0) {
          setHasMore(false);
        }
        return [...prev, ...unique];
      });
      setPage(nextPage);
    } catch {
      setHasMore(false);
    } finally {
      setLoading(false);
    }
  };

  // Determine grid column styles
  const colClass =
    columns <= 3
      ? 'grid-cols-2 sm:grid-cols-3'
      : columns <= 4
      ? 'grid-cols-2 sm:grid-cols-3 md:grid-cols-4'
      : 'grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6';

  return (
    <section className="space-y-4 py-2">
      {title && (
        <div className="flex items-baseline gap-2.5">
          <h2 className="text-xl font-bold tracking-tight text-text-main">{title}</h2>
          {(totalCount !== undefined || items.length > 0) && (
            <span className="text-xs font-medium text-muted">
              ({totalCount !== undefined ? totalCount : items.length})
            </span>
          )}
        </div>
      )}

      {/* Media Grid */}
      <div className={`grid ${colClass} gap-4 sm:gap-6`}>
        {items.map((item) => (
          <GridCard
            key={item.id}
            item={item}
            onClick={() => onSelectItem(item)}
          />
        ))}
      </div>

      {/* Load More Button for paginated widgets */}
      {widgetId && hasMore && items.length >= 24 && (
        <div className="flex justify-center pt-6">
          <button
            onClick={loadMore}
            disabled={loading}
            className="flex items-center gap-2 px-6 py-2.5 rounded-xl bg-panel hover:bg-panel-hover text-sm font-semibold text-text-main border border-border-subtle transition-colors disabled:opacity-50 cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight"
          >
            {loading ? (
              <>
                <Loader2 className="w-4 h-4 animate-spin text-cta" />
                Loading...
              </>
            ) : (
              'Load More'
            )}
          </button>
        </div>
      )}
    </section>
  );
};
export default GridWidget;
