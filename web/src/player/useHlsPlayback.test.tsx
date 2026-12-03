import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, act, waitFor } from '@testing-library/react';
import { useRef, type FC } from 'react';
import Hls from 'hls.js';
import {
  SUBTITLE_OFFSET_MAX_SECONDS,
  SUBTITLE_OFFSET_MIN_SECONDS,
  SUBTITLE_OFFSET_STEP_SECONDS,
  clampSubtitleOffset,
  extractHlsSessionId,
  formatSubtitleOffset,
  syncCueOffsets,
  useHlsPlayback,
  type UseHlsPlaybackParams,
  type UseHlsPlaybackResult,
  type WebPlaybackIssue,
} from './useHlsPlayback';
import { api, sanitizeDiagnosticText } from '../api/client';

const mockHlsInstances: Array<{
  loadedSrc: string | null;
  attachedMedia: HTMLMediaElement | null;
  destroyed: boolean;
  recoverMediaError: ReturnType<typeof vi.fn>;
  handlers: Record<string, Array<(...args: unknown[]) => void>>;
  trigger: (event: string, data: unknown) => void;
}> = [];

vi.mock('hls.js', () => {
  class MockHls {
    static isSupported = vi.fn(() => true);
    static Events = {
      MANIFEST_PARSED: 'hlsManifestParsed',
      FRAG_LOADING: 'hlsFragLoading',
      LEVEL_LOADED: 'hlsLevelLoaded',
      ERROR: 'hlsError',
    };
    static ErrorTypes = {
      NETWORK_ERROR: 'networkError',
      MEDIA_ERROR: 'mediaError',
    };

    loadedSrc: string | null = null;
    attachedMedia: HTMLMediaElement | null = null;
    destroyed = false;
    recoverMediaError = vi.fn();
    handlers: Record<string, Array<(...args: unknown[]) => void>> = {};

    constructor() {
      mockHlsInstances.push(this);
    }

    on(event: string, cb: (...args: unknown[]) => void) {
      this.handlers[event] = this.handlers[event] || [];
      this.handlers[event].push(cb);
    }

    loadSource(src: string) {
      this.loadedSrc = src;
    }

    attachMedia(media: HTMLMediaElement) {
      this.attachedMedia = media;
    }

    destroy() {
      this.destroyed = true;
    }

    trigger(event: string, data: unknown) {
      for (const cb of this.handlers[event] || []) {
        cb(event, data);
      }
    }
  }

  return { default: MockHls };
});

interface HarnessProps extends Omit<UseHlsPlaybackParams, 'videoRef'> {
  onResult?: (hls: UseHlsPlaybackResult) => void;
}

const Harness: FC<HarnessProps> = ({ onResult, ...props }) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const hls = useHlsPlayback({ ...props, videoRef });
  onResult?.(hls);
  return (
    <div>
      <video ref={videoRef} data-testid="video" />
      <span data-testid="mode">{hls.isUsingHls ? 'hls' : 'direct'}</span>
      <span data-testid="offset">{hls.timeOffset}</span>
      <span data-testid="track">{hls.activeAudioTrackIndex}</span>
      <button
        type="button"
        onClick={() => hls.switchAudioTrack(1, 45)}
        data-testid="switch-track"
      >
        Switch
      </button>
      <button
        type="button"
        onClick={() => hls.seekTo(300)}
        data-testid="seek-unbuffered"
      >
        Seek 300
      </button>
      <button
        type="button"
        onClick={() => hls.handleVideoError(18)}
        data-testid="trigger-error"
      >
        Error
      </button>
    </div>
  );
};

