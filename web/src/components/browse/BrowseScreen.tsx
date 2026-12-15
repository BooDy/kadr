import { useState, useEffect, useCallback, useRef, type FC } from 'react';
import { Loader2, AlertCircle, RotateCcw, Folder, LayoutGrid } from 'lucide-react';
import type { ScreenLayout, CardViewModel, WidgetNode, TargetDevice } from '../../types';
import {
  api,
  collectCardsNeedingEnrich,
  extractLockedLibraryId,
  subscribeToMetadataUpdates,
} from '../../api/client';
import { buildLibraryHref } from '../../router';
import { SpotlightWidget } from './SpotlightWidget';
import { CarouselWidget } from './CarouselWidget';
import { GridWidget } from './GridWidget';
import { DenseListWidget } from './DenseListWidget';
import { ItemDetailsModal } from './ItemDetailsModal';
import { FolderBrowser } from './FolderBrowser';
import { applyWatchStateToCard, onWatchStateChanged } from '../../utils/watchStateEvents';
import { applyFavoriteToCard, onFavoriteChanged } from '../../utils/favoriteEvents';
import { detectClientTargetDevice, formatLocalTimeHHMM } from '../../utils/layoutScope';

export interface BrowseScreenProps {
  screenId: string;
  onPlayItem: (itemId: number) => void;
  onInspectItem?: (itemId: number) => void;
  initialViewMode?: 'catalog' | 'folders';
  initialFolder?: string;
  page?: number; // 1-based
  onPageChange?: (page: number, options?: { replace?: boolean }) => void;
  getPageHref?: (page: number) => string;
  onViewModeChange?: (viewMode: 'catalog' | 'folders') => void;
  onFolderStateChange?: (
    folderPath: string,
    page: number,
    options?: { replace?: boolean }
  ) => void;
  getFolderPageHref?: (folderPath: string, page: number) => string;
  onNavigateToFolder?: (libraryId: string, folderPath: string) => void;
  onLibraryLocked?: (libraryId: string) => void;
}

// Wrapper to handle unhydrated spotlight hero widget
const HydratedSpotlight: FC<{
  widget: Extract<WidgetNode, { type: 'hero_banner' }>;
  screenId?: string;
  targetDevice?: TargetDevice;
  onPlay: (itemId: number) => void;
  onMoreInfo: (itemId: number) => void;
}> = ({ widget, screenId, targetDevice, onPlay, onMoreInfo }) => {
  const [item, setItem] = useState<CardViewModel | undefined>(widget.data);

  useEffect(() => {
    if (widget.data) {
      setItem(widget.data);
      return;
    }

    let isMounted = true;
    api
      .getWidgetData(
        widget.id,
        0,
        1,
        undefined,
        screenId,
        ...(targetDevice ? [targetDevice] : [])
      )
      .then((items) => {
        if (isMounted && items && items.length > 0) {
          setItem(items[0]);
        }
      })
      .catch(() => {});

    return () => {
      isMounted = false;
    };
  }, [widget.id, widget.data, screenId, targetDevice]);

  useEffect(() => {
    return onWatchStateChanged(({ itemIds, watched }) => {
      setItem((prev) =>
        prev && itemIds.has(prev.id) ? applyWatchStateToCard(prev, watched) : prev
      );
    });
  }, []);

  useEffect(() => {
    return onFavoriteChanged(({ itemId, isFavorite }) => {
      setItem((prev) =>
        prev && prev.id === itemId ? applyFavoriteToCard(prev, isFavorite) : prev
      );
    });
  }, []);

  if (!item) return null;

  return <SpotlightWidget item={item} onPlay={onPlay} onMoreInfo={onMoreInfo} />;
};

