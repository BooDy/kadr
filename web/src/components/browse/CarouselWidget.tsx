import { useState, useEffect, useRef, type FC } from 'react';
import { ChevronLeft, ChevronRight, Film, Play } from 'lucide-react';
import type { CardViewModel, TargetDevice } from '../../types';
import { api } from '../../api/client';
import { SpaLink, buildItemHref } from '../../router';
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

export interface CarouselWidgetProps {
  title: string;
  items?: CardViewModel[];
  widgetId?: string;
  screenId?: string;
  targetDevice?: TargetDevice;
  onSelectItem: (item: CardViewModel) => void;
  onPlayItem?: (itemId: number) => void;
}

interface MediaCardProps {
  item: CardViewModel;
  onClick: () => void;
}

const MediaCard: FC<MediaCardProps> = ({ item, onClick }) => {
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
    <div className="group relative flex-shrink-0 w-36 sm:w-44 md:w-48 cursor-pointer rounded-xl overflow-hidden border border-border-subtle bg-panel hover:bg-panel-hover transition-all duration-200 focus-within:ring-3 focus-within:ring-highlight p-2 flex flex-col">
      {item.id > 0 ? (
        <SpaLink
          href={buildItemHref(item.id)}
          aria-label={item.title}
          onPlainClick={(e) => {
            e.preventDefault();
            onClick();
          }}
          className="flex flex-col flex-1 min-w-0 focus:outline-none after:content-[''] after:absolute after:inset-0 after:z-10"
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
              <div className="absolute top-2 left-2 pointer-events-none">
                <span className="px-2 py-0.5 rounded text-[10px] font-bold tracking-wider uppercase bg-highlight/20 text-highlight border border-highlight/40 shadow-xs">
                  {item.badge}
                </span>
              </div>
            )}

            {/* Resume Progress Bar */}
            {hasProgress && !watched && (
              <div className="absolute bottom-0 inset-x-0 h-1.5 bg-muted pointer-events-none">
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
        </SpaLink>
      ) : (
        <button
          type="button"
          aria-label={item.title}
          onClick={onClick}
          className="flex flex-col flex-1 w-full text-left min-w-0 cursor-pointer focus:outline-none after:content-[''] after:absolute after:inset-0 after:z-10"
        >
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
          </div>
          <div className="mt-2.5 px-0.5 space-y-0.5 min-w-0">
            <h3 className="text-sm font-medium text-text-main truncate group-hover:text-white transition-colors">
              {item.title}
            </h3>
          </div>
        </button>
      )}

      {/* Favorite & Watch State Toggles (sibling of <a>, elevated via z-20) */}
      <div className="absolute top-4 right-4 z-20 flex items-center gap-1.5 pointer-events-auto">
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
    </div>
  );
};

export const CarouselWidget: FC<CarouselWidgetProps> = ({
  title,
  items: initialItems,
  widgetId,
  screenId,
  targetDevice,
  onSelectItem,
}) => {
  const [items, setItems] = useState<CardViewModel[]>(initialItems || []);
  const [loading, setLoading] = useState(false);
  const railRef = useRef<HTMLDivElement>(null);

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
        20,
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

  const scroll = (direction: 'left' | 'right') => {
    if (!railRef.current) return;
    const scrollAmount = direction === 'left' ? -480 : 480;
    railRef.current.scrollBy({ left: scrollAmount, behavior: 'smooth' });
  };

  if (!loading && items.length === 0) {
    return null;
  }

  return (
    <section className="space-y-3.5 py-2">
      {/* Rail Header with Title, Count, and Scroll Controls */}
      <div className="flex items-center justify-between">
        <div className="flex items-baseline gap-2.5">
          <h2 className="text-xl font-bold tracking-tight text-text-main flex items-center gap-2">
            {title}
          </h2>
          {items.length > 0 && (
            <span className="text-xs font-medium text-muted">
              ({items.length})
            </span>
          )}
        </div>

        <div className="flex items-center gap-1.5">
          <button
            onClick={() => scroll('left')}
            aria-label={`Scroll ${title} left`}
            className="p-1.5 rounded-full bg-panel/90 hover:bg-panel text-text-main border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight"
          >
            <ChevronLeft className="w-5 h-5" />
          </button>
          <button
            onClick={() => scroll('right')}
            aria-label={`Scroll ${title} right`}
            className="p-1.5 rounded-full bg-panel/90 hover:bg-panel text-text-main border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight"
          >
            <ChevronRight className="w-5 h-5" />
          </button>
        </div>
      </div>

      {/* Horizontal Scroll Rail */}
      <div
        ref={railRef}
        className="flex items-start gap-4 overflow-x-auto scrollbar-none pb-2 scroll-smooth"
        style={{ scrollbarWidth: 'none', msOverflowStyle: 'none' }}
      >
        {items.map((item) => (
          <MediaCard
            key={item.id}
            item={item}
            onClick={() => onSelectItem(item)}
          />
        ))}
      </div>
    </section>
  );
};
export default CarouselWidget;
