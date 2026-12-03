import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, screen, fireEvent, waitFor, act } from '@testing-library/react';
import { TelemetryDashboard } from './TelemetryDashboard';
import { api } from '../../api/client';
import type { PlaybackErrorRecord, TelemetrySnapshot } from '../../types';

// Mock EventSource implementation for Vitest
class MockEventSource {
  public url: string;
  public onopen: ((ev: Event) => void) | null = null;
  public onerror: ((ev: Event) => void) | null = null;
  public onmessage: ((ev: MessageEvent) => void) | null = null;
  public listeners: Record<string, ((ev: MessageEvent) => void)[]> = {};
  public closed = false;

  static instances: MockEventSource[] = [];

  constructor(url: string) {
    this.url = url;
    MockEventSource.instances.push(this);
    // Simulate open connection asynchronously
    setTimeout(() => {
      if (!this.closed && this.onopen) {
        this.onopen(new Event('open'));
      }
    }, 0);
  }

  addEventListener(type: string, listener: (ev: MessageEvent) => void) {
    if (!this.listeners[type]) {
      this.listeners[type] = [];
    }
    this.listeners[type].push(listener);
  }

  removeEventListener(type: string, listener: (ev: MessageEvent) => void) {
    if (this.listeners[type]) {
      this.listeners[type] = this.listeners[type].filter((l) => l !== listener);
    }
  }

  close() {
    this.closed = true;
  }

  // Helper method for tests to simulate incoming event
  emitEvent(eventType: string, data: unknown) {
    const event = new MessageEvent(eventType, {
      data: typeof data === 'string' ? data : JSON.stringify(data),
    });
    if (this.listeners[eventType] && this.listeners[eventType].length > 0) {
      this.listeners[eventType].forEach((listener) => listener(event));
    } else if (this.onmessage) {
      this.onmessage(event);
    }
  }

  // Helper method for tests to simulate connection error
  emitError() {
    if (this.onerror) {
      this.onerror(new Event('error'));
    }
  }
}