describe('useHlsPlayback', () => {
  beforeEach(() => {
    mockHlsInstances.length = 0;
    vi.restoreAllMocks();
    vi.mocked(Hls.isSupported).mockReturnValue(true);
    vi.spyOn(api, 'deleteHlsSession').mockResolvedValue(undefined);
    api.setToken('jwt-test');
  });

  it('extracts session UUIDs from rewritten segment URLs', () => {
    expect(
      extractHlsSessionId(
        '/api/v1/media/42/hls/sessions/e8b6238b-d72b-47e1-85b8-50fa973ff52c/segment_0000.ts?token=abc'
      )
    ).toBe('e8b6238b-d72b-47e1-85b8-50fa973ff52c');
    expect(extractHlsSessionId('/api/v1/stream/42')).toBeNull();
  });

  it('starts in Direct Play for MP4 H264/AAC, switches to HLS on audio track change, and cleans up session on unmount', async () => {
    const { unmount } = render(
      <Harness
        itemId={42}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mp4',
          video_codec: 'h264',
          audio_codec: 'aac',
        }}
        knownDurationSeconds={600}
      />
    );

    const video = screen.getByTestId('video') as HTMLVideoElement;
    expect(screen.getByTestId('mode').textContent).toBe('direct');
    expect(video.getAttribute('src')).toContain('/api/v1/stream/42');

    await act(async () => {
      screen.getByTestId('switch-track').click();
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('mode').textContent).toBe('hls');
    expect(screen.getByTestId('offset').textContent).toBe('45');
    expect(mockHlsInstances[0].loadedSrc).toContain('audio_track=1');
    expect(mockHlsInstances[0].loadedSrc).toContain('start_time=45');

    // Simulate segment load carrying session ID
    act(() => {
      mockHlsInstances[0].trigger('hlsFragLoading', {
        frag: {
          url: '/api/v1/media/42/hls/sessions/11111111-2222-3333-4444-555555555555/segment_0000.ts',
        },
      });
    });

    // Seek to unbuffered 300s restarts HLS and deletes previous session
    await act(async () => {
      screen.getByTestId('seek-unbuffered').click();
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(2);
    });
    expect(api.deleteHlsSession).toHaveBeenCalledWith(
      42,
      '11111111-2222-3333-4444-555555555555'
    );
    expect(mockHlsInstances[1].loadedSrc).toContain('start_time=300');

    act(() => {
      mockHlsInstances[1].trigger('hlsFragLoading', {
        frag: {
          url: '/api/v1/media/42/hls/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/segment_0000.ts',
        },
      });
    });

    unmount();
    expect(api.deleteHlsSession).toHaveBeenCalledWith(
      42,
      'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee'
    );
  });

  it('seeks in-place within buffered range during HLS without restarting session, and reloads on unbuffered seek to same start_time', async () => {
    let latestHls: UseHlsPlaybackResult | null = null;
    render(
      <Harness
        itemId={77}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mkv',
          video_codec: 'hevc',
          audio_codec: 'eac3',
        }}
        initialResumeSeconds={100}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('offset').textContent).toBe('100');
    expect(mockHlsInstances[0].loadedSrc).toContain('start_time=100');

    const video = screen.getByTestId('video') as HTMLVideoElement;
    Object.defineProperty(video, 'buffered', {
      configurable: true,
      get: () => ({
        length: 1,
        start: (i: number) => (i === 0 ? 0 : 0),
        end: (i: number) => (i === 0 ? 30 : 0),
      }),
    });

    // Seek to 120s -> relative 20s is inside [0, 30] buffered range
    act(() => {
      latestHls!.seekTo(120);
    });
    expect(video.currentTime).toBe(20);
    expect(mockHlsInstances).toHaveLength(1);
    expect(api.deleteHlsSession).not.toHaveBeenCalled();

    // Effective current time and fallback duration include timeOffset
    expect(latestHls!.getEffectiveCurrentTime()).toBe(120);
    expect(latestHls!.getEffectiveDuration(500)).toBe(600);

    // Clear buffered ranges and seek back to 100s (same as current hlsStartTime=100) -> forces nonce reload
    Object.defineProperty(video, 'buffered', {
      configurable: true,
      get: () => ({
        length: 0,
        start: () => 0,
        end: () => 0,
      }),
    });

    await act(async () => {
      latestHls!.seekTo(100);
    });
    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(2);
    });
  });

  it('falls back to native Safari HLS when Hls.isSupported() is false and cleans up extracted session', async () => {
    vi.mocked(Hls.isSupported).mockReturnValue(false);
    const playlistBody = [
      '#EXTM3U',
      '#EXTINF:4.000,',
      '/api/v1/media/88/hls/sessions/99999999-8888-7777-6666-555555555555/segment_0000.ts?token=jwt-test',
    ].join('\n');
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      text: async () => playlistBody,
    } as Response);

    const canPlaySpy = vi
      .spyOn(HTMLMediaElement.prototype, 'canPlayType')
      .mockImplementation((mime: string) =>
        mime === 'application/vnd.apple.mpegurl' ? 'maybe' : ''
      );

    const { unmount } = render(
      <Harness
        itemId={88}
        mediaType="movie"
        technical={{
          duration_seconds: 400,
          container: 'mkv',
          video_codec: 'hevc',
          audio_codec: 'dts',
        }}
      />
    );

    const video = screen.getByTestId('video') as HTMLVideoElement;
    await waitFor(() => {
      expect(video.getAttribute('src')).toContain('/api/v1/media/88/hls/master.m3u8');
    });
    expect(mockHlsInstances).toHaveLength(0);
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    unmount();
    expect(api.deleteHlsSession).toHaveBeenCalledWith(
      88,
      '99999999-8888-7777-6666-555555555555'
    );
    canPlaySpy.mockRestore();
  });

  it('automatically falls back from Direct Play to HLS on <video> error', async () => {
    render(
      <Harness
        itemId={55}
        mediaType="movie"
        technical={{ duration_seconds: 500 }}
        knownDurationSeconds={500}
      />
    );

    expect(screen.getByTestId('mode').textContent).toBe('direct');
    await act(async () => {
      screen.getByTestId('trigger-error').click();
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('mode').textContent).toBe('hls');
    expect(mockHlsInstances[0].loadedSrc).toContain('start_time=18');
  });

  it('shifts VTTCue startTime and endTime by -timeOffset idempotently', () => {
    const fakeCue = { startTime: 50, endTime: 54 };
    const fakeVideo = {
      textTracks: [{ cues: [fakeCue] }],
    } as unknown as HTMLVideoElement;

    syncCueOffsets(fakeVideo, 40);
    expect(fakeCue.startTime).toBe(10);
    expect(fakeCue.endTime).toBe(14);

    // Calling again with a new offset uses stored original timestamps!
    syncCueOffsets(fakeVideo, 20);
    expect(fakeCue.startTime).toBe(30);
    expect(fakeCue.endTime).toBe(34);

    // Returning to offset 0 restores original timestamps
    syncCueOffsets(fakeVideo, 0);
    expect(fakeCue.startTime).toBe(50);
    expect(fakeCue.endTime).toBe(54);

    // Enforces startTime <= endTime at every intermediate step for strict DOM VTTCue implementations
    let s = 50;
    let e = 54;
    const strictCue = {
      get startTime() {
        return s;
      },
      set startTime(val: number) {
        if (val > e) {
          throw new DOMException('startTime > endTime', 'IndexSizeError');
        }
        s = val;
      },
      get endTime() {
        return e;
      },
      set endTime(val: number) {
        if (val < s) {
          throw new DOMException('endTime < startTime', 'IndexSizeError');
        }
        e = val;
      },
    };
    const strictVideo = {
      textTracks: [{ cues: [strictCue] }],
    } as unknown as HTMLVideoElement;

    syncCueOffsets(strictVideo, 40);
    expect(strictCue.startTime).toBe(10);
    expect(strictCue.endTime).toBe(14);

    syncCueOffsets(strictVideo, 10);
    expect(strictCue.startTime).toBe(40);
    expect(strictCue.endTime).toBe(44);

    syncCueOffsets(strictVideo, 0);
    expect(strictCue.startTime).toBe(50);
    expect(strictCue.endTime).toBe(54);
  });

  it('switches back to Direct Play on track 0 for MP4 and resets cleanly when itemId changes', async () => {
    let latestHls: UseHlsPlaybackResult | null = null;
    const { rerender } = render(
      <Harness
        itemId={42}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mp4',
          video_codec: 'h264',
          audio_codec: 'aac',
        }}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    const video = screen.getByTestId('video') as HTMLVideoElement;
    await act(async () => {
      latestHls!.switchAudioTrack(1, 45);
    });
    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    act(() => {
      mockHlsInstances[0].trigger('hlsLevelLoaded', {
        details: {
          fragments: [
            {
              url: '/api/v1/media/42/hls/sessions/12345678-1234-1234-1234-1234567890ab/segment_0000.ts',
            },
          ],
        },
      });
    });

    // Switch back to track 0 at 90s -> returns to Direct Play and deletes HLS session
    await act(async () => {
      latestHls!.switchAudioTrack(0, 90);
    });
    expect(screen.getByTestId('mode').textContent).toBe('direct');
    expect(screen.getByTestId('offset').textContent).toBe('0');
    expect(video.getAttribute('src')).toContain('/api/v1/stream/42');
    expect(video.currentTime).toBe(90);
    expect(api.deleteHlsSession).toHaveBeenCalledWith(
      42,
      '12345678-1234-1234-1234-1234567890ab'
    );

    // Switch back to HLS on item 42, then transition to item 43
    await act(async () => {
      latestHls!.switchAudioTrack(1, 120);
    });
    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(2);
    });
    act(() => {
      mockHlsInstances[1].trigger('hlsFragLoading', {
        frag: {
          url: '/api/v1/media/42/hls/sessions/bbbbbbbb-cccc-dddd-eeee-ffffffffffff/segment_0000.ts',
        },
      });
    });

    rerender(
      <Harness
        itemId={43}
        mediaType="movie"
        technical={{
          duration_seconds: 300,
          container: 'mp4',
          video_codec: 'h264',
          audio_codec: 'aac',
        }}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    expect(screen.getByTestId('mode').textContent).toBe('direct');
    expect(screen.getByTestId('offset').textContent).toBe('0');
    expect(screen.getByTestId('track').textContent).toBe('0');
    expect(video.getAttribute('src')).toContain('/api/v1/stream/43');
    expect(api.deleteHlsSession).toHaveBeenCalledWith(
      42,
      'bbbbbbbb-cccc-dddd-eeee-ffffffffffff'
    );
    expect(mockHlsInstances).toHaveLength(2);
  });

  it('preserves initialResumeSeconds across Direct Play <video> error for both pre-resolved and late-arriving resume state', async () => {
    let latestHls: UseHlsPlaybackResult | null = null;

    // Order A: initialResumeSeconds already resolved (145s) when Direct Play errors at 0s
    const { unmount } = render(
      <Harness
        itemId={61}
        mediaType="movie"
        technical={{ duration_seconds: 500 }}
        initialResumeSeconds={145}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    expect(screen.getByTestId('mode').textContent).toBe('direct');
    await act(async () => {
      latestHls!.handleVideoError(0);
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('offset').textContent).toBe('145');
    expect(mockHlsInstances[0].loadedSrc).toContain('start_time=145');
    unmount();

    mockHlsInstances.length = 0;

    // Order B: initialResumeSeconds is still null when Direct Play errors at 0s, then resolves to 210s
    const { rerender } = render(
      <Harness
        itemId={62}
        mediaType="movie"
        technical={{ duration_seconds: 500 }}
        initialResumeSeconds={null}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    await act(async () => {
      latestHls!.handleVideoError(0);
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('offset').textContent).toBe('0');

    rerender(
      <Harness
        itemId={62}
        mediaType="movie"
        technical={{ duration_seconds: 500 }}
        initialResumeSeconds={210}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(2);
    });
    expect(screen.getByTestId('offset').textContent).toBe('210');
    expect(mockHlsInstances[1].loadedSrc).toContain('start_time=210');
  });

  it('deletes leaked Safari native HLS session and avoids overwriting activeHlsSessionRef or video.src on mid-flight cancellation', async () => {
    vi.mocked(Hls.isSupported).mockReturnValue(false);
    const canPlaySpy = vi
      .spyOn(HTMLMediaElement.prototype, 'canPlayType')
      .mockImplementation((mime: string) =>
        mime === 'application/vnd.apple.mpegurl' ? 'maybe' : ''
      );

    let resolveFirstText!: (text: string) => void;
    const firstPlaylistPromise = new Promise<string>((resolve) => {
      resolveFirstText = resolve;
    });

    const staleSid = '11111111-aaaa-bbbb-cccc-000000000001';
    const activeSid = '22222222-aaaa-bbbb-cccc-000000000002';

    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockImplementationOnce(
        async () =>
          ({
            ok: true,
            text: () => firstPlaylistPromise,
          }) as Response
      )
      .mockImplementationOnce(
        async () =>
          ({
            ok: true,
            text: async () =>
              `#EXTM3U\n/api/v1/media/89/hls/sessions/${activeSid}/segment_0000.ts`,
          }) as Response
      );

    let latestHls: UseHlsPlaybackResult | null = null;
    const { unmount } = render(
      <Harness
        itemId={89}
        mediaType="movie"
        technical={{
          duration_seconds: 400,
          container: 'mkv',
          video_codec: 'hevc',
          audio_codec: 'dts',
        }}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    await waitFor(() => {
      expect(fetchSpy).toHaveBeenCalledTimes(1);
    });

    // Seek to 120s while first Safari playlist text() is still pending -> cancels first effect
    await act(async () => {
      latestHls!.seekTo(120);
    });

    const video = screen.getByTestId('video') as HTMLVideoElement;
    await waitFor(() => {
      expect(fetchSpy).toHaveBeenCalledTimes(2);
      expect(video.getAttribute('src')).toContain('start_time=120');
    });

    // Now resolve the cancelled first playlist body -> must immediately delete staleSid and NOT clobber activeSid or video.src
    await act(async () => {
      resolveFirstText(
        `#EXTM3U\n/api/v1/media/89/hls/sessions/${staleSid}/segment_0000.ts`
      );
      await firstPlaylistPromise;
    });

    await waitFor(() => {
      expect(api.deleteHlsSession).toHaveBeenCalledWith(89, staleSid);
    });
    expect(video.getAttribute('src')).toContain('start_time=120');

    // Unmounting must still clean up activeSid (proving activeHlsSessionRef was not overwritten)
    unmount();
    expect(api.deleteHlsSession).toHaveBeenCalledWith(89, activeSid);

    canPlaySpy.mockRestore();
  });

  it('emits DIRECT_TO_HLS_FALLBACK warning on Direct Play error, switches to HLS, and emits VIDEO_ELEMENT_ERROR if HLS video element fails', async () => {
    const issues: WebPlaybackIssue[] = [];
    let latestHls: UseHlsPlaybackResult | null = null;

    render(
      <Harness
        itemId={91}
        mediaType="movie"
        technical={{
          duration_seconds: 500,
          container: 'mp4',
          video_codec: 'h264',
          audio_codec: 'aac',
        }}
        knownDurationSeconds={500}
        onPlaybackIssue={(issue) => issues.push(issue)}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    expect(screen.getByTestId('mode').textContent).toBe('direct');

    await act(async () => {
      latestHls!.handleVideoError(120);
    });

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });
    expect(screen.getByTestId('mode').textContent).toBe('hls');
    expect(issues).toHaveLength(1);
    expect(issues[0]).toMatchObject({
      error_code: 'DIRECT_TO_HLS_FALLBACK',
      severity: 'warning',
      driver: 'HTML5 Video',
      delivery_mode: 'direct',
      position_seconds: 120,
    });

    await act(async () => {
      latestHls!.handleVideoError(130);
    });

    expect(issues).toHaveLength(2);
    expect(issues[1]).toMatchObject({
      error_code: 'VIDEO_ELEMENT_ERROR',
      severity: 'error',
      driver: 'HTML5 Video',
      delivery_mode: 'hls',
      position_seconds: 130,
    });
  });

  it('tags stage as seek with target_seconds when error follows seekTo, and midstream after playback starts', async () => {
    const issues: WebPlaybackIssue[] = [];
    let latestHls: UseHlsPlaybackResult | null = null;

    const { rerender } = render(
      <Harness
        itemId={92}
        mediaType="movie"
        technical={{ duration_seconds: 1200, container: 'mp4', video_codec: 'h264', audio_codec: 'aac' }}
        onPlaybackIssue={(issue) => issues.push(issue)}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    await act(async () => {
      latestHls!.seekTo(900);
      latestHls!.handleVideoError(15);
    });

    expect(issues).toHaveLength(1);
    expect(issues[0]).toMatchObject({
      error_code: 'DIRECT_TO_HLS_FALLBACK',
      stage: 'seek',
      target_seconds: 900,
      position_seconds: 15,
    });

    // Transition to a new item, simulate playing, then trigger midstream error without seek
    rerender(
      <Harness
        itemId={93}
        mediaType="movie"
        technical={{ duration_seconds: 1200, container: 'mp4', video_codec: 'h264', audio_codec: 'aac' }}
        onPlaybackIssue={(issue) => issues.push(issue)}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    const video = screen.getByTestId('video') as HTMLVideoElement;
    act(() => {
      video.dispatchEvent(new Event('playing'));
    });

    await act(async () => {
      latestHls!.handleVideoError(45);
    });

    expect(issues).toHaveLength(2);
    expect(issues[1]).toMatchObject({
      error_code: 'DIRECT_TO_HLS_FALLBACK',
      stage: 'midstream',
      position_seconds: 45,
    });
  });

  it('recovers once from fatal hls.js MEDIA_ERROR with HLS_JS_MEDIA_RECOVERED and emits HLS_JS_FATAL_ERROR on subsequent or network fatal errors', async () => {
    const issues: WebPlaybackIssue[] = [];

    const { rerender } = render(
      <Harness
        itemId={94}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mkv',
          video_codec: 'hevc',
          audio_codec: 'eac3',
        }}
        onPlaybackIssue={(issue) => issues.push(issue)}
      />
    );

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(1);
    });

    const hlsInst = mockHlsInstances[0];
    act(() => {
      hlsInst.trigger('hlsFragLoading', {
        frag: {
          url: '/api/v1/media/94/hls/sessions/aaaa1111-2222-3333-4444-555555555555/segment_0000.ts?token=secret-jwt',
        },
      });
    });

    // Non-fatal error should be ignored
    act(() => {
      hlsInst.trigger('hlsError', {
        fatal: false,
        type: 'networkError',
        details: 'fragLoadTimeOut',
      });
    });
    expect(issues).toHaveLength(0);

    // First fatal MEDIA_ERROR -> calls recoverMediaError() once and emits HLS_JS_MEDIA_RECOVERED
    act(() => {
      hlsInst.trigger('hlsError', {
        fatal: true,
        type: 'mediaError',
        details: 'bufferStalledError',
      });
    });

    expect(hlsInst.recoverMediaError).toHaveBeenCalledTimes(1);
    expect(issues).toHaveLength(1);
    expect(issues[0]).toMatchObject({
      error_code: 'HLS_JS_MEDIA_RECOVERED',
      severity: 'warning',
      driver: 'hls.js',
      delivery_mode: 'hls',
      hls_session_id: 'aaaa1111-2222-3333-4444-555555555555',
    });

    // Second fatal MEDIA_ERROR -> does NOT recover again; emits HLS_JS_FATAL_ERROR
    act(() => {
      hlsInst.trigger('hlsError', {
        fatal: true,
        type: 'mediaError',
        details: 'fragParsingError?token=secret-jwt',
      });
    });

    expect(hlsInst.recoverMediaError).toHaveBeenCalledTimes(1);
    expect(issues).toHaveLength(2);
    expect(issues[1]).toMatchObject({
      error_code: 'HLS_JS_FATAL_ERROR',
      severity: 'error',
      driver: 'hls.js',
      delivery_mode: 'hls',
      hls_session_id: 'aaaa1111-2222-3333-4444-555555555555',
    });
    expect(issues[1].details).not.toContain('secret-jwt');
    expect(issues[1].details).toContain('token=[REDACTED]');

    // Fatal NETWORK_ERROR -> emits HLS_JS_FATAL_ERROR with HTTP status
    act(() => {
      hlsInst.trigger('hlsError', {
        fatal: true,
        type: 'networkError',
        details: 'fragLoadError',
        response: { code: 502 },
      });
    });

    expect(issues).toHaveLength(3);
    expect(issues[2]).toMatchObject({
      error_code: 'HLS_JS_FATAL_ERROR',
      severity: 'error',
      driver: 'hls.js',
      delivery_mode: 'hls',
    });
    expect(issues[2].details).toContain('http=502');

    // Transitioning directly to another HLS item creates exactly 1 new Hls instance (no double-mount)
    rerender(
      <Harness
        itemId={95}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mkv',
          video_codec: 'hevc',
          audio_codec: 'eac3',
        }}
        onPlaybackIssue={(issue) => issues.push(issue)}
      />
    );

    await waitFor(() => {
      expect(mockHlsInstances).toHaveLength(2);
    });
  });

  it('clamps, quantizes, and formats subtitle sync offsets within [-5.0, +5.0] in 50ms steps', () => {
    expect(SUBTITLE_OFFSET_MIN_SECONDS).toBe(-5.0);
    expect(SUBTITLE_OFFSET_MAX_SECONDS).toBe(5.0);
    expect(SUBTITLE_OFFSET_STEP_SECONDS).toBe(0.05);

    expect(clampSubtitleOffset(-7.25)).toBe(-5);
    expect(clampSubtitleOffset(8.4)).toBe(5);
    expect(clampSubtitleOffset(0.15000000000000002)).toBe(0.15);
    expect(Object.is(clampSubtitleOffset(-0), 0)).toBe(true);
    expect(Object.is(clampSubtitleOffset(-0.01), 0)).toBe(true);
    expect(clampSubtitleOffset(Number.NaN)).toBe(0);
    expect(clampSubtitleOffset(Number.POSITIVE_INFINITY)).toBe(0);
    expect(clampSubtitleOffset(Number.NEGATIVE_INFINITY)).toBe(0);

    expect(formatSubtitleOffset(0)).toBe('0.00s');
    expect(formatSubtitleOffset(-0)).toBe('0.00s');
    expect(formatSubtitleOffset(0.25)).toBe('+0.25s');
    expect(formatSubtitleOffset(-1.5)).toBe('-1.50s');
    expect(formatSubtitleOffset(9)).toBe('+5.00s');
    expect(formatSubtitleOffset(-9)).toBe('-5.00s');
    expect(formatSubtitleOffset(Number.NaN)).toBe('0.00s');
  });

  it('composes subtitleOffsetSeconds with timeOffset in syncCueOffsets without mutating original cue bounds or violating strict VTTCue ordering', () => {
    // 1. Positive offset (+0.50s) delays 10..12 to 10.5..12.5 without mutating __kadrOrigStart/__kadrOrigEnd
    const cuePos: Record<string, unknown> = { startTime: 10, endTime: 12 };
    const videoPos = {
      textTracks: [{ cues: [cuePos] }],
    } as unknown as HTMLVideoElement;

    syncCueOffsets(videoPos, 0, 0.5);
    expect(cuePos.startTime).toBe(10.5);
    expect(cuePos.endTime).toBe(12.5);
    expect(cuePos.__kadrOrigStart).toBe(10);
    expect(cuePos.__kadrOrigEnd).toBe(12);

    // 2. Composes additively with HLS timeOffset (timeOffset = 100, subtitleOffsetSeconds = -0.25 shifts 110..112 to 9.75..11.75)
    const cueHls = { startTime: 110, endTime: 112 };
    const videoHls = {
      textTracks: [{ cues: [cueHls] }],
    } as unknown as HTMLVideoElement;

    syncCueOffsets(videoHls, 100, -0.25);
    expect(cueHls.startTime).toBe(9.75);
    expect(cueHls.endTime).toBe(11.75);

    // 3. Clamps negative resulting timestamps (0.2..0.4 with -0.5s -> 0..0) on strict VTTCue setters and restores 0.2..0.4 losslessly at 0
    let s = 0.2;
    let e = 0.4;
    const strictCue = {};
    Object.defineProperties(strictCue, {
      startTime: {
        enumerable: true,
        get: () => s,
        set: (val: number) => {
          if (val > e) {
            throw new DOMException('startTime > endTime', 'IndexSizeError');
          }
          s = val;
        },
      },
      endTime: {
        enumerable: true,
        get: () => e,
        set: (val: number) => {
          if (val < s) {
            throw new DOMException('endTime < startTime', 'IndexSizeError');
          }
          e = val;
        },
      },
    });
    const strictVideo = {
      textTracks: [{ cues: [strictCue] }],
    } as unknown as HTMLVideoElement;

    syncCueOffsets(strictVideo, 0, -0.5);
    expect((strictCue as { startTime: number }).startTime).toBe(0);
    expect((strictCue as { endTime: number }).endTime).toBe(0);

    // Returning subtitleOffsetSeconds to 0 restores 0.2..0.4 without throwing startTime > endTime (0.2 > 0)
    syncCueOffsets(strictVideo, 0, 0);
    expect((strictCue as { startTime: number }).startTime).toBe(0.2);
    expect((strictCue as { endTime: number }).endTime).toBe(0.4);
  });

  it('preserves non-zero subtitleOffsetSeconds when useHlsPlayback updates timeOffset', async () => {
    let latestHls: UseHlsPlaybackResult | null = null;
    render(
      <Harness
        itemId={95}
        mediaType="movie"
        technical={{
          duration_seconds: 600,
          container: 'mp4',
          video_codec: 'h264',
          audio_codec: 'aac',
        }}
        subtitleOffsetSeconds={0.25}
        onResult={(r) => {
          latestHls = r;
        }}
      />
    );

    const video = screen.getByTestId('video') as HTMLVideoElement;
    const cue = { startTime: 60, endTime: 64 };
    Object.defineProperty(video, 'textTracks', {
      configurable: true,
      value: [{ cues: [cue] }],
    });

    await act(async () => {
      latestHls!.switchAudioTrack(1, 45);
    });

    expect(screen.getByTestId('offset').textContent).toBe('45');
    expect(cue.startTime).toBeCloseTo(15.25, 5);
    expect(cue.endTime).toBeCloseTo(19.25, 5);
  });

  it('sanitizeDiagnosticText redacts token, unlock_token, and unlocked query values', () => {
    const raw =
      'GET /api/v1/stream/42?token=abc&unlock_token=xyz&unlocked=sec1,sec2 | detail="url?TOKEN=upper123"';
    const sanitized = sanitizeDiagnosticText(raw);
    expect(sanitized).toBe(
      'GET /api/v1/stream/42?token=[REDACTED]&unlock_token=[REDACTED]&unlocked=[REDACTED] | detail="url?TOKEN=[REDACTED]"'
    );
  });
});
