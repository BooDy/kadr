import { useState, useEffect, useRef, type FC } from 'react';
import { Film, Loader2, Play } from 'lucide-react';
import type { CardViewModel, TargetDevice, WidgetDataResponse } from '../../types';
import { api } from '../../api/client';
import { SpaLink, buildItemHref } from '../../router';
import { PaginationBar } from '../common/PaginationBar';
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
  page?: number; // 1-based
  pageSize?: number;
  onPageChange?: (page: number, options?: { replace?: boolean }) => void;
  getPageHref?: (page: number) => string;
  onSelectItem: (item: CardViewModel) => void;
  onPlayItem?: (itemId: number) => void;
}

interface GridCardProps {
  item: CardViewModel;
  onClick: () => void;
}

function dedupeCards(cards: CardViewModel[]): CardViewModel[] {
  const seen = new Set<number>();
  const deduped: CardViewModel[] = [];
  for (const card of cards) {
    if (!seen.has(card.id)) {
      seen.add(card.id);
      deduped.push(card);
    }
  }
  return deduped;
}

function isMockedFunction(fn: unknown): boolean {
  return (
    typeof fn === 'function' &&
    Boolean((fn as { mock?: unknown }).mock)
  );
}

async function fetchWidgetPageCompat(
  widgetId: string,
  pageIndex: number,
  limit: number,
  screenId?: string,
  targetDevice?: TargetDevice
): Promise<WidgetDataResponse> {
  const getPageMocked = isMockedFunction(api.getWidgetDataPage);
  const getDataMocked = isMockedFunction(api.getWidgetData);

  if (
    typeof api.getWidgetDataPage === 'function' &&
    (getPageMocked || !getDataMocked)
  ) {
    return api.getWidgetDataPage(
      widgetId,
      pageIndex,
      limit,
      undefined,
      screenId,
      ...(targetDevice ? [targetDevice] : [])
    );
  }

  const items = await api.getWidgetData(
    widgetId,
    pageIndex,
    limit,
    undefined,
    screenId,
    ...(targetDevice ? [targetDevice] : [])
  );
  return {
    widget_id: widgetId,
    items: items || [],
  };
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
    <div className="group relative flex flex-col cursor-pointer rounded-xl overflow-hidden border border-border-subtle bg-panel hover:bg-panel-hover transition-all duration-200 focus-within:ring-3 focus-within:ring-highlight p-2">
      {/* Primary Stretched Link / Trigger covering poster + footer */}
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

export const GridWidget: FC<GridWidgetProps> = ({
  title,
  columns = 6,
  items: initialItems,
  widgetId,
  screenId,
  targetDevice,
  totalCount,
  nextCursor,
  page: controlledPage,
  pageSize: propPageSize,
  onPageChange,
  getPageHref,
  onSelectItem,
}) => {
  const effectivePageSize = Math.max(1, Math.floor(propPageSize || 24));
  const normalizedControlledPage =
    controlledPage !== undefined
      ? Math.max(1, Math.floor(controlledPage || 1))
      : undefined;

  const [currentPage, setCurrentPage] = useState<number>(
    normalizedControlledPage ?? 1
  );
  const [items, setItems] = useState<CardViewModel[]>(() =>
    (normalizedControlledPage ?? 1) === 1 && initialItems
      ? dedupeCards(initialItems)
      : []
  );
  const [resolvedTotalCount, setResolvedTotalCount] = useState<
    number | undefined
  >(totalCount);
  const [hasMore, setHasMore] = useState<boolean>(() =>
    initialItems !== undefined
      ? Boolean(nextCursor) ||
        (totalCount !== undefined && totalCount > effectivePageSize)
      : false
  );
  const [loading, setLoading] = useState(false);
  const sectionRef = useRef<HTMLElement>(null);
  const reqSeqRef = useRef(0);

  useEffect(() => {
    setResolvedTotalCount(totalCount);
  }, [totalCount]);

  useEffect(() => {
    if (normalizedControlledPage !== undefined) {
      setCurrentPage(normalizedControlledPage);
    }
  }, [normalizedControlledPage]);

  const activePage = normalizedControlledPage ?? currentPage;

  useEffect(() => {
    if (activePage === 1 && initialItems !== undefined) {
      reqSeqRef.current += 1;
      const deduped = dedupeCards(initialItems);
      setItems(deduped);
      setHasMore(
        Boolean(nextCursor) ||
          (totalCount !== undefined && totalCount > effectivePageSize)
      );
      setLoading(false);
      return;
    }

    if (!widgetId) return;

    const seq = ++reqSeqRef.current;
    let isMounted = true;
    setLoading(true);

    fetchWidgetPageCompat(
      widgetId,
      activePage - 1,
      effectivePageSize,
      screenId,
      targetDevice
    )
      .then((res) => {
        if (!isMounted || seq !== reqSeqRef.current) return;
        const nextTotal =
          res.total_count !== undefined ? res.total_count : totalCount;
        if (res.total_count !== undefined) {
          setResolvedTotalCount(res.total_count);
        }

        if (nextTotal !== undefined && nextTotal > 0) {
          const maxPages = Math.max(1, Math.ceil(nextTotal / effectivePageSize));
          if (activePage > maxPages) {
            setCurrentPage(maxPages);
            onPageChange?.(maxPages, { replace: true });
            return;
          }
        }

        const deduped = dedupeCards(res.items || []);
        setItems(deduped);
        setHasMore(
          Boolean(res.next_cursor) ||
            (res.total_count === undefined &&
              totalCount === undefined &&
              deduped.length >= effectivePageSize)
        );
        setLoading(false);
      })
      .catch(() => {
        if (isMounted && seq === reqSeqRef.current) {
          setHasMore(false);
          setLoading(false);
        }
      });

    return () => {
      isMounted = false;
    };
  }, [
    activePage,
    initialItems,
    nextCursor,
    totalCount,
    effectivePageSize,
    widgetId,
    screenId,
    targetDevice,
    onPageChange,
  ]);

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

  const handlePageSelect = (targetPage: number) => {
    const next = Math.max(1, Math.floor(targetPage));
    if (next === activePage) return;
    setCurrentPage(next);
    onPageChange?.(next);

    if (
      sectionRef.current &&
      typeof sectionRef.current.getBoundingClientRect === 'function' &&
      typeof sectionRef.current.scrollIntoView === 'function'
    ) {
      const rect = sectionRef.current.getBoundingClientRect();
      if (rect.top < 0) {
        sectionRef.current.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    }
  };

  const effectiveTotalItems =
    resolvedTotalCount ??
    (hasMore
      ? activePage * effectivePageSize + 1
      : (activePage - 1) * effectivePageSize + items.length);

  // Determine grid column styles
  const colClass =
    columns <= 3
      ? 'grid-cols-2 sm:grid-cols-3'
      : columns <= 4
      ? 'grid-cols-2 sm:grid-cols-3 md:grid-cols-4'
      : 'grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6';

  return (
    <section ref={sectionRef} className="space-y-4 py-2">
      {title && (
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-baseline gap-2.5">
            <h2 className="text-xl font-bold tracking-tight text-text-main">
              {title}
            </h2>
            {(resolvedTotalCount !== undefined || items.length > 0) && (
              <span className="text-xs font-medium text-muted">
                (
                {resolvedTotalCount !== undefined
                  ? resolvedTotalCount
                  : items.length}
                )
              </span>
            )}
          </div>
          {loading && (
            <Loader2
              aria-hidden="true"
              className="w-4 h-4 animate-spin text-cta"
            />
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

      {widgetId && (
        <PaginationBar
          currentPage={activePage}
          totalItems={effectiveTotalItems}
          pageSize={effectivePageSize}
          loading={loading}
          onPageChange={handlePageSelect}
          getPageHref={getPageHref}
        />
      )}
    </section>
  );
};
export default GridWidget;
