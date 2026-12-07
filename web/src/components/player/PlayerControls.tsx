import { useState, useEffect, useRef, useCallback, type FC } from 'react';
import {
  ArrowLeft,
  Play,
  Pause,
  SkipBack,
  SkipForward,
  ListVideo,
  Film,
  Volume2,
  VolumeX,
  Headphones,
  Subtitles,
  Maximize,
  Minimize,
  Check,
  Search,
  Download,
  Loader2,
  RotateCcw,
} from 'lucide-react';
import { api } from '../../api/client';
import type {
  AudioStreamInfo,
  SubtitleTrack,
  SubtitleSearchResult,
  SubtitleProvider,
  OnlineSubtitleSearchResponse,
  PlaylistItemView,
} from '../../types';
import {
  formatAudioTrackLabel,
  formatChannelLayout,
} from '../../player/compatibility';
import {
  SUBTITLE_OFFSET_MAX_SECONDS,
  SUBTITLE_OFFSET_MIN_SECONDS,
  SUBTITLE_OFFSET_STEP_SECONDS,
  clampSubtitleOffset,
  formatSubtitleOffset,
} from '../../player/useHlsPlayback';
import type { UseStoryboardResult } from '../../player/useStoryboard';
import { SeekPreviewThumbnail } from './SeekPreviewThumbnail';

export type { SubtitleSearchResult };

export interface PlayerControlsProps {
  itemId?: number;
  title: string;
  subtitle?: string;
  releaseYear?: number;
  returnLabel?: string;
  queue?: PlaylistItemView[];
  currentIndex?: number;
  onSelectQueueIndex?: (index: number) => void;
  onPrevTrack?: () => void;
  onNextTrack?: () => void;
  onQueueMenuToggle?: (isOpen: boolean) => void;
  audioTracks?: AudioStreamInfo[];
  activeAudioTrackIndex?: number;
  onSelectAudioTrack?: (audioIndex: number) => void;
  onAudioMenuToggle?: (isOpen: boolean) => void;
  storyboard?: Pick<UseStoryboardResult, 'status' | 'manifest'>;
  isPlaying: boolean;
  currentTime: number;
  duration: number;
  volume: number;
  isMuted: boolean;
  isFullscreen: boolean;
  subtitles: SubtitleTrack[];
  activeSubtitleId: number | null;
  isVisible: boolean;
  onPlayPause: () => void;
  onSeek: (seconds: number) => void;
  onVolumeChange: (volume: number) => void;
  onToggleMute: () => void;
  onToggleFullscreen: () => void;
  onSelectSubtitle: (subtitleId: number | null) => void;
  onClose: () => void;
  onSearchSubtitles?: (
    language: string
  ) => Promise<SubtitleSearchResult[] | OnlineSubtitleSearchResponse>;
  onDownloadSubtitle?: (result: SubtitleSearchResult) => Promise<void>;
  recentlyDownloadedId?: number | null;
  onSubtitlesMenuToggle?: (isOpen: boolean) => void;
  subtitleOffsetSeconds?: number;
  onSubtitleOffsetChange?: (offsetSeconds: number) => void;
}

export function formatSubtitleProviderLabel(provider?: SubtitleProvider): string | null {
  if (provider === 'opensubtitles') return 'OpenSubtitles';
  if (provider === 'subdl') return 'SubDL';
  return null;
}

export function formatPlaybackTime(seconds: number): string {
  if (!isFinite(seconds) || seconds < 0) return '00:00';
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => n.toString().padStart(2, '0');

  if (h > 0) {
    return `${pad(h)}:${pad(m)}:${pad(s)}`;
  }
  return `${pad(m)}:${pad(s)}`;
}