export const BrowseScreen: FC<BrowseScreenProps> = ({
  screenId,
  onPlayItem,
  onInspectItem,
  initialViewMode,
  initialFolder,
  page,
  onPageChange,
  getPageHref,
  onViewModeChange,
  onFolderStateChange,
  getFolderPageHref,
  onNavigateToFolder,
  onLibraryLocked,
}) => {
  const [layout, setLayout] = useState<ScreenLayout | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedItemId, setSelectedItemId] = useState<number | null>(null);
  const [viewMode, setViewMode] = useState<'catalog' | 'folders'>(
    initialViewMode ?? 'catalog'
  );
  const [folderPath, setFolderPath] = useState<string>(initialFolder ?? '');

  useEffect(() => {
    setViewMode(initialViewMode ?? 'catalog');
    setFolderPath(initialFolder ?? '');
  }, [screenId, initialViewMode, initialFolder]);

  const handleSelectItemId = (id: number) => {
    if (onInspectItem) {
      onInspectItem(id);
    } else {
      setSelectedItemId(id);
    }
  };

  const handleSwitchViewMode = (nextMode: 'catalog' | 'folders') => {
    if (nextMode === viewMode) return;
    setViewMode(nextMode);
    setFolderPath('');
    if (onViewModeChange) {
      onViewModeChange(nextMode);
    } else if (nextMode === 'folders') {
      onFolderStateChange?.('', 1);
    } else {
      onPageChange?.(1);
    }
  };

  const handleFolderNavigate = (targetLibId: string, targetFolder: string) => {
    if (targetLibId === screenId) {
      setViewMode('folders');
      setFolderPath(targetFolder);
      if (onFolderStateChange) {
        onFolderStateChange(targetFolder, 1);
      } else {
        onViewModeChange?.('folders');
      }
    } else {
      onNavigateToFolder?.(targetLibId, targetFolder);
    }
  };

  const refreshSeqRef = useRef(0);
  const isFetchingRef = useRef(false);
  const mountedRef = useRef(true);
  const onLibraryLockedRef = useRef(onLibraryLocked);
  onLibraryLockedRef.current = onLibraryLocked;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const fetchScreen = useCallback(async () => {
    const seq = ++refreshSeqRef.current;
    isFetchingRef.current = true;
    setLoading(true);
    setError(null);
    try {
      const data = await api.getScreen(screenId, false, {
        targetDevice: detectClientTargetDevice(),
        localTime: formatLocalTimeHHMM(),
      });
      if (mountedRef.current && seq === refreshSeqRef.current) {
        setLayout(data);
      }
    } catch (err: unknown) {
      if (mountedRef.current && seq === refreshSeqRef.current) {
        const lockedLibId = extractLockedLibraryId(err);
        if (lockedLibId) {
          onLibraryLockedRef.current?.(lockedLibId);
        }
        const msg = err instanceof Error ? err.message : 'Unknown error';
        setError(`Failed to load screen layout: ${msg}`);
      }
    } finally {
      if (seq === refreshSeqRef.current) {
        isFetchingRef.current = false;
        if (mountedRef.current) {
          setLoading(false);
        }
      }
    }
  }, [screenId]);

  useEffect(() => {
    fetchScreen();
  }, [fetchScreen]);

  useEffect(() => {
    if (!layout?.widgets) return;
    const cards: CardViewModel[] = [];
    for (const widget of layout.widgets) {
      if ('data' in widget && widget.data) {
        cards.push(widget.data);
      }
      if ('items' in widget && Array.isArray(widget.items)) {
        cards.push(...widget.items);
      }
      if ('details' in widget && widget.details?.card) {
        cards.push(widget.details.card);
      }
    }
    const ids = collectCardsNeedingEnrich(cards);
    if (ids.length > 0 && typeof api.autoEnrichBatch === 'function') {
      void Promise.resolve(api.autoEnrichBatch(ids)).catch(() => {});
    }
  }, [layout]);

  useEffect(() => {
    if (screenId !== 'home' && viewMode === 'folders') return;
    return subscribeToMetadataUpdates((updatedLibId) => {
      if (screenId !== 'home' && updatedLibId && updatedLibId !== screenId) {
        return;
      }
      if (typeof api.getScreen !== 'function' || isFetchingRef.current) {
        return;
      }
      const seq = ++refreshSeqRef.current;
      Promise.resolve(
        api.getScreen(screenId, false, {
          targetDevice: detectClientTargetDevice(),
          localTime: formatLocalTimeHHMM(),
        })
      )
        .then((data) => {
          if (mountedRef.current && seq === refreshSeqRef.current && data) {
            setLayout(data);
          }
        })
        .catch(() => {});
    });
  }, [screenId, viewMode]);

  useEffect(() => {
    if (screenId !== 'home') return;
    let isMounted = true;
    const refreshHome = () => {
      if (typeof api.getScreen !== 'function') return;
      if (isFetchingRef.current) {
        void fetchScreen();
        return;
      }
      const seq = ++refreshSeqRef.current;
      api
        .getScreen('home', false, {
          targetDevice: detectClientTargetDevice(),
          localTime: formatLocalTimeHHMM(),
        })
        .then((data) => {
          if (isMounted && seq === refreshSeqRef.current && data) {
            setLayout(data);
          }
        })
        .catch(() => {});
    };
    const unsubscribeWatch = onWatchStateChanged(refreshHome);
    const unsubscribeFavorite = onFavoriteChanged(refreshHome);
    return () => {
      isMounted = false;
      unsubscribeWatch();
      unsubscribeFavorite();
    };
  }, [screenId, fetchScreen]);

  const currentTargetDevice = detectClientTargetDevice();

  // On library catalog screens (screenId !== 'home'), wire the primary paginated
  // GridWidget or DenseListWidget directly to URL ?page=N when present.
  const primaryPaginatedWidgetId = (() => {
    if (screenId === 'home' || !layout?.widgets) return null;
    for (const widget of layout.widgets) {
      const displayType =
        (widget as { display_type?: string }).display_type || widget.type;
      if (
        displayType === 'grid' ||
        widget.type === 'grid' ||
        displayType === 'dense_list' ||
        widget.type === 'dense_list'
      ) {
        return widget.id;
      }
    }
    return null;
  })();

  const effectiveCatalogGetPageHref =
    screenId !== 'home'
      ? getPageHref ??
        ((targetPage: number) =>
          buildLibraryHref(screenId, {
            page: targetPage,
            viewMode: 'catalog',
          }))
      : undefined;

  const effectiveFolderGetPageHref =
    screenId !== 'home'
      ? getFolderPageHref ??
        ((targetFolder: string, targetPage: number) =>
          buildLibraryHref(screenId, {
            page: targetPage,
            viewMode: 'folders',
            folderPath: targetFolder,
          }))
      : undefined;

  return (
    <div className="min-h-screen bg-canvas text-text-main space-y-8 pb-12">
      {/* Top Header / View Mode Switcher for Library Screens */}
      {screenId !== 'home' && (
        <div className="flex items-center justify-end">
          <div
            role="group"
            aria-label="View mode"
            className="inline-flex items-center p-1 rounded-xl bg-panel border border-border-subtle shadow-xs"
          >
            <button
              type="button"
              onClick={() => handleSwitchViewMode('catalog')}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs transition-all cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                viewMode === 'catalog'
                  ? 'bg-accent text-canvas font-semibold shadow-xs'
                  : 'text-muted hover:text-text-main hover:bg-panel-hover'
              }`}
            >
              <LayoutGrid className="w-4 h-4" />
              <span>Catalog</span>
            </button>
            <button
              type="button"
              onClick={() => handleSwitchViewMode('folders')}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs transition-all cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                viewMode === 'folders'
                  ? 'bg-accent text-canvas font-semibold shadow-xs'
                  : 'text-muted hover:text-text-main hover:bg-panel-hover'
              }`}
            >
              <Folder className="w-4 h-4" />
              <span>Folders</span>
            </button>
          </div>
        </div>
      )}

      {/* Main View: Folders Browser or Declarative Catalog */}
      {screenId !== 'home' && viewMode === 'folders' ? (
        <FolderBrowser
          libraryId={screenId}
          initialPath={folderPath}
          page={page}
          onFolderStateChange={(nextFolder, nextPage, options) => {
            setFolderPath(nextFolder);
            if (options?.replace) {
              onFolderStateChange?.(nextFolder, nextPage, { replace: true });
            } else {
              onFolderStateChange?.(nextFolder, nextPage);
            }
          }}
          getPageHref={effectiveFolderGetPageHref}
          onInspectItem={onInspectItem}
          onPlayItem={onPlayItem}
          onNavigateToFolder={handleFolderNavigate}
          onLibraryLocked={onLibraryLocked}
        />
      ) : (
        <>
          {/* Loading State Skeleton */}
          {loading && (
            <div className="space-y-8 animate-pulse">
              <div className="w-full h-96 rounded-3xl bg-panel border border-border-subtle flex items-center justify-center">
                <Loader2 className="w-8 h-8 animate-spin text-cta" />
              </div>
              <div className="space-y-3">
                <div className="h-6 w-48 bg-panel border border-border-subtle rounded-md" />
                <div className="flex gap-4 overflow-hidden">
                  {[1, 2, 3, 4, 5].map((i) => (
                    <div
                      key={i}
                      className="w-48 aspect-[2/3] rounded-2xl bg-panel border border-border-subtle flex-shrink-0"
                    />
                  ))}
                </div>
              </div>
            </div>
          )}

          {/* Error State with Retry */}
          {!loading && error && (
            <div className="p-8 rounded-3xl bg-panel border border-border-subtle text-center space-y-4 max-w-lg mx-auto">
              <AlertCircle className="w-12 h-12 text-cta mx-auto" />
              <h3 className="text-lg font-bold text-text-main">Error Loading Content</h3>
              <p className="text-sm text-muted">{error}</p>
              <button
                onClick={() => fetchScreen()}
                className="inline-flex items-center gap-2 px-5 py-2.5 rounded-xl bg-cta hover:bg-cta-hover text-white text-sm font-semibold shadow-md transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight"
              >
                <RotateCcw className="w-4 h-4" />
                Retry
              </button>
            </div>
          )}

          {/* Hydrated Screen Widgets */}
          {!loading && !error && layout && (
            <div className="space-y-8">
              {layout.widgets.map((widget) => {
                const displayType =
                  (widget as { display_type?: string }).display_type || widget.type;

                if (displayType === 'spotlight' || widget.type === 'hero_banner') {
                  return (
                    <HydratedSpotlight
                      key={widget.id}
                      widget={widget as Extract<WidgetNode, { type: 'hero_banner' }>}
                      screenId={screenId}
                      targetDevice={currentTargetDevice}
                      onPlay={onPlayItem}
                      onMoreInfo={handleSelectItemId}
                    />
                  );
                }

                if (displayType === 'carousel' || widget.type === 'carousel') {
                  const carouselWidget = widget as Extract<
                    WidgetNode,
                    { type: 'carousel' }
                  >;
                  return (
                    <CarouselWidget
                      key={carouselWidget.id}
                      widgetId={carouselWidget.id}
                      screenId={screenId}
                      targetDevice={currentTargetDevice}
                      title={carouselWidget.title}
                      items={carouselWidget.items}
                      onSelectItem={(item) => handleSelectItemId(item.id)}
                      onPlayItem={onPlayItem}
                    />
                  );
                }

                if (displayType === 'grid' || widget.type === 'grid') {
                  const gridWidget = widget as Extract<WidgetNode, { type: 'grid' }>;
                  const isPrimaryCatalog =
                    gridWidget.id === primaryPaginatedWidgetId;
                  return (
                    <GridWidget
                      key={gridWidget.id}
                      widgetId={gridWidget.id}
                      screenId={screenId}
                      targetDevice={currentTargetDevice}
                      title={gridWidget.title}
                      columns={gridWidget.columns}
                      items={gridWidget.items}
                      totalCount={gridWidget.total_count}
                      nextCursor={gridWidget.next_cursor}
                      pageSize={gridWidget.binding?.limit || 24}
                      page={isPrimaryCatalog ? page : undefined}
                      onPageChange={isPrimaryCatalog ? onPageChange : undefined}
                      getPageHref={
                        isPrimaryCatalog ? effectiveCatalogGetPageHref : undefined
                      }
                      onSelectItem={(item) => handleSelectItemId(item.id)}
                      onPlayItem={onPlayItem}
                    />
                  );
                }

                if (displayType === 'dense_list' || widget.type === 'dense_list') {
                  const denseWidget = widget as Extract<
                    WidgetNode,
                    { type: 'dense_list' }
                  >;
                  const isPrimaryCatalog =
                    denseWidget.id === primaryPaginatedWidgetId;
                  return (
                    <DenseListWidget
                      key={denseWidget.id}
                      widgetId={denseWidget.id}
                      screenId={screenId}
                      targetDevice={currentTargetDevice}
                      title={denseWidget.title}
                      items={denseWidget.items}
                      totalCount={denseWidget.total_count}
                      nextCursor={denseWidget.next_cursor}
                      pageSize={denseWidget.binding?.limit || 20}
                      page={isPrimaryCatalog ? page : undefined}
                      onPageChange={isPrimaryCatalog ? onPageChange : undefined}
                      getPageHref={
                        isPrimaryCatalog ? effectiveCatalogGetPageHref : undefined
                      }
                      onSelectItem={(item) => handleSelectItemId(item.id)}
                      onPlayItem={onPlayItem}
                    />
                  );
                }

                return null;
              })}
            </div>
          )}
        </>
      )}

      {/* Item Details Inspection Modal (used when parent does not intercept via onInspectItem) */}
      {!onInspectItem && (
        <ItemDetailsModal
          itemId={selectedItemId}
          isOpen={selectedItemId !== null}
          onClose={() => setSelectedItemId(null)}
          onPlay={onPlayItem}
          onNavigateToFolder={handleFolderNavigate}
        />
      )}
    </div>
  );
};
export default BrowseScreen;
