export {
  type AppRoute,
  type FavoritesFilterType,
  type FavoritesSort,
  DEFAULT_FAVORITES_SORT,
  DEFAULT_FAVORITES_TYPE,
  VALID_FAVORITES_SORTS,
  VALID_FAVORITES_TYPES,
  parsePositiveInt,
  parsePageParam,
  parseAppRoute,
  formatAppRoute,
  buildItemHref,
  buildWatchHref,
  buildLibraryHref,
  buildFavoritesHref,
  buildPlaylistHref,
} from './routes';

export {
  type AppLocation,
  navigateToHref,
  navigateToRoute,
  canNavigateBackInTab,
  goBackInTab,
  goBackOrFallback,
  resetHistoryTrackingForTests,
  useAppLocation,
  useAppRoute,
} from './history';

export { SpaLink, isPlainLeftClick, type SpaLinkProps } from './SpaLink';