export const PlayerControls: FC<PlayerControlsProps> = ({
  itemId,
  title,
  subtitle,
  releaseYear,
  returnLabel = 'Back to Browse',
  queue,
  currentIndex,
  onSelectQueueIndex,
  onPrevTrack,
  onNextTrack,
  onQueueMenuToggle,
  audioTracks,
  activeAudioTrackIndex,
  onSelectAudioTrack,
  onAudioMenuToggle,
  storyboard,
  isPlaying,
  currentTime,
  duration,
  volume,
  isMuted,
  isFullscreen,
  subtitles,
  activeSubtitleId,
  isVisible,
  onPlayPause,
  onSeek,
  onVolumeChange,
  onToggleMute,
  onToggleFullscreen,
  onSelectSubtitle,
  onClose,
  onSearchSubtitles,
  onDownloadSubtitle,
  recentlyDownloadedId,
  onSubtitlesMenuToggle,
  subtitleOffsetSeconds = 0,
  onSubtitleOffsetChange,
}) => {
  const [isAudioMenuOpen, setIsAudioMenuOpen] = useState(false);
  const [isSubtitlesMenuOpen, setIsSubtitlesMenuOpen] = useState(false);
  const [isQueueMenuOpen, setIsQueueMenuOpen] = useState(false);
  const [hoverPreview, setHoverPreview] = useState<{
    seconds: number;
    percent: number;
  } | null>(null);
  const [failedThumbIds, setFailedThumbIds] = useState<Record<number, boolean>>({});
  const [popoverView, setPopoverView] = useState<'list' | 'search'>('list');
  const [searchLang, setSearchLang] = useState('');
  const [searchResults, setSearchResults] = useState<SubtitleSearchResult[]>([]);
  const [providersConfigured, setProvidersConfigured] = useState(true);
  const [searchWarnings, setSearchWarnings] = useState<string[]>([]);
  const [isSearching, setIsSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);
  const [hasSearched, setHasSearched] = useState(false);

  const audioTriggerRef = useRef<HTMLButtonElement>(null);
  const audioMenuRef = useRef<HTMLDivElement>(null);
  const prevItemIdRef = useRef(itemId);
  const onAudioMenuToggleRef = useRef(onAudioMenuToggle);
  onAudioMenuToggleRef.current = onAudioMenuToggle;
  const onSubtitlesMenuToggleRef = useRef(onSubtitlesMenuToggle);
  onSubtitlesMenuToggleRef.current = onSubtitlesMenuToggle;

  const hasQueue = Boolean(queue && queue.length > 1 && currentIndex !== undefined);
  const hasAudioTracks = Boolean(audioTracks && audioTracks.length > 0);

  const subtitleMeta = [subtitle, releaseYear ? `${releaseYear}` : null]
    .filter(Boolean)
    .join(' • ');

  const progressPercent = duration > 0 ? Math.min(100, Math.max(0, (currentTime / duration) * 100)) : 0;
  const currentVolume = isMuted ? 0 : volume;
  const volumePercent = Math.min(100, Math.max(0, currentVolume * 100));

  useEffect(() => {
    const itemChanged = prevItemIdRef.current !== itemId;
    prevItemIdRef.current = itemId;

    if (itemChanged) {
      setHoverPreview(null);
      setSearchResults([]);
      setHasSearched(false);
      setSearchWarnings([]);
      setProvidersConfigured(true);
      setSearchError(null);
      setDownloadError(null);
      setPopoverView('list');
      if (isSubtitlesMenuOpen) {
        setIsSubtitlesMenuOpen(false);
        onSubtitlesMenuToggleRef.current?.(false);
      }
    }

    if ((itemChanged || !hasAudioTracks) && isAudioMenuOpen) {
      setIsAudioMenuOpen(false);
      onAudioMenuToggleRef.current?.(false);
    }
  }, [itemId, hasAudioTracks, isAudioMenuOpen, isSubtitlesMenuOpen]);

  const closeAudioMenuAndRestoreFocus = useCallback(() => {
    setIsAudioMenuOpen(false);
    onAudioMenuToggle?.(false);
    audioTriggerRef.current?.focus();
  }, [onAudioMenuToggle]);

  useEffect(() => {
    if (!isAudioMenuOpen || !hasAudioTracks) return;
    const handleCaptureEscape = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        closeAudioMenuAndRestoreFocus();
      }
    };
    window.addEventListener('keydown', handleCaptureEscape, true);
    return () => {
      window.removeEventListener('keydown', handleCaptureEscape, true);
    };
  }, [isAudioMenuOpen, hasAudioTracks, closeAudioMenuAndRestoreFocus]);

  const handleToggleQueueMenu = () => {
    const nextState = !isQueueMenuOpen;
    setIsQueueMenuOpen(nextState);
    if (nextState) {
      if (isAudioMenuOpen) {
        setIsAudioMenuOpen(false);
        onAudioMenuToggle?.(false);
      }
      if (isSubtitlesMenuOpen) {
        setIsSubtitlesMenuOpen(false);
        onSubtitlesMenuToggle?.(false);
      }
    }
    onQueueMenuToggle?.(nextState);
  };

  const handleToggleAudioMenu = () => {
    const nextState = !isAudioMenuOpen;
    setIsAudioMenuOpen(nextState);
    if (nextState) {
      if (isQueueMenuOpen) {
        setIsQueueMenuOpen(false);
        onQueueMenuToggle?.(false);
      }
      if (isSubtitlesMenuOpen) {
        setIsSubtitlesMenuOpen(false);
        onSubtitlesMenuToggle?.(false);
      }
    }
    onAudioMenuToggle?.(nextState);
  };

  const handleToggleSubtitlesMenu = () => {
    const nextState = !isSubtitlesMenuOpen;
    setIsSubtitlesMenuOpen(nextState);
    if (nextState) {
      if (isQueueMenuOpen) {
        setIsQueueMenuOpen(false);
        onQueueMenuToggle?.(false);
      }
      if (isAudioMenuOpen) {
        setIsAudioMenuOpen(false);
        onAudioMenuToggle?.(false);
      }
      setPopoverView('list');
      setSearchError(null);
      setDownloadError(null);
    }
    onSubtitlesMenuToggle?.(nextState);
  };

  const handleSelectAudioTrack = (audioIndex: number) => {
    onSelectAudioTrack?.(audioIndex);
    setIsAudioMenuOpen(false);
    onAudioMenuToggle?.(false);
  };

  const handleSelectSubtitle = (subtitleId: number | null) => {
    onSelectSubtitle(subtitleId);
    setIsSubtitlesMenuOpen(false);
    onSubtitlesMenuToggle?.(false);
  };

  const handleSeekPointerMove = (e: {
    currentTarget: HTMLDivElement;
    clientX: number;
  }) => {
    if (!Number.isFinite(duration) || duration <= 0) {
      setHoverPreview(null);
      return;
    }
    const rect = e.currentTarget.getBoundingClientRect();
    if (
      !Number.isFinite(rect.width) ||
      rect.width <= 0 ||
      !Number.isFinite(rect.left) ||
      !Number.isFinite(e.clientX)
    ) {
      setHoverPreview(null);
      return;
    }
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const seconds = ratio * duration;
    if (!Number.isFinite(seconds)) {
      setHoverPreview(null);
      return;
    }
    const percent = ratio * 100;
    setHoverPreview((prev) =>
      prev && prev.seconds === seconds && prev.percent === percent
        ? prev
        : { seconds, percent }
    );
  };

  const handleSearch = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    if (!onSearchSubtitles) return;
    setIsSearching(true);
    setSearchError(null);
    setDownloadError(null);
    try {
      const trimmedLang = searchLang.trim();
      const res = await onSearchSubtitles(trimmedLang);
      if (Array.isArray(res)) {
        setProvidersConfigured(true);
        setSearchResults(res);
        setSearchWarnings([]);
      } else {
        setProvidersConfigured(res?.configured ?? true);
        setSearchResults(res?.matches || []);
        setSearchWarnings(res?.warnings || []);
        if (!trimmedLang && res?.preferred_languages?.length) {
          setSearchLang(res.preferred_languages.join(', '));
        }
      }
      setHasSearched(true);
    } catch {
      setSearchError('Failed to search online subtitles.');
    } finally {
      setIsSearching(false);
    }
  };

  const handleDownload = async (match: SubtitleSearchResult) => {
    if (!onDownloadSubtitle) return;
    setDownloadingId(match.id);
    setDownloadError(null);
    try {
      await onDownloadSubtitle(match);
      setPopoverView('list');
    } catch {
      setDownloadError('Failed to download subtitle.');
    } finally {
      setDownloadingId(null);
    }
  };

  return (
    <div
      data-testid="player-controls"
      className={`absolute inset-0 z-30 flex flex-col justify-between pointer-events-none transition-opacity duration-300 ${
        isVisible ? 'opacity-100' : 'opacity-0'
      }`}
    >
      {/* Top Bar: Back to Browse and Title */}
      <div
        className={`w-full p-6 pb-12 bg-gradient-to-b from-canvas/90 via-canvas/40 to-transparent flex items-center justify-between gap-4 transition-all ${
          isVisible ? 'pointer-events-auto' : 'pointer-events-none'
        }`}
      >
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={onClose}
            aria-label={returnLabel}
            className="group flex items-center gap-2 px-3.5 py-2 rounded-xl bg-canvas/90 hover:bg-panel text-sm font-medium text-text-main hover:text-white border border-border-subtle backdrop-blur-md transition-all cursor-pointer shadow-lg focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            <ArrowLeft className="w-4 h-4 text-muted group-hover:text-accent transition-colors" />
            <span>{returnLabel}</span>
          </button>
          <div className="flex flex-col">
            <div className="flex items-center gap-2.5">
              <h1 className="text-base sm:text-lg font-bold text-text-main tracking-tight drop-shadow-md">
                {title}
              </h1>
              {hasQueue && (
                <span className="px-2 py-0.5 rounded-lg bg-panel/90 border border-border-subtle font-mono text-xs text-accent shadow-sm">
                  {currentIndex! + 1} / {queue!.length}
                </span>
              )}
            </div>
            {subtitleMeta && (
              <span className="text-xs text-muted drop-shadow-sm">
                {subtitleMeta}
              </span>
            )}
          </div>
        </div>
      </div>

      {/* Middle transparent area: no dimming or overlay */}
      <div className="flex-1 pointer-events-none" />

      {/* Bottom Bar: Timeline slider & player controls */}
      <div
        className={`w-full p-6 pt-12 bg-gradient-to-t from-canvas/95 via-canvas/50 to-transparent flex flex-col gap-3 transition-all ${
          isVisible ? 'pointer-events-auto' : 'pointer-events-none'
        }`}
      >
        {/* Seek Progress Slider & Timestamps */}
        <div className="flex items-center gap-3 w-full">
          <span className="font-mono text-xs text-text-main min-w-12 text-right select-none drop-shadow">
            {formatPlaybackTime(currentTime)}
          </span>
          <div
            onPointerMove={handleSeekPointerMove}
            onMouseMove={handleSeekPointerMove}
            onPointerLeave={() => setHoverPreview(null)}
            onMouseLeave={() => setHoverPreview(null)}
            className="relative flex-1 flex items-center group/seek focus-within:ring-3 focus-within:ring-highlight focus-within:ring-offset-2 focus-within:ring-offset-canvas rounded-full"
          >
            {hoverPreview && Number.isFinite(duration) && duration > 0 && (
              <SeekPreviewThumbnail
                itemId={itemId}
                seconds={hoverPreview.seconds}
                percent={hoverPreview.percent}
                status={storyboard?.status ?? 'unavailable'}
                manifest={storyboard?.manifest ?? null}
              />
            )}
            <div className="relative w-full bg-muted/40 h-1.5 group-hover/seek:h-2.5 hover:h-2.5 rounded-full transition-all cursor-pointer flex items-center">
              <div
                className="bg-accent rounded-full relative h-full flex items-center justify-end"
                style={{ width: `${progressPercent}%` }}
              >
                <div className="bg-highlight w-3.5 h-3.5 rounded-full shadow-md absolute right-0 translate-x-1/2" />
              </div>
            </div>
            <input
              type="range"
              aria-label="Seek"
              min={0}
              max={duration || 100}
              step={1}
              value={currentTime}
              onChange={(e) => onSeek(Number(e.target.value))}
              className="absolute inset-0 w-full h-full opacity-0 cursor-pointer focus:outline-none rounded-full"
            />
          </div>
          <span className="font-mono text-xs text-text-main min-w-12 select-none drop-shadow">
            {formatPlaybackTime(duration)}
          </span>
        </div>

        {/* Buttons Row */}
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-3">
            {/* Previous Track Button */}
            {hasQueue && (
              <button
                type="button"
                onClick={onPrevTrack}
                disabled={currentIndex === 0 && currentTime <= 5}
                aria-label="Previous track"
                className="p-2 rounded-lg text-muted hover:text-accent hover:bg-panel-hover/60 disabled:opacity-40 disabled:cursor-not-allowed transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              >
                <SkipBack className="w-5 h-5" />
              </button>
            )}

            {/* Play/Pause Button */}
            <button
              type="button"
              onClick={onPlayPause}
              aria-label={isPlaying ? 'Pause' : 'Play'}
              className="p-2.5 rounded-full bg-cta hover:bg-cta-hover text-white transition-all transform hover:scale-105 active:scale-95 cursor-pointer shadow-lg shadow-cta/30 focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
            >
              {isPlaying ? (
                <Pause className="w-5 h-5 fill-white" />
              ) : (
                <Play className="w-5 h-5 fill-white ml-0.5" />
              )}
            </button>

            {/* Next Track Button */}
            {hasQueue && (
              <button
                type="button"
                onClick={onNextTrack}
                disabled={currentIndex! >= queue!.length - 1}
                aria-label="Next track"
                className="p-2 rounded-lg text-muted hover:text-accent hover:bg-panel-hover/60 disabled:opacity-40 disabled:cursor-not-allowed transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              >
                <SkipForward className="w-5 h-5" />
              </button>
            )}

            {/* Volume Controls */}
            <div className="flex items-center gap-2 group/vol">
              <button
                onClick={onToggleMute}
                aria-label={isMuted ? 'Unmute' : 'Mute'}
                className="p-2 rounded-lg text-muted hover:text-accent hover:bg-panel-hover/60 transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              >
                {isMuted || volume === 0 ? (
                  <VolumeX className="w-5 h-5 text-accent" />
                ) : (
                  <Volume2 className="w-5 h-5" />
                )}
              </button>
              <div className="relative w-16 sm:w-24 flex items-center group/vol focus-within:ring-3 focus-within:ring-highlight focus-within:ring-offset-2 focus-within:ring-offset-canvas rounded-full">
                <div className="relative w-full bg-muted/40 h-1.5 group-hover/vol:h-2 rounded-full transition-all cursor-pointer flex items-center">
                  <div
                    className="bg-highlight rounded-full relative h-full flex items-center justify-end"
                    style={{ width: `${volumePercent}%` }}
                  >
                    <div className="bg-highlight w-3 h-3 rounded-full shadow-md absolute right-0 translate-x-1/2" />
                  </div>
                </div>
                <input
                  type="range"
                  aria-label="Volume"
                  min={0}
                  max={1}
                  step={0.05}
                  value={isMuted ? 0 : volume}
                  onChange={(e) => onVolumeChange(Number(e.target.value))}
                  className="absolute inset-0 w-full h-full opacity-0 cursor-pointer focus:outline-none rounded-full accent-highlight"
                />
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2 relative">
            {/* Playback Queue Popover Toggle */}
            {hasQueue && (
              <div className="relative">
                <button
                  type="button"
                  onClick={handleToggleQueueMenu}
                  aria-label="Playback Queue"
                  className={`p-2 rounded-lg border transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                    isQueueMenuOpen
                      ? 'text-accent bg-accent/15 border-accent/40'
                      : 'text-muted hover:text-accent hover:bg-panel-hover/60 border-transparent'
                  }`}
                >
                  <ListVideo className="w-5 h-5" />
                </button>

                {isQueueMenuOpen && (
                  <div className="absolute right-0 bottom-full mb-2 w-80 sm:w-96 max-w-[calc(100vw-3rem)] max-h-80 overflow-y-auto bg-panel/95 border border-border-subtle rounded-xl p-3 shadow-2xl text-text-main backdrop-blur-md z-50">
                    <div className="flex items-center justify-between px-1 py-1 text-xs font-semibold text-muted uppercase tracking-wider border-b border-border-subtle mb-2">
                      <span>Playback Queue</span>
                      <span className="font-mono text-[11px] text-accent">
                        {currentIndex! + 1} / {queue!.length}
                      </span>
                    </div>
                    <div className="space-y-1.5">
                      {queue!.map((item, idx) => {
                        const isCurrent = idx === currentIndex;
                        const thumbUrl =
                          item.card.poster_url ||
                          item.card.backdrop_url ||
                          api.getArtworkUrl(item.card.id, 'poster');
                        const showThumb = Boolean(thumbUrl) && !failedThumbIds[item.card.id];
                        return (
                          <button
                            key={`${item.card.id}-${idx}`}
                            type="button"
                            onClick={() => {
                              onSelectQueueIndex?.(idx);
                              setIsQueueMenuOpen(false);
                              onQueueMenuToggle?.(false);
                            }}
                            className={`w-full flex items-center gap-3 p-2 rounded-xl border text-left transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                              isCurrent
                                ? 'bg-accent/20 border-accent text-text-main'
                                : 'bg-canvas/40 border-transparent hover:bg-panel-hover text-text-main'
                            }`}
                          >
                            <span className="w-5 text-center font-mono text-xs text-muted shrink-0">
                              {idx + 1}
                            </span>
                            <div className="w-8 h-11 rounded-md bg-canvas border border-border-subtle overflow-hidden flex items-center justify-center shrink-0">
                              {showThumb ? (
                                <img
                                  src={thumbUrl}
                                  alt=""
                                  onError={() =>
                                    setFailedThumbIds((prev) => ({
                                      ...prev,
                                      [item.card.id]: true,
                                    }))
                                  }
                                  className="w-full h-full object-cover"
                                />
                              ) : (
                                <Film className="w-3.5 h-3.5 text-muted" />
                              )}
                            </div>
                            <div className="flex-1 min-w-0">
                              <div
                                className={`text-xs font-semibold truncate ${
                                  isCurrent ? 'text-accent' : 'text-text-main'
                                }`}
                              >
                                {item.card.title}
                              </div>
                              {item.card.subtitle && (
                                <div className="text-[11px] text-muted truncate">
                                  {item.card.subtitle}
                                </div>
                              )}
                            </div>
                            {item.duration_seconds !== undefined && item.duration_seconds > 0 && (
                              <span className="font-mono text-[11px] text-muted shrink-0">
                                {formatPlaybackTime(item.duration_seconds)}
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* Audio Tracks Popover Toggle */}
            {hasAudioTracks && (
              <div className="relative">
                <button
                  ref={audioTriggerRef}
                  type="button"
                  onClick={handleToggleAudioMenu}
                  onKeyDown={(e) => {
                    if (e.key === 'Escape' && isAudioMenuOpen) {
                      e.preventDefault();
                      e.stopPropagation();
                      closeAudioMenuAndRestoreFocus();
                    } else if (e.key === 'ArrowDown' && isAudioMenuOpen) {
                      e.preventDefault();
                      e.stopPropagation();
                      const firstRadio =
                        audioMenuRef.current?.querySelector<HTMLButtonElement>(
                          '[role="menuitemradio"]:not(:disabled)'
                        );
                      firstRadio?.focus();
                    }
                  }}
                  aria-label="Audio Tracks"
                  aria-haspopup="menu"
                  aria-expanded={isAudioMenuOpen}
                  className={`p-2 rounded-lg border transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                    isAudioMenuOpen ||
                    (activeAudioTrackIndex !== undefined && activeAudioTrackIndex > 0)
                      ? 'text-accent bg-accent/15 border-accent/40'
                      : 'text-muted hover:text-accent hover:bg-panel-hover/60 border-transparent'
                  }`}
                >
                  <Headphones className="w-5 h-5" aria-hidden="true" />
                </button>

                {isAudioMenuOpen && (
                  <div
                    ref={audioMenuRef}
                    role="menu"
                    aria-label="Audio Tracks"
                    onKeyDown={(e) => {
                      if (e.key === 'Escape') {
                        e.preventDefault();
                        e.stopPropagation();
                        closeAudioMenuAndRestoreFocus();
                        return;
                      }
                      if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) {
                        const items = Array.from(
                          e.currentTarget.querySelectorAll<HTMLButtonElement>(
                            '[role="menuitemradio"]:not(:disabled)'
                          )
                        );
                        if (items.length === 0) return;
                        e.preventDefault();
                        e.stopPropagation();
                        const currentIdx = items.indexOf(
                          document.activeElement as HTMLButtonElement
                        );
                        let nextIdx = 0;
                        if (e.key === 'Home') {
                          nextIdx = 0;
                        } else if (e.key === 'End') {
                          nextIdx = items.length - 1;
                        } else if (e.key === 'ArrowDown') {
                          nextIdx = currentIdx < 0 ? 0 : (currentIdx + 1) % items.length;
                        } else if (e.key === 'ArrowUp') {
                          nextIdx =
                            currentIdx <= 0 ? items.length - 1 : currentIdx - 1;
                        }
                        items[nextIdx]?.focus();
                      }
                    }}
                    className="absolute right-0 bottom-full mb-2 w-80 sm:w-96 max-w-[calc(100vw-3rem)] bg-panel border border-border-subtle rounded-xl p-3 shadow-2xl text-text-main backdrop-blur-md z-50"
                  >
                    <div className="flex items-center justify-between px-1 py-1 text-xs font-semibold text-muted uppercase tracking-wider border-b border-border-subtle mb-2">
                      <span>Audio Tracks</span>
                    </div>
                    <div
                      role="group"
                      aria-label="Available audio tracks"
                      className="space-y-1 max-h-56 overflow-y-auto pr-0.5"
                    >
                      {audioTracks!.map((track) => {
                        const isSelected =
                          (activeAudioTrackIndex ?? 0) === track.audio_index;
                        const codecBadge = track.codec?.trim()
                          ? track.codec.trim().toUpperCase()
                          : null;
                        const channelBadge = formatChannelLayout(track.channels);
                        return (
                          <button
                            key={track.audio_index}
                            type="button"
                            role="menuitemradio"
                            aria-checked={isSelected}
                            onClick={() => handleSelectAudioTrack(track.audio_index)}
                            className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                              isSelected
                                ? 'bg-accent/20 text-accent font-semibold'
                                : 'text-text-main hover:bg-panel-hover hover:text-white'
                            }`}
                          >
                            <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                              <span className="truncate">
                                {formatAudioTrackLabel(track)}
                              </span>
                              {codecBadge && (
                                <span className="px-1.5 py-0.5 rounded text-[10px] font-mono bg-canvas/80 text-muted border border-border-subtle uppercase shrink-0">
                                  {codecBadge}
                                </span>
                              )}
                              {channelBadge && (
                                <span className="px-1.5 py-0.5 rounded text-[10px] font-mono bg-canvas/80 text-muted border border-border-subtle shrink-0">
                                  {channelBadge}
                                </span>
                              )}
                              {track.is_default && audioTracks!.length > 1 && (
                                <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-accent/15 text-accent border border-accent/30 shrink-0">
                                  Default
                                </span>
                              )}
                              {track.is_commentary && (
                                <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-highlight/20 text-highlight border border-highlight/30 shrink-0">
                                  Commentary
                                </span>
                              )}
                            </div>
                            {isSelected && (
                              <Check
                                className="w-4 h-4 text-accent shrink-0 ml-2"
                                aria-hidden="true"
                              />
                            )}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* Subtitles Popover Toggle */}
            <div className="relative">
              <button
                onClick={handleToggleSubtitlesMenu}
                aria-label="Subtitles"
                className={`p-2 rounded-lg border transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                  activeSubtitleId !== null
                    ? 'text-accent bg-accent/15 border-accent/40'
                    : 'text-muted hover:text-accent hover:bg-panel-hover/60 border-transparent'
                }`}
              >
                <Subtitles className="w-5 h-5" />
              </button>

              {/* Subtitles Multi-View Popover Menu */}
              {isSubtitlesMenuOpen && (
                <div className="absolute right-0 bottom-full mb-2 w-80 sm:w-96 max-w-[calc(100vw-3rem)] bg-panel border border-border-subtle rounded-xl p-3 shadow-2xl text-text-main backdrop-blur-md z-50">
                  {popoverView === 'list' ? (
                    /* Track List View */
                    <div>
                      <div className="flex items-center justify-between px-1 py-1 text-xs font-semibold text-muted uppercase tracking-wider border-b border-border-subtle mb-2">
                        <span>Subtitles</span>
                      </div>

                      {/* Downloaded Track Alert Prompt */}
                      {recentlyDownloadedId !== null && recentlyDownloadedId !== undefined && (
                        <div className="p-2.5 mb-2 rounded-xl bg-highlight/15 border border-highlight/40 text-highlight text-xs flex items-center gap-2">
                          <Check className="w-4 h-4 shrink-0 text-highlight" />
                          <span>Subtitle downloaded! Click below to display on screen.</span>
                        </div>
                      )}

                      {/* Off Option */}
                      <button
                        onClick={() => handleSelectSubtitle(null)}
                        className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                          activeSubtitleId === null
                            ? 'bg-accent/20 text-accent font-semibold'
                            : 'text-text-main hover:bg-panel-hover hover:text-white'
                        }`}
                      >
                        <span>Off</span>
                        {activeSubtitleId === null && <Check className="w-4 h-4 text-accent shrink-0" />}
                      </button>

                      {/* Track List */}
                      {subtitles.length > 0 && (
                        <div className="space-y-1 max-h-48 overflow-y-auto mt-1 pr-0.5">
                          {subtitles.map((track) => {
                            const isSelected = activeSubtitleId === track.id;
                            const isRecentlyDownloaded = track.id === recentlyDownloadedId;
                            const trackLabel = track.title || track.language;
                            return (
                              <button
                                key={track.id}
                                onClick={() => handleSelectSubtitle(track.id)}
                                className={`w-full flex items-center justify-between px-3 py-2 rounded-xl text-xs font-medium transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                                  isSelected
                                    ? 'bg-accent/20 text-accent font-semibold'
                                    : isRecentlyDownloaded
                                    ? 'bg-highlight/10 text-highlight border border-highlight/30'
                                    : 'text-text-main hover:bg-panel-hover hover:text-white'
                                }`}
                              >
                                <div className="flex items-center gap-2 truncate">
                                  <span className="truncate">{trackLabel}</span>
                                  <span className="px-1.5 py-0.5 rounded text-[10px] font-mono bg-canvas/80 text-muted border border-border-subtle uppercase">
                                    {track.format}
                                  </span>
                                  {track.source === 'downloaded' && (
                                    <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-highlight/20 text-highlight border border-highlight/30">
                                      Downloaded
                                    </span>
                                  )}
                                  {track.source === 'embedded' && (
                                    <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-accent/20 text-accent border border-accent/30">
                                      Embedded
                                    </span>
                                  )}
                                </div>
                                {isSelected && <Check className="w-4 h-4 text-accent shrink-0 ml-2" />}
                              </button>
                            );
                          })}
                        </div>
                      )}

                      {activeSubtitleId !== null && onSubtitleOffsetChange && (
                        <div
                          data-testid="subtitle-sync-section"
                          className="mt-2.5 pt-2.5 border-t border-border-subtle space-y-2 px-1"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[11px] font-semibold uppercase tracking-wider text-muted">
                              Sync Offset
                            </span>
                            <div className="flex items-center gap-1.5">
                              <span
                                data-testid="subtitle-offset-value"
                                className={`px-1.5 py-0.5 rounded text-[11px] font-mono border ${
                                  clampSubtitleOffset(subtitleOffsetSeconds) !== 0
                                    ? 'bg-accent/15 text-accent border-accent/30 font-semibold'
                                    : 'bg-canvas/80 text-muted border-border-subtle'
                                }`}
                              >
                                {formatSubtitleOffset(subtitleOffsetSeconds)}
                              </span>
                              {clampSubtitleOffset(subtitleOffsetSeconds) !== 0 && (
                                <button
                                  type="button"
                                  aria-label="Reset subtitle offset"
                                  onClick={() => onSubtitleOffsetChange(0)}
                                  className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] font-medium text-muted hover:text-white hover:bg-panel-hover transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                                >
                                  <RotateCcw className="w-3 h-3" aria-hidden="true" />
                                  <span>Reset</span>
                                </button>
                              )}
                            </div>
                          </div>

                          <div className="flex items-center gap-2">
                            <button
                              type="button"
                              aria-label="Advance subtitles 50ms"
                              disabled={clampSubtitleOffset(subtitleOffsetSeconds) <= SUBTITLE_OFFSET_MIN_SECONDS}
                              onClick={() =>
                                onSubtitleOffsetChange(
                                  clampSubtitleOffset(subtitleOffsetSeconds - SUBTITLE_OFFSET_STEP_SECONDS)
                                )
                              }
                              className="px-2 py-1 rounded-lg bg-canvas/90 hover:bg-panel-hover disabled:opacity-40 disabled:cursor-not-allowed border border-border-subtle font-mono text-[11px] text-text-main transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                            >
                              -50ms
                            </button>
                            <input
                              type="range"
                              aria-label="Subtitle sync offset"
                              min={SUBTITLE_OFFSET_MIN_SECONDS}
                              max={SUBTITLE_OFFSET_MAX_SECONDS}
                              step={SUBTITLE_OFFSET_STEP_SECONDS}
                              value={clampSubtitleOffset(subtitleOffsetSeconds)}
                              onChange={(e) =>
                                onSubtitleOffsetChange(clampSubtitleOffset(Number(e.target.value)))
                              }
                              onKeyDown={(e) => {
                                if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
                                  e.stopPropagation();
                                }
                              }}
                              className="flex-1 accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none rounded"
                            />
                            <button
                              type="button"
                              aria-label="Delay subtitles 50ms"
                              disabled={clampSubtitleOffset(subtitleOffsetSeconds) >= SUBTITLE_OFFSET_MAX_SECONDS}
                              onClick={() =>
                                onSubtitleOffsetChange(
                                  clampSubtitleOffset(subtitleOffsetSeconds + SUBTITLE_OFFSET_STEP_SECONDS)
                                )
                              }
                              className="px-2 py-1 rounded-lg bg-canvas/90 hover:bg-panel-hover disabled:opacity-40 disabled:cursor-not-allowed border border-border-subtle font-mono text-[11px] text-text-main transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                            >
                              +50ms
                            </button>
                          </div>
                        </div>
                      )}

                      {/* Empty State when no subtitles */}
                      {subtitles.length === 0 && (
                        <div className="py-2.5 px-2 text-center space-y-2.5">
                          <p className="text-xs text-muted">
                            No subtitle tracks found on server
                          </p>
                          <button
                            onClick={() => {
                              setPopoverView('search');
                              setSearchError(null);
                              setDownloadError(null);
                            }}
                            className="w-full flex items-center justify-center gap-2 px-3 py-2 rounded-xl bg-cta hover:bg-cta-hover text-white text-xs font-semibold shadow-md transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                          >
                            <Search className="w-3.5 h-3.5" />
                            <span>Search Subtitles Online</span>
                          </button>
                        </div>
                      )}

                      {/* Bottom Search Online Button when subtitles are present */}
                      {subtitles.length > 0 && (
                        <button
                          onClick={() => {
                            setPopoverView('search');
                            setSearchError(null);
                            setDownloadError(null);
                          }}
                          className="w-full flex items-center justify-center gap-2 mt-2 pt-2.5 border-t border-border-subtle text-xs font-semibold text-accent hover:text-white hover:bg-panel-hover px-3 py-2 rounded-xl transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                        >
                          <Search className="w-3.5 h-3.5" />
                          <span>+ Search & Download Online</span>
                        </button>
                      )}
                    </div>
                  ) : (
                    /* Search Drawer View */
                    <div>
                      {/* Back Button */}
                      <div className="flex items-center gap-2 pb-2 mb-2.5 border-b border-border-subtle">
                        <button
                          onClick={() => {
                            setPopoverView('list');
                            setSearchError(null);
                            setDownloadError(null);
                          }}
                          aria-label="Back to Subtitles"
                          className="flex items-center gap-1.5 text-xs font-medium text-muted hover:text-accent transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none px-2 py-1 rounded-lg"
                        >
                          <ArrowLeft className="w-3.5 h-3.5" />
                          <span>Back to Subtitles</span>
                        </button>
                      </div>

                      {/* Language Search Form */}
                      <form onSubmit={handleSearch} className="flex items-center gap-2 mb-2.5">
                        <input
                          type="text"
                          placeholder="Languages (e.g. en, ar — blank uses server default)..."
                          value={searchLang}
                          onChange={(e) => setSearchLang(e.target.value)}
                          className="flex-1 px-3 py-1.5 rounded-xl bg-canvas/60 border border-border-subtle text-text-main placeholder-muted text-xs focus:outline-none focus:border-accent focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                        />
                        <button
                          type="submit"
                          disabled={isSearching}
                          className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl bg-cta hover:bg-cta-hover text-white font-semibold text-xs transition-colors disabled:opacity-50 cursor-pointer shadow-md focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none shrink-0"
                        >
                          {isSearching ? (
                            <>
                              <Loader2 className="w-3.5 h-3.5 animate-spin" />
                              <span>Searching...</span>
                            </>
                          ) : (
                            <>
                              <Search className="w-3.5 h-3.5" />
                              <span>Search</span>
                            </>
                          )}
                        </button>
                      </form>

                      {/* Error Messages */}
                      {searchError && (
                        <div className="p-2.5 mb-2 rounded-xl bg-cta/15 border border-cta/40 text-cta text-xs">
                          {searchError}
                        </div>
                      )}
                      {downloadError && (
                        <div className="p-2.5 mb-2 rounded-xl bg-cta/15 border border-cta/40 text-cta text-xs">
                          {downloadError}
                        </div>
                      )}
                      {searchWarnings.length > 0 && (
                        <div className="p-2.5 mb-2 rounded-xl bg-amber-950/80 border border-amber-500/40 text-amber-300 text-[11px] space-y-0.5">
                          {searchWarnings.map((w, idx) => (
                            <div key={idx}>{w}</div>
                          ))}
                        </div>
                      )}

                      {/* Search Results */}
                      {searchResults.length > 0 && (
                        <div className="space-y-1.5">
                          <div className="text-[11px] font-semibold text-muted px-1">
                            Found {searchResults.length} online match{searchResults.length === 1 ? '' : 'es'}:
                          </div>
                          <div className="space-y-1.5 max-h-56 overflow-y-auto pr-0.5">
                            {searchResults.map((match) => {
                              const providerLabel = formatSubtitleProviderLabel(match.provider);
                              return (
                                <div
                                  key={match.id}
                                  className="flex items-center justify-between p-2.5 rounded-xl bg-canvas/50 border border-border-subtle hover:bg-canvas transition-colors gap-2"
                                >
                                  <div className="space-y-1 flex-1 min-w-0 pr-1">
                                    <div className="text-xs font-semibold text-text-main font-mono truncate">
                                      {match.release_name || `${match.language} Subtitle`}
                                    </div>
                                    <div className="flex items-center gap-1.5 text-[10px] text-muted flex-wrap">
                                      <span className="uppercase font-semibold">{match.language}</span>
                                      <span>•</span>
                                      <span className="uppercase">{match.format}</span>
                                      {providerLabel && (
                                        <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-accent/15 text-accent border border-accent/30">
                                          {providerLabel}
                                        </span>
                                      )}
                                      {match.hearing_impaired && (
                                        <span className="px-1.5 py-0.5 rounded text-[10px] font-medium bg-highlight/20 text-highlight border border-highlight/30">
                                          SDH
                                        </span>
                                      )}
                                      {match.download_count !== undefined && (
                                        <>
                                          <span>•</span>
                                          <span>{match.download_count} dl</span>
                                        </>
                                      )}
                                      {match.rating != null && (
                                        <>
                                          <span>•</span>
                                          <span className="text-highlight">★ {match.rating}</span>
                                        </>
                                      )}
                                    </div>
                                  </div>
                                  <button
                                    onClick={() => handleDownload(match)}
                                    disabled={downloadingId !== null}
                                    className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-cta hover:bg-cta-hover text-white text-xs font-semibold shadow-md transition-colors disabled:opacity-50 cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none shrink-0"
                                  >
                                    {downloadingId === match.id ? (
                                      <>
                                        <Loader2 className="w-3.5 h-3.5 animate-spin" />
                                        <span>Downloading...</span>
                                      </>
                                    ) : (
                                      <>
                                        <Download className="w-3.5 h-3.5" />
                                        <span>Download</span>
                                      </>
                                    )}
                                  </button>
                                </div>
                              );
                            })}
                          </div>
                        </div>
                      )}

                      {/* Unconfigured Providers or Zero Results Notice */}
                      {hasSearched && searchResults.length === 0 && !searchError && (
                        <div className="py-4 text-center px-1">
                          {!providersConfigured ? (
                            <p className="text-xs text-amber-300 bg-amber-950/70 border border-amber-500/40 rounded-xl p-2.5">
                              No online subtitle providers are configured. Add an OpenSubtitles or
                              SubDL API key in Admin → Subtitles.
                            </p>
                          ) : (
                            <p className="text-xs text-muted">
                              No subtitles found for this language. Try another language code.
                            </p>
                          )}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>

            {/* Fullscreen Toggle */}
            <button
              onClick={onToggleFullscreen}
              aria-label={isFullscreen ? 'Exit Fullscreen' : 'Fullscreen'}
              className={`p-2 rounded-lg transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                isFullscreen
                  ? 'text-accent hover:bg-panel-hover/60'
                  : 'text-muted hover:text-accent hover:bg-panel-hover/60'
              }`}
            >
              {isFullscreen ? (
                <Minimize className="w-5 h-5" />
              ) : (
                <Maximize className="w-5 h-5" />
              )}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
