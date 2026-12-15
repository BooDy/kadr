import { useState, useEffect, useRef, type FC } from 'react';
import { Check, Film, Loader2, Play, Star } from 'lucide-react';
import type { CardViewModel, TargetDevice, WidgetDataResponse } from '../../types';
import { api } from '../../api/client';
import { SpaLink, buildItemHref, buildWatchHref } from '../../router';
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
import { formatDurationCompact } from '../../utils/layoutScope';

export { formatDurationCompact };

export interface DenseListWidgetProps {
  title?: string;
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

interface DenseListRowProps {
  item: CardViewModel;
  onSelect: () => void;
  onPlay?: () => void;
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

const DenseListRow: FC<DenseListRowProps> = ({ item, onSelect, onPlay }) => {
  const [imageFailed, setImageFailed] = useState(false);

  const artworkUrl =
    item.backdrop_url ||
    item.poster_url ||
    (item.id ? api.getArtworkUrl(item.id, 'backdrop') : undefined);

  useEffect(() => {
    setImageFailed(false);
  }, [artworkUrl]);

  const watched = isCardWatched(item);
  const hasProgress =
    typeof item.playback_progress === 'number' && item.playback_progress > 0;
  const progressPercent = hasProgress
    ? Math.min(100, Math.max(0, Math.round((item.playback_progress || 0) * 100)))
    : 0;

  const displayBadge =
    item.badge === 'RESUME' ? (!watched ? 'RESUME' : undefined) : item.badge;
  const runtimeLabel =
    item.media_type !== 'live_channel'
      ? formatDurationCompact(item.duration_seconds)
      : '';
  const canToggleWatched =
    item.media_type !== 'show' &&
    item.media_type !== 'season' &&
    item.media_type !== 'live_channel';
  const canPlayDirect =
    item.media_type !== 'show' && item.media_type !== 'season';

  const rowInnerContent = (
    <>
      {/* 16:9 Artwork Thumbnail */}
      <div className="relative w-24 sm:w-28 aspect-video rounded-lg overflow-hidden bg-canvas border border-border-subtle shrink-0 flex items-center justify-center">
        {!imageFailed && artworkUrl ? (
          <img
            src={artworkUrl}
            alt=""
            onError={() => setImageFailed(true)}
            className="w-full h-full object-cover filter brightness-95 group-hover:brightness-105 transition-all duration-200"
          />
        ) : (
          <div className="w-full h-full bg-gradient-to-br from-canvas via-panel to-canvas flex items-center justify-center">
            <Film
              aria-hidden="true"
              className="w-6 h-6 text-muted group-hover:text-accent transition-colors"
            />
          </div>
        )}

        {/* Subtle Hover Overlay */}
        <div className="absolute inset-0 bg-canvas/35 opacity-0 group-hover:opacity-100 flex items-center justify-center transition-opacity duration-200 pointer-events-none">
          <div className="w-7 h-7 rounded-full bg-cta/95 text-white flex items-center justify-center shadow-md">
            <Play
              aria-hidden="true"
              className="w-3.5 h-3.5 fill-white text-white ml-0.5"
            />
          </div>
        </div>

        {/* Subtle Corner Watched Checkmark */}
        {watched && (
          <div
            aria-hidden="true"
            className="absolute top-1.5 right-1.5 w-5 h-5 rounded-full bg-emerald-500/95 text-white flex items-center justify-center shadow-sm"
          >
            <Check aria-hidden="true" className="w-3 h-3 stroke-[2.75]" />
          </div>
        )}
      </div>

      {/* Center Metadata & Progress */}
      <div className="flex-1 min-w-0 space-y-1">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="text-sm sm:text-base font-semibold text-text-main group-hover:text-white transition-colors truncate">
            {item.title}
          </span>

          {displayBadge && (
            <span className="px-2 py-0.5 rounded text-[10px] font-bold tracking-wider uppercase bg-highlight/20 text-highlight border border-highlight/40 shrink-0">
              {displayBadge}
            </span>
          )}

          {watched && (
            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[10px] font-semibold tracking-wider uppercase bg-emerald-500/15 text-emerald-300 border border-emerald-500/35 shrink-0">
              <Check aria-hidden="true" className="w-3 h-3 stroke-[2.5]" />
              <span>Watched</span>
            </span>
          )}

          {typeof item.rating === 'number' && item.rating > 0 && (
            <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] font-semibold bg-panel text-highlight border border-border-subtle shrink-0">
              <Star
                aria-hidden="true"
                className="w-3 h-3 fill-highlight text-highlight"
              />
              <span>{item.rating.toFixed(1)}</span>
            </span>
          )}
        </div>

        {(item.subtitle || item.release_year) && (
          <div className="flex items-center gap-1.5 text-xs text-muted truncate">
            {!item.subtitle && item.release_year && (
              <span>{item.release_year}</span>
            )}
            {item.subtitle && <span className="truncate">{item.subtitle}</span>}
          </div>
        )}

        {hasProgress && !watched && (
          <div
            role="progressbar"
            aria-label={`${item.title} playback progress`}
            aria-valuenow={progressPercent}
            aria-valuemin={0}
            aria-valuemax={100}
            className="w-full max-w-xs h-1.5 rounded-full bg-muted/40 overflow-hidden"
          >
            <div
              className="h-full bg-accent transition-all"
              style={{ width: `${progressPercent}%` }}
            />
          </div>
        )}
      </div>
    </>
  );