describe('TelemetryDashboard Component', () => {
  const originalEventSource = globalThis.EventSource;

  const initialTelemetry: TelemetrySnapshot = {
    active_sessions_count: 3,
    rss_memory_bytes: 19_293_798, // ~18.4 MB
    db_size_bytes: 262_144, // 256.0 KB
    wal_size_bytes: 65_536, // 64.0 KB
    timestamp: 1_700_000_000,
  };

  beforeEach(() => {
    vi.restoreAllMocks();
    MockEventSource.instances = [];
    (globalThis as unknown as { EventSource: unknown }).EventSource = MockEventSource;
    vi.spyOn(api, 'getTelemetry').mockResolvedValue(initialTelemetry);
  });

  afterEach(() => {
    api.setToken(null);
    (globalThis as unknown as { EventSource: unknown }).EventSource = originalEventSource;
  });

  it('renders telemetry dashboard header and metric cards', async () => {
    render(<TelemetryDashboard />);

    expect(screen.getByText('System Telemetry')).toBeDefined();

    await waitFor(() => {
      expect(api.getTelemetry).toHaveBeenCalled();
      expect(screen.getByText(/18\.4\s*MB/i)).toBeDefined();
    });

    // Check RSS memory card formatted and budget indicator
    expect(screen.getAllByText(/30\s*MB/i).length).toBeGreaterThan(0);

    // Check DB Size
    expect(screen.getByText(/256(\.0)?\s*KB/i)).toBeDefined();

    // Check WAL Size
    expect(screen.getByText(/64(\.0)?\s*KB/i)).toBeDefined();

    // Check Active Sessions
    expect(screen.getByText('3')).toBeDefined();
  });

  it('allows manual refresh of telemetry metrics', async () => {
    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText(/18\.4\s*MB/i)).toBeDefined();
    });

    const updatedTelemetry: TelemetrySnapshot = {
      active_sessions_count: 5,
      rss_memory_bytes: 23_068_672, // 22.0 MB
      db_size_bytes: 524_288, // 512.0 KB
      wal_size_bytes: 131_072, // 128.0 KB
      timestamp: 1_700_000_100,
    };
    vi.spyOn(api, 'getTelemetry').mockResolvedValue(updatedTelemetry);

    const refreshButton = screen.getByRole('button', { name: /refresh metrics/i });
    fireEvent.click(refreshButton);

    await waitFor(() => {
      expect(screen.getByText(/22(\.0)?\s*MB/i)).toBeDefined();
      expect(screen.getByText('5')).toBeDefined();
    });
  });

  it('connects to /api/v1/events and displays connection status', async () => {
    render(<TelemetryDashboard />);

    expect(MockEventSource.instances.length).toBe(1);
    expect(MockEventSource.instances[0].url).toBe('/api/v1/events');

    await waitFor(() => {
      expect(screen.getByText(/connected/i)).toBeDefined();
    });

    // Simulate error to trigger reconnecting badge
    act(() => {
      MockEventSource.instances[0].emitError();
    });

    await waitFor(() => {
      expect(screen.getByText(/reconnecting/i)).toBeDefined();
    });
  });

  it('appends encoded ?token= query param to EventSource URL when a session token is stored', async () => {
    api.setToken('admin.jwt+token/123');

    render(<TelemetryDashboard />);

    expect(MockEventSource.instances.length).toBe(1);
    expect(MockEventSource.instances[0].url).toBe(
      `/api/v1/events?token=${encodeURIComponent('admin.jwt+token/123')}`
    );

    await waitFor(() => {
      expect(screen.getByText(/connected/i)).toBeDefined();
    });
  });

  it('receives and renders SSE events in the live event feed with color-coded pills', async () => {
    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText(/connected/i)).toBeDefined();
    });

    const eventSource = MockEventSource.instances[0];

    // Emit library:updated event
    act(() => {
      eventSource.emitEvent('library:updated', {
        type: 'library:updated',
        payload: {
          library_id: 'lib-movies-1',
          item_count: 42,
          timestamp: 1700000010,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText(/library:updated/i)).toBeDefined();
      expect(screen.getByText(/lib-movies-1/i)).toBeDefined();
      expect(screen.getByText(/42 items/i)).toBeDefined();
    });

    // Emit session:synced event
    act(() => {
      eventSource.emitEvent('session:synced', {
        type: 'session:synced',
        payload: {
          session_id: 'sess-abc',
          item_id: 101,
          user_id: 'user-1',
          position_seconds: 350,
          timestamp: 1700000020,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText(/session:synced/i)).toBeDefined();
      expect(screen.getByText(/sess-abc/i)).toBeDefined();
    });

    // Emit subtitle:downloaded event
    act(() => {
      eventSource.emitEvent('subtitle:downloaded', {
        type: 'subtitle:downloaded',
        payload: {
          item_id: 101,
          subtitle_id: 9,
          language: 'eng',
          timestamp: 1700000030,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText(/subtitle:downloaded/i)).toBeDefined();
      expect(screen.getByText(/eng/i)).toBeDefined();
    });

    // Named SSE listeners are registered for favorite:updated, playlist:updated, and plugin:error
    expect(eventSource.listeners['favorite:updated']?.length).toBe(1);
    expect(eventSource.listeners['playlist:updated']?.length).toBe(1);
    expect(eventSource.listeners['plugin:error']?.length).toBe(1);

    act(() => {
      eventSource.emitEvent('favorite:updated', {
        type: 'favorite:updated',
        payload: {
          user_id: 'user-1',
          item_id: 101,
          is_favorite: true,
          timestamp: 1700000040,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText(/favorite:updated/i)).toBeDefined();
    });
  });

  it('updates telemetry metrics when system:telemetry SSE event is received', async () => {
    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText(/18\.4\s*MB/i)).toBeDefined();
    });

    const eventSource = MockEventSource.instances[0];

    // Emit system:telemetry event
    act(() => {
      eventSource.emitEvent('system:telemetry', {
        type: 'system:telemetry',
        payload: {
          active_sessions_count: 7,
          rss_memory_bytes: 26_214_400, // 25.0 MB
          db_size_bytes: 1_048_576, // 1.0 MB
          wal_size_bytes: 262_144, // 256.0 KB
          timestamp: 1700000050,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getAllByText(/25(\.0)?\s*MB/i).length).toBeGreaterThan(0);
      expect(screen.getByText('7')).toBeDefined();
      expect(screen.getByText(/system:telemetry/i)).toBeDefined();
    });
  });

  it('cleans up EventSource on unmount', async () => {
    const { unmount } = render(<TelemetryDashboard />);

    expect(MockEventSource.instances.length).toBe(1);
    const es = MockEventSource.instances[0];
    expect(es.closed).toBe(false);

    unmount();

    expect(es.closed).toBe(true);
  });

  it('loads initial playback errors and renders severity badges, media title, stage/delivery, and position/target', async () => {
    const sampleErrors: PlaybackErrorRecord[] = [
      {
        id: 10,
        created_at: 1_700_000_100,
        severity: 'warning',
        source: 'client',
        client_name: 'Kadr Web',
        driver: 'html5',
        username: 'alice',
        media_item_id: 42,
        media_title: 'Inception',
        stage: 'seek',
        delivery_mode: 'direct',
        position_seconds: 120,
        target_seconds: 1800,
        error_code: 'SEEK_FALLBACK_HLS',
        message: 'Direct seek stalled; switching to HLS',
      },
      {
        id: 11,
        created_at: 1_700_000_200,
        severity: 'error',
        source: 'server',
        media_item_id: 99,
        media_title: 'Interstellar',
        stage: 'start',
        delivery_mode: 'hls',
        position_seconds: 0,
        error_code: 'FFMPEG_TRANSCODE_FAILED',
        message: 'FFmpeg exited with code 1',
        details: 'ffmpeg stderr: Unknown encoder libx264\nStream #0:0: Video: hevc',
      },
    ];
    vi.spyOn(api, 'getPlaybackErrors').mockImplementation(
      () => new Promise((resolve) => setTimeout(() => resolve({ items: sampleErrors }), 15))
    );

    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(api.getPlaybackErrors).toHaveBeenCalledWith({ limit: 100 });
      expect(screen.getByText('WARNING')).toBeDefined();
    });

    expect(screen.getByText('Playback Diagnostics')).toBeDefined();
    expect(screen.getByText('ERROR')).toBeDefined();
    expect(screen.getByText('Inception')).toBeDefined();
    expect(screen.getByText(/#42/)).toBeDefined();
    expect(screen.getByText('seek • direct')).toBeDefined();
    expect(screen.getByText('02:00 → 30:00')).toBeDefined();
    expect(screen.getByText('SEEK_FALLBACK_HLS')).toBeDefined();
    expect(screen.getByText('FFMPEG_TRANSCODE_FAILED')).toBeDefined();
    expect(screen.getByText(/Kadr Web/)).toBeDefined();
    expect(screen.getByText(/alice/)).toBeDefined();
  });

  it('filters diagnostic rows by Warnings, Errors, and All tabs with accurate badge counts', async () => {
    const sampleErrors: PlaybackErrorRecord[] = [
      {
        id: 10,
        created_at: 1_700_000_100,
        severity: 'warning',
        source: 'client',
        client_name: 'Kadr Web',
        media_item_id: 42,
        media_title: 'Inception',
        stage: 'seek',
        delivery_mode: 'direct',
        position_seconds: 120,
        target_seconds: 1800,
        error_code: 'SEEK_FALLBACK_HLS',
        message: 'Direct seek stalled; switching to HLS',
      },
      {
        id: 11,
        created_at: 1_700_000_200,
        severity: 'error',
        source: 'server',
        media_item_id: 99,
        media_title: 'Interstellar',
        stage: 'start',
        delivery_mode: 'hls',
        error_code: 'FFMPEG_TRANSCODE_FAILED',
        message: 'FFmpeg exited with code 1',
      },
      {
        id: 12,
        created_at: 1_700_000_250,
        severity: 'warning',
        source: 'client',
        client_name: 'Kadr TV',
        media_item_id: 50,
        media_title: 'Dunkirk',
        stage: 'midstream',
        delivery_mode: 'hls',
        error_code: 'HLS_AUDIO_FALLBACK',
        message: 'Fell back to stereo AAC',
      },
    ];
    vi.spyOn(api, 'getPlaybackErrors').mockImplementation(
      () => new Promise((resolve) => setTimeout(() => resolve({ items: sampleErrors }), 15))
    );

    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText('SEEK_FALLBACK_HLS')).toBeDefined();
    });

    const allTab = screen.getByTestId('playback-filter-all');
    const errorTab = screen.getByTestId('playback-filter-error');
    const warningTab = screen.getByTestId('playback-filter-warning');

    expect(allTab.textContent).toContain('3');
    expect(errorTab.textContent).toContain('1');
    expect(warningTab.textContent).toContain('2');

    fireEvent.click(warningTab);
    expect(screen.getByText('SEEK_FALLBACK_HLS')).toBeDefined();
    expect(screen.getByText('HLS_AUDIO_FALLBACK')).toBeDefined();
    expect(screen.queryByText('FFMPEG_TRANSCODE_FAILED')).toBeNull();

    fireEvent.click(errorTab);
    expect(screen.getByText('FFMPEG_TRANSCODE_FAILED')).toBeDefined();
    expect(screen.queryByText('SEEK_FALLBACK_HLS')).toBeNull();
    expect(screen.queryByText('HLS_AUDIO_FALLBACK')).toBeNull();

    fireEvent.click(allTab);
    expect(screen.getByText('FFMPEG_TRANSCODE_FAILED')).toBeDefined();
    expect(screen.getByText('SEEK_FALLBACK_HLS')).toBeDefined();
    expect(screen.getByText('HLS_AUDIO_FALLBACK')).toBeDefined();
  });

  it('expands and collapses the <pre> details block when clicking Details', async () => {
    const sampleErrors: PlaybackErrorRecord[] = [
      {
        id: 21,
        created_at: 1_700_000_200,
        severity: 'error',
        source: 'server',
        media_item_id: 99,
        media_title: 'Interstellar',
        stage: 'start',
        delivery_mode: 'hls',
        error_code: 'FFMPEG_TRANSCODE_FAILED',
        message: 'FFmpeg exited with code 1',
        details: 'ffmpeg stderr: Unknown encoder libx264\nStream #0:0: Video: hevc (Main 10)',
      },
    ];
    vi.spyOn(api, 'getPlaybackErrors').mockImplementation(
      () => new Promise((resolve) => setTimeout(() => resolve({ items: sampleErrors }), 15))
    );

    const { container } = render(<TelemetryDashboard />);

    const toggleBtn = await screen.findByTestId('toggle-error-details-21');
    expect(toggleBtn.getAttribute('aria-expanded')).toBe('false');
    expect(container.querySelector('pre')).toBeNull();

    fireEvent.click(toggleBtn);
    expect(toggleBtn.getAttribute('aria-expanded')).toBe('true');
    const pre = container.querySelector('pre');
    expect(pre).not.toBeNull();
    expect(pre?.textContent).toContain('ffmpeg stderr: Unknown encoder libx264');
    expect(pre?.textContent).toContain('Video: hevc (Main 10)');

    fireEvent.click(toggleBtn);
    expect(toggleBtn.getAttribute('aria-expanded')).toBe('false');
    expect(container.querySelector('pre')).toBeNull();
  });

  it('prepends live playback:error SSE events to Playback Diagnostics and adds entry to Live SSE Event Feed', async () => {
    vi.spyOn(api, 'getPlaybackErrors').mockResolvedValue({ items: [] });

    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText('No playback errors or fallbacks recorded.')).toBeDefined();
    });

    const eventSource = MockEventSource.instances[0];
    expect(eventSource.listeners['playback:error']?.length).toBe(1);

    const liveRecord: PlaybackErrorRecord = {
      id: 55,
      created_at: 1_700_000_300,
      severity: 'error',
      source: 'server',
      media_item_id: 77,
      media_title: 'Tenet',
      stage: 'midstream',
      delivery_mode: 'hls',
      position_seconds: 3665,
      error_code: 'HLS_SEGMENT_TIMEOUT',
      message: 'Segment 14 timed out after 10s',
    };

    act(() => {
      eventSource.emitEvent('playback:error', {
        type: 'playback:error',
        payload: liveRecord,
      });
    });

    await waitFor(() => {
      expect(screen.getByText('HLS_SEGMENT_TIMEOUT')).toBeDefined();
      expect(screen.getByText('Segment 14 timed out after 10s')).toBeDefined();
      expect(screen.getByText(/01:01:05/)).toBeDefined();
      expect(screen.getByText('playback:error')).toBeDefined();
      expect(screen.getByText('ERROR • HLS_SEGMENT_TIMEOUT • Tenet (midstream)')).toBeDefined();
    });
  });

  it('clears displayed diagnostic rows when clicking Clear Logs', async () => {
    const sampleErrors: PlaybackErrorRecord[] = [
      {
        id: 31,
        created_at: 1_700_000_100,
        severity: 'error',
        source: 'client',
        client_name: 'Kadr TV',
        driver: 'avplay',
        media_item_id: 42,
        media_title: 'Inception',
        stage: 'start',
        delivery_mode: 'direct',
        error_code: 'AVPLAY_UNSUPPORTED_CONTAINER',
        message: 'AVPlay failed to open container',
      },
    ];
    vi.spyOn(api, 'getPlaybackErrors').mockImplementation(
      () => new Promise((resolve) => setTimeout(() => resolve({ items: sampleErrors }), 15))
    );
    const clearSpy = vi.spyOn(api, 'clearPlaybackErrors').mockResolvedValue({ deleted: 1 });

    render(<TelemetryDashboard />);

    await waitFor(() => {
      expect(screen.getByText('AVPLAY_UNSUPPORTED_CONTAINER')).toBeDefined();
    });

    const clearBtn = screen.getByTestId('clear-playback-errors-btn') as HTMLButtonElement;
    expect(clearBtn.disabled).toBe(false);

    fireEvent.click(clearBtn);

    await waitFor(() => {
      expect(clearSpy).toHaveBeenCalledTimes(1);
      expect(screen.queryByText('AVPLAY_UNSUPPORTED_CONTAINER')).toBeNull();
      expect(screen.getByText('No playback errors or fallbacks recorded.')).toBeDefined();
    });

    expect(clearBtn.disabled).toBe(true);
  });
});