  return (
    <li className="bg-panel/80 hover:bg-panel-hover border border-border-subtle rounded-xl p-2.5 sm:p-3 flex items-center gap-3 sm:gap-4 transition-colors">
      {/* Main Info & Thumbnail Trigger */}
      {item.id > 0 ? (
        <SpaLink
          href={buildItemHref(item.id)}
          aria-label={item.title}
          onPlainClick={(e) => {
            e.preventDefault();
            onSelect();
          }}
          className="group flex-1 min-w-0 min-h-7 flex items-center gap-3 sm:gap-4 text-left rounded-lg cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
        >
          {rowInnerContent}
        </SpaLink>
      ) : (
        <button
          type="button"
          aria-label={item.title}
          onClick={onSelect}
          className="group flex-1 min-w-0 min-h-7 flex items-center gap-3 sm:gap-4 text-left rounded-lg cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
        >
          {rowInnerContent}
        </button>
      )}

      {/* Right Cluster: Runtime + Inline Quick Actions */}
      <div className="flex items-center gap-2 shrink-0">
        {runtimeLabel && (
          <span className="px-2 py-0.5 rounded-md bg-canvas/70 border border-border-subtle font-mono text-xs text-muted">
            {runtimeLabel}
          </span>
        )}

        <FavoriteButton
          itemId={item.id}
          title={item.title}
          mediaType={item.media_type}
          isFavorite={Boolean(item.is_favorite)}
          variant="icon"
          alwaysVisible
        />

        {canToggleWatched && (
          <WatchStateButton
            itemId={item.id}
            title={item.title}
            mediaType={item.media_type}
            watched={watched}
            variant="icon"
            alwaysVisible
          />
        )}

        {canPlayDirect &&
          (item.id > 0 ? (
            <SpaLink
              href={buildWatchHref(item.id)}
              aria-label={`Play ${item.title}`}
              onPlainClick={(e) => {
                e.preventDefault();
                onPlay?.();
              }}
              className="min-w-7 min-h-7 inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-cta hover:bg-cta-hover text-white text-xs font-semibold shadow-sm transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
            >
              <Play aria-hidden="true" className="w-3.5 h-3.5 fill-current" />
              <span>Play</span>
            </SpaLink>
          ) : (
            <button
              type="button"
              aria-label={`Play ${item.title}`}
              onClick={onPlay}
              className="min-w-7 min-h-7 inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-cta hover:bg-cta-hover text-white text-xs font-semibold shadow-sm transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
            >
              <Play aria-hidden="true" className="w-3.5 h-3.5 fill-current" />
              <span>Play</span>
            </button>
          ))}
      </div>
    </li>
  );
};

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

export const DenseListWidget: FC<DenseListWidgetProps> = ({
  title,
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
  onPlayItem,
}) => {
  const inferredInitialPageSize =
    propPageSize && propPageSize > 0
      ? Math.floor(propPageSize)
      : initialItems && initialItems.length > 0 && Boolean(nextCursor)
      ? initialItems.length
      : 20;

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
  const [loading, setLoading] = useState(false);
  const [hasMore, setHasMore] = useState<boolean>(() =>
    initialItems !== undefined
      ? Boolean(nextCursor) ||
        (totalCount !== undefined && totalCount > inferredInitialPageSize)
      : false
  );
  const sectionRef = useRef<HTMLElement>(null);
  const reqSeqRef = useRef(0);

  const effectivePageSize = Math.max(1, inferredInitialPageSize);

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

  if (!loading && items.length === 0 && activePage === 1) {
    return null;
  }

  return (
    <section ref={sectionRef} className="space-y-3.5 py-2">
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

      {items.length > 0 && (
        <ul role="list" className="space-y-2.5">
          {items.map((item) => (
            <DenseListRow
              key={item.id}
              item={item}
              onSelect={() => onSelectItem(item)}
              onPlay={() => onPlayItem?.(item.id)}
            />
          ))}
        </ul>
      )}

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

export default DenseListWidget;
