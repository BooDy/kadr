import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { ItemDetailsModal } from './ItemDetailsModal';
import { describe, it, expect, vi } from 'vitest';
import { api, ApiError } from '../../api/client';
import type { ItemDetailsPayload } from '../../types';

describe('ItemDetailsModal Seasons & Episodes', () => {
  const mockShowDetails: ItemDetailsPayload = {
    card: {
      id: 10,
      title: 'What We Do in the Shadows',
      media_type: 'show',
    },
    overview: 'Vampire roommates in Staten Island.',
    genres: ['Comedy'],
    stream_url: '/api/v1/stream/10',
    episodes: [
      {
        id: 101,
        title: 'Reunited',
        subtitle: 'S04E01',
        media_type: 'episode',
        season: 4,
        episode: 1,
      },
      {
        id: 102,
        title: 'The Lamp',
        subtitle: 'S04E02',
        media_type: 'episode',
        season: 4,
        episode: 2,
      },
      {
        id: 201,
        title: 'Mall Stories',
        subtitle: 'S05E01',
        media_type: 'episode',
        season: 5,
        episode: 1,
      },
    ],
  };

  it('renders season selector tabs and filters episodes by selected season', async () => {
    const onPlayItem = vi.fn();
    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={onPlayItem}
      />
    );

    // Verify season tabs appear
    expect(screen.getByRole('button', { name: /Season 4/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Season 5/i })).toBeInTheDocument();

    // Default season 4 episodes visible
    expect(screen.getByText('Reunited')).toBeInTheDocument();
    expect(screen.getByText('The Lamp')).toBeInTheDocument();
    expect(screen.queryByText('Mall Stories')).not.toBeInTheDocument();

    // Click Season 5
    fireEvent.click(screen.getByRole('button', { name: /Season 5/i }));
    expect(screen.getByText('Mall Stories')).toBeInTheDocument();
    expect(screen.queryByText('Reunited')).not.toBeInTheDocument();
  });

  it('clicking an episode play button triggers onPlayItem with episode id', async () => {
    const onPlayItem = vi.fn();
    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={onPlayItem}
      />
    );

    const playBtn = screen.getByRole('link', { name: /Play Reunited/i });
    expect(playBtn).toHaveAttribute('href', '/watch/101');
    fireEvent.click(playBtn);
    expect(onPlayItem).toHaveBeenCalledWith(101);
  });

  it('clicking the episode thumbnail link triggers onPlayItem with episode id and exposes /watch/:id href', async () => {
    const onPlayItem = vi.fn();
    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={onPlayItem}
      />
    );

    const thumbLink = screen.getByRole('link', { name: /Play episode Reunited/i });
    expect(thumbLink).toHaveAttribute('href', '/watch/101');
    expect(thumbLink.querySelector('button')).toBeNull();

    // Click thumbnail link
    fireEvent.click(thumbLink);
    expect(onPlayItem).toHaveBeenCalledWith(101);
  });

  it('does not render season tabs or episodes section when item has no episodes', () => {
    const mockMovieDetails: ItemDetailsPayload = {
      card: {
        id: 20,
        title: 'Interstellar',
        media_type: 'movie',
      },
      overview: 'A team of explorers travel through a wormhole.',
      genres: ['Sci-Fi', 'Adventure'],
      stream_url: '/api/v1/stream/20',
    };

    render(
      <ItemDetailsModal
        itemId={20}
        initialDetails={mockMovieDetails}
        onClose={vi.fn()}
      />
    );

    expect(screen.queryByText('Episodes')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Season/i })).not.toBeInTheDocument();
  });

  it('falls back to onPlay when onPlayItem is not provided', () => {
    const onPlay = vi.fn();
    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlay={onPlay}
      />
    );

    const playBtn = screen.getByRole('link', { name: /Play The Lamp/i });
    expect(playBtn).toHaveAttribute('href', '/watch/102');
    fireEvent.click(playBtn);
    expect(onPlay).toHaveBeenCalledWith(102);
  });

  it('renders episode progress bar and duration when provided', () => {
    const detailsWithProgress: ItemDetailsPayload = {
      ...mockShowDetails,
      episodes: [
        {
          id: 301,
          title: 'Special Episode',
          media_type: 'episode',
          season: 1,
          episode: 1,
          playback_progress: 0.75,
          duration_seconds: 3600,
        },
      ],
    };

    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={detailsWithProgress}
        onClose={vi.fn()}
      />
    );

    expect(screen.getByText('Special Episode')).toBeInTheDocument();
    expect(screen.getByText('E01')).toBeInTheDocument();
    // 3600s = 1h 0m
    expect(screen.getAllByText('1h 0m').length).toBeGreaterThan(0);
  });

  it('renders "Browse Folder" button when library_id is provided and calls onNavigateToFolder', () => {
    const onNavigateToFolder = vi.fn();
    const onClose = vi.fn();
    const mockMovieDetails: ItemDetailsPayload = {
      card: {
        id: 101,
        title: 'Inception',
        media_type: 'movie',
      },
      overview: 'A thief who steals corporate secrets...',
      genres: ['Action', 'Sci-Fi'],
      stream_url: '/api/v1/stream/101',
    };
    const detailsWithFolder: ItemDetailsPayload = {
      ...mockMovieDetails,
      library_id: 'lib-movies-1',
      folder_path: 'Sci-Fi/Inception (2010)',
    };

    render(
      <ItemDetailsModal
        isOpen={true}
        onClose={onClose}
        itemId={101}
        initialDetails={detailsWithFolder}
        onPlay={vi.fn()}
        onNavigateToFolder={onNavigateToFolder}
      />
    );

    const browseBtn = screen.getByRole('button', { name: /browse folder/i });
    expect(browseBtn).toBeInTheDocument();
    fireEvent.click(browseBtn);

    expect(onClose).toHaveBeenCalled();
    expect(onNavigateToFolder).toHaveBeenCalledWith('lib-movies-1', 'Sci-Fi/Inception (2010)');
  });

  it('does not render "Browse Folder" button when library_id is omitted or onNavigateToFolder not passed', () => {
    const mockMovieDetails: ItemDetailsPayload = {
      card: {
        id: 101,
        title: 'Inception',
        media_type: 'movie',
      },
      overview: 'A thief who steals corporate secrets...',
      genres: ['Action', 'Sci-Fi'],
      stream_url: '/api/v1/stream/101',
    };
    const detailsWithoutFolder: ItemDetailsPayload = {
      ...mockMovieDetails,
      library_id: undefined,
      folder_path: undefined,
    };

    render(
      <ItemDetailsModal
        isOpen={true}
        onClose={vi.fn()}
        itemId={101}
        initialDetails={detailsWithoutFolder}
        onPlay={vi.fn()}
      />
    );

    expect(screen.queryByRole('button', { name: /browse folder/i })).not.toBeInTheDocument();
  });

  it('exposes + Playlist, Add Season, and per-episode Add to playlist actions', async () => {
    const getPlaylistsSpy = vi.spyOn(api, 'getPlaylists').mockResolvedValue({ playlists: [] });

    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={vi.fn()}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: /\+ Playlist/i }));
    await waitFor(() => {
      expect(getPlaylistsSpy).toHaveBeenCalledWith(10);
      expect(
        screen.getByRole('dialog', { name: /Add What We Do in the Shadows to playlist/i })
      ).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole('button', { name: /Close add to playlist modal/i }));

    fireEvent.click(screen.getByRole('button', { name: /Add Season/i }));
    await waitFor(() => {
      expect(
        screen.getByRole('dialog', {
          name: /Add What We Do in the Shadows — Season 4 to playlist/i,
        })
      ).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole('button', { name: /Close add to playlist modal/i }));

    fireEvent.click(screen.getByRole('button', { name: /Add Reunited to playlist/i }));
    await waitFor(() => {
      expect(getPlaylistsSpy).toHaveBeenCalledWith(101);
      expect(screen.getByRole('dialog', { name: /Add Reunited to playlist/i })).toBeInTheDocument();
    });
  });

  it('toggles single movie Mark Watched button to Watched via api.setPlaybackState and hides on live_channel', async () => {
    const setSpy = vi.spyOn(api, 'setPlaybackState').mockResolvedValue({
      user_id: 'u1',
      media_item_id: 20,
      playback_position_seconds: 0,
      watch_state: 'completed',
      last_watched_at: 1000,
      play_count: 1,
    });

    const movieDetails: ItemDetailsPayload = {
      card: {
        id: 20,
        title: 'Interstellar',
        media_type: 'movie',
        badge: 'RESUME',
        playback_progress: 0.4,
      },
      overview: 'A team of explorers travel through a wormhole.',
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/20',
      resume_position_seconds: 1200,
    };

    const { rerender } = render(
      <ItemDetailsModal itemId={20} initialDetails={movieDetails} onClose={vi.fn()} />
    );

    expect(screen.getByText('Mark Watched')).toBeInTheDocument();
    const watchBtn = screen.getByRole('button', { name: 'Mark Interstellar as watched' });
    expect(watchBtn).toHaveAttribute('aria-pressed', 'false');

    fireEvent.click(watchBtn);

    await waitFor(() => {
      expect(setSpy).toHaveBeenCalledWith(20, true);
    });
    expect(screen.getByText('Watched')).toBeInTheDocument();
    expect(
      screen.getByRole('button', { name: 'Mark Interstellar as unwatched' })
    ).toHaveAttribute('aria-pressed', 'true');

    // Hides watch controls completely for live_channel
    rerender(
      <ItemDetailsModal
        itemId={30}
        initialDetails={{
          card: { id: 30, title: 'Live Sports', media_type: 'live_channel' },
          genres: [],
          stream_url: '/api/v1/stream/30',
        }}
        onClose={vi.fn()}
      />
    );
    expect(
      screen.queryByRole('button', { name: /Mark Live Sports as/i })
    ).not.toBeInTheDocument();
  });

  it('supports Mark Season Watched, Mark Series Watched batch actions, and per-episode watched toggle', async () => {
    const batchSpy = vi
      .spyOn(api, 'setPlaybackStatesBatch')
      .mockResolvedValue({ updated: 2, watched: true });
    const singleSpy = vi.spyOn(api, 'setPlaybackState').mockResolvedValue({
      user_id: 'u1',
      media_item_id: 201,
      playback_position_seconds: 0,
      watch_state: 'completed',
      last_watched_at: 1000,
      play_count: 1,
    });

    render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={vi.fn()}
      />
    );

    // Selected season defaults to Season 4 (episodes 101, 102)
    const seasonBtn = screen.getByRole('button', { name: 'Mark Season Watched' });
    expect(seasonBtn).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(seasonBtn);

    await waitFor(() => {
      expect(batchSpy).toHaveBeenCalledWith([101, 102], true);
    });
    expect(screen.getByRole('button', { name: 'Season Watched' })).toHaveAttribute(
      'aria-pressed',
      'true'
    );
    // Series still has unwatched Season 5 episode 201
    expect(screen.getByRole('button', { name: 'Mark Series Watched' })).toHaveAttribute(
      'aria-pressed',
      'false'
    );

    // Switch to Season 5 and toggle episode 201 individually via row WatchStateButton
    fireEvent.click(screen.getByRole('button', { name: /Season 5/i }));
    const epBtn = screen.getByRole('button', { name: 'Mark Mall Stories as watched' });
    fireEvent.click(epBtn);

    await waitFor(() => {
      expect(singleSpy).toHaveBeenCalledWith(201, true);
    });

    // Now all episodes across all seasons are watched!
    expect(screen.getByRole('button', { name: 'Series Watched' })).toHaveAttribute(
      'aria-pressed',
      'true'
    );

    // Clicking Series Watched marks entire series unwatched ([101, 102, 201], false)
    batchSpy.mockResolvedValueOnce({ updated: 3, watched: false });
    fireEvent.click(screen.getByRole('button', { name: 'Series Watched' }));

    await waitFor(() => {
      expect(batchSpy).toHaveBeenLastCalledWith([101, 102, 201], false);
    });
    expect(screen.getByRole('button', { name: 'Mark Series Watched' })).toHaveAttribute(
      'aria-pressed',
      'false'
    );

    // Rolls back optimistic batch state if api.setPlaybackStatesBatch rejects
    batchSpy.mockRejectedValueOnce(new Error('batch network failure'));
    fireEvent.click(screen.getByRole('button', { name: 'Mark Series Watched' }));

    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Mark Series Watched' })).toHaveAttribute(
        'aria-pressed',
        'false'
      );
    });

    // Disables both Series and Season batch buttons while either batch request is in-flight
    let resolveInFlightBatch!: (val: { updated: number; watched: boolean }) => void;
    batchSpy.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveInFlightBatch = resolve;
        })
    );
    fireEvent.click(screen.getByRole('button', { name: 'Mark Season Watched' }));
    expect(screen.getByRole('button', { name: 'Season Watched' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Mark Series Watched' })).toBeDisabled();
    resolveInFlightBatch({ updated: 1, watched: true });
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Season Watched' })).not.toBeDisabled();
      expect(screen.getByRole('button', { name: 'Mark Series Watched' })).not.toBeDisabled();
    });
  });

  it('renders technical audio stream badges from details.technical.audio_tracks and falls back to api.getAudioTracks', async () => {
    const movieWithAudioTracks: ItemDetailsPayload = {
      card: {
        id: 50,
        title: 'Spirited Away',
        media_type: 'movie',
      },
      genres: ['Animation', 'Fantasy'],
      stream_url: '/api/v1/stream/50',
      technical: {
        duration_seconds: 7500,
        resolution: '1080p',
        video_codec: 'h264',
        audio_codec: 'eac3',
        audio_channels: 6,
        container: 'mkv',
        audio_tracks: [
          {
            audio_index: 0,
            stream_index: 1,
            codec: 'aac',
            channels: 2,
            language: 'eng',
            is_default: true,
            is_commentary: false,
          },
          {
            audio_index: 1,
            stream_index: 2,
            codec: 'eac3',
            channels: 6,
            language: 'jpn',
            is_default: false,
            is_commentary: false,
          },
        ],
      },
    };

    const { unmount } = render(
      <ItemDetailsModal itemId={50} initialDetails={movieWithAudioTracks} onClose={vi.fn()} />
    );

    expect(screen.getByText('Audio Streams')).toBeInTheDocument();
    expect(screen.getByText('English • AAC Stereo')).toBeInTheDocument();
    expect(screen.getByText('Japanese • EAC3 5.1')).toBeInTheDocument();

    unmount();

    // Fallback to api.getAudioTracks when details.technical.audio_tracks is absent
    const getAudioSpy = vi.spyOn(api, 'getAudioTracks').mockResolvedValue([
      {
        audio_index: 0,
        stream_index: 1,
        codec: 'flac',
        channels: 2,
        language: 'fra',
        is_default: true,
        is_commentary: false,
      },
    ]);

    render(
      <ItemDetailsModal
        itemId={51}
        initialDetails={{
          card: { id: 51, title: 'Amélie', media_type: 'movie' },
          genres: ['Comedy'],
          stream_url: '/api/v1/stream/51',
          technical: { duration_seconds: 7320, container: 'mkv' },
        }}
        onClose={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(getAudioSpy).toHaveBeenCalledWith(51);
      expect(screen.getByText('French • FLAC Stereo')).toBeInTheDocument();
    });
  });

  it('renders FavoriteButton in the modal header (including TV Show and live_channel) and on EpisodeCard rows', async () => {
    const addSpy = vi
      .spyOn(api, 'addFavorite')
      .mockImplementation(async (id: number) => ({ item_id: id, is_favorite: true }));
    const removeSpy = vi
      .spyOn(api, 'removeFavorite')
      .mockImplementation(async (id: number) => ({ item_id: id, is_favorite: false }));
    const onPlayItem = vi.fn();

    const { rerender } = render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
        onPlayItem={onPlayItem}
      />
    );

    // Header FavoriteButton works on TV Show container items
    const showFavBtn = screen.getByRole('button', {
      name: 'Add What We Do in the Shadows to favorites',
    });
    expect(showFavBtn).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(showFavBtn);

    await waitFor(() => {
      expect(addSpy).toHaveBeenCalledWith(10);
    });
    expect(
      screen.getByRole('button', {
        name: 'Remove What We Do in the Shadows from favorites',
      })
    ).toHaveAttribute('aria-pressed', 'true');

    // EpisodeCard rows render always-visible FavoriteButton alongside WatchStateButton, + Playlist, and Play
    const epFavBtn = screen.getByRole('button', { name: 'Add Reunited to favorites' });
    expect(epFavBtn.className).toContain('opacity-100');
    fireEvent.click(epFavBtn);

    await waitFor(() => {
      expect(addSpy).toHaveBeenCalledWith(101);
    });
    expect(onPlayItem).not.toHaveBeenCalled();
    expect(
      screen.getByRole('button', { name: 'Remove Reunited from favorites' })
    ).toHaveAttribute('aria-pressed', 'true');

    // Switch to Season 5 and back to Season 4: episode favorite state persists on details.episodes
    fireEvent.click(screen.getByRole('button', { name: /Season 5/i }));
    fireEvent.click(screen.getByRole('button', { name: /Season 4/i }));
    const persistedEpBtn = screen.getByRole('button', {
      name: 'Remove Reunited from favorites',
    });
    expect(persistedEpBtn).toHaveAttribute('aria-pressed', 'true');

    // Removing favorite from EpisodeCard calls removeFavorite
    fireEvent.click(persistedEpBtn);
    await waitFor(() => {
      expect(removeSpy).toHaveBeenCalledWith(101);
    });

    // Header FavoriteButton also renders on live_channel items
    rerender(
      <ItemDetailsModal
        itemId={30}
        initialDetails={{
          card: { id: 30, title: 'Live Sports', media_type: 'live_channel' },
          genres: [],
          stream_url: '/api/v1/stream/30',
        }}
        onClose={vi.fn()}
      />
    );
    expect(
      screen.getByRole('button', { name: 'Add Live Sports to favorites' })
    ).toHaveAttribute('aria-pressed', 'false');

    // External favorite events sync an open ItemDetailsModal's card & episodes
    const { emitFavoriteChanged } = await import('../../utils/favoriteEvents');
    rerender(
      <ItemDetailsModal
        itemId={10}
        initialDetails={mockShowDetails}
        onClose={vi.fn()}
      />
    );
    emitFavoriteChanged(10, true);
    emitFavoriteChanged(102, true);
    await waitFor(() => {
      expect(
        screen.getByRole('button', {
          name: 'Remove What We Do in the Shadows from favorites',
        })
      ).toHaveAttribute('aria-pressed', 'true');
      expect(
        screen.getByRole('button', { name: 'Remove The Lamp from favorites' })
      ).toHaveAttribute('aria-pressed', 'true');
    });
  });

  it('automatically calls api.autoEnrichItem(itemId, false) when opening a movie missing overview or real poster, updates synopsis & poster, and cancels cleanly on item switch', async () => {
    let resolveAutoEnrich!: (val: {
      status: 'updated' | 'unchanged' | 'skipped';
      details: ItemDetailsPayload;
    }) => void;

    const autoEnrichSpy = vi
      .spyOn(api as unknown as { autoEnrichItem: typeof api.autoEnrichItem }, 'autoEnrichItem')
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveAutoEnrich = resolve;
          })
      );

    const metadataUpdatedEvents: Event[] = [];
    const onMetadataUpdated = (e: Event) => metadataUpdatedEvents.push(e);
    window.addEventListener('kadr:metadata-updated', onMetadataUpdated);

    const unenrichedMovie: ItemDetailsPayload = {
      card: {
        id: 77,
        title: 'Arrival',
        media_type: 'movie',
        poster_url: '/api/v1/artwork/77/poster',
        poster_is_placeholder: true,
      },
      overview: undefined,
      genres: [],
      stream_url: '/api/v1/stream/77',
    };

    try {
      const { rerender } = render(
        <ItemDetailsModal
          itemId={77}
          initialDetails={unenrichedMovie}
          onClose={vi.fn()}
        />
      );

      await waitFor(() => {
        expect(autoEnrichSpy).toHaveBeenCalledWith(77, false);
        expect(screen.getByText('Fetching description & poster…')).toBeInTheDocument();
      });

      const enrichedDetails: ItemDetailsPayload = {
        card: {
          id: 77,
          title: 'Arrival',
          media_type: 'movie',
          poster_url: '/api/v1/artwork/77/poster?v=1700000123',
          poster_is_placeholder: false,
          release_year: 2016,
        },
        overview: 'A linguist works with the military to communicate with alien lifeforms.',
        genres: ['Sci-Fi', 'Drama'],
        director: 'Denis Villeneuve',
        stream_url: '/api/v1/stream/77',
      };

      resolveAutoEnrich({ status: 'updated', details: enrichedDetails });

      await waitFor(() => {
        expect(
          screen.getByText(
            'A linguist works with the military to communicate with alien lifeforms.'
          )
        ).toBeInTheDocument();
      });

      const posterImgs = screen
        .getAllByRole('img', { name: 'Arrival' })
        .filter((img) => img.getAttribute('src')?.includes('/poster'));
      expect(posterImgs.length).toBeGreaterThan(0);
      expect(posterImgs[0].getAttribute('src')).toContain('1700000123');
      expect(metadataUpdatedEvents.length).toBe(1);

      // Switching away while an autoEnrichItem request is in-flight must not leak "Fetching description & poster…" onto an ineligible item
      let resolveStale!: (val: {
        status: 'updated' | 'unchanged' | 'skipped';
        details: ItemDetailsPayload;
      }) => void;
      autoEnrichSpy.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveStale = resolve;
          })
      );

      rerender(
        <ItemDetailsModal
          itemId={78}
          initialDetails={{
            card: {
              id: 78,
              title: 'Sicario',
              media_type: 'movie',
              poster_is_placeholder: true,
            },
            overview: undefined,
            genres: [],
            stream_url: '/api/v1/stream/78',
          }}
          onClose={vi.fn()}
        />
      );

      await waitFor(() => {
        expect(screen.getByText('Fetching description & poster…')).toBeInTheDocument();
      });

      // Switch immediately to an ineligible live_channel item with no overview
      rerender(
        <ItemDetailsModal
          itemId={79}
          initialDetails={{
            card: { id: 79, title: 'Live Channel One', media_type: 'live_channel' },
            overview: undefined,
            genres: [],
            stream_url: '/api/v1/stream/79',
          }}
          onClose={vi.fn()}
        />
      );

      expect(screen.queryByText('Fetching description & poster…')).not.toBeInTheDocument();
      expect(screen.getByText('No overview available for this title.')).toBeInTheDocument();

      // Resolving the stale item 78 response must not overwrite item 79
      resolveStale({
        status: 'updated',
        details: {
          card: { id: 78, title: 'Sicario', media_type: 'movie' },
          overview: 'Stale Sicario synopsis',
          genres: ['Thriller'],
          stream_url: '/api/v1/stream/78',
        },
      });
      await waitFor(() => {
        expect(screen.getByRole('heading', { name: 'Live Channel One' })).toBeInTheDocument();
        expect(screen.queryByText('Stale Sicario synopsis')).not.toBeInTheDocument();
      });
    } finally {
      window.removeEventListener('kadr:metadata-updated', onMetadataUpdated);
    }
  });

  it('clicking Fetch Info calls api.autoEnrichItem(itemId, true) even for a non-admin standard user', async () => {
    const initialMissingPoster: ItemDetailsPayload = {
      card: {
        id: 88,
        title: 'Prisoners',
        media_type: 'movie',
        poster_url: '/api/v1/artwork/88/poster',
        poster_is_placeholder: true,
      },
      overview: undefined,
      genres: [],
      stream_url: '/api/v1/stream/88',
    };

    const autoEnrichSpy = vi
      .spyOn(api as unknown as { autoEnrichItem: typeof api.autoEnrichItem }, 'autoEnrichItem')
      .mockResolvedValueOnce({
        status: 'skipped',
        details: initialMissingPoster,
      })
      .mockResolvedValueOnce({
        status: 'updated',
        details: {
          ...initialMissingPoster,
          card: {
            ...initialMissingPoster.card,
            poster_url: '/api/v1/artwork/88/poster?v=1700000999',
            poster_is_placeholder: false,
          },
          overview: 'Keller Dover faces every parent’s worst nightmare.',
        },
      });

    render(
      <ItemDetailsModal
        itemId={88}
        initialDetails={initialMissingPoster}
        currentUser={{ id: 'std-1', username: 'viewer', role: 'standard' }}
        onClose={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(autoEnrichSpy).toHaveBeenCalledWith(88, false);
    });

    // Standard user should NOT see Edit Metadata / Identify, MUST see Fetch Info
    expect(screen.queryByRole('button', { name: /Edit Metadata/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Identify/i })).not.toBeInTheDocument();

    const fetchInfoBtn = await screen.findByRole('button', { name: /Fetch Info/i });
    fireEvent.click(fetchInfoBtn);

    await waitFor(() => {
      expect(autoEnrichSpy).toHaveBeenCalledWith(88, true);
      expect(
        screen.getByText('Keller Dover faces every parent’s worst nightmare.')
      ).toBeInTheDocument();
    });
  });

  it('adopts fresher overview and real poster from res.details even when autoEnrichItem returns status === "skipped"', async () => {
    const staleModalDetails: ItemDetailsPayload = {
      card: {
        id: 91,
        title: 'Dune',
        media_type: 'movie',
        poster_url: '/api/v1/artwork/91/poster',
        poster_is_placeholder: true,
      },
      overview: undefined,
      genres: [],
      stream_url: '/api/v1/stream/91',
    };

    const alreadyEnrichedOnServer: ItemDetailsPayload = {
      card: {
        id: 91,
        title: 'Dune',
        media_type: 'movie',
        poster_url: '/api/v1/artwork/91/poster?v=1700004321',
        poster_is_placeholder: false,
      },
      overview: 'Paul Atreides unites with Chani and the Fremen on Arrakis.',
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/91',
    };

    const autoEnrichSpy = vi
      .spyOn(api as unknown as { autoEnrichItem: typeof api.autoEnrichItem }, 'autoEnrichItem')
      .mockResolvedValueOnce({
        status: 'skipped',
        details: alreadyEnrichedOnServer,
      });

    const metadataEvents: Event[] = [];
    const onMetaUpdated = (e: Event) => metadataEvents.push(e);
    window.addEventListener('kadr:metadata-updated', onMetaUpdated);

    try {
      render(
        <ItemDetailsModal
          itemId={91}
          initialDetails={staleModalDetails}
          onClose={vi.fn()}
        />
      );

      await waitFor(() => {
        expect(autoEnrichSpy).toHaveBeenCalledWith(91, false);
        expect(
          screen.getByText('Paul Atreides unites with Chani and the Fremen on Arrakis.')
        ).toBeInTheDocument();
      });

      const posterImgs = screen
        .getAllByRole('img', { name: 'Dune' })
        .filter((img) => img.getAttribute('src')?.includes('/poster'));
      expect(posterImgs[0].getAttribute('src')).toContain('1700004321');
      expect(screen.queryByRole('button', { name: /Fetch Info/i })).not.toBeInTheDocument();
      expect(metadataEvents.length).toBe(1);
    } finally {
      window.removeEventListener('kadr:metadata-updated', onMetaUpdated);
    }
  });

  it('renders primary Play CTA as <a href="/watch/:playTargetId"> (resolving first unwatched episode on TV shows) and invokes onLibraryLocked on 403 LIBRARY_LOCKED', async () => {
    const onPlayItem = vi.fn();
    const onLibraryLocked = vi.fn();

    const showWithWatchedFirstEp: ItemDetailsPayload = {
      ...mockShowDetails,
      episodes: [
        {
          id: 101,
          title: 'Reunited',
          media_type: 'episode',
          season: 4,
          episode: 1,
          playback_progress: 1,
        },
        {
          id: 102,
          title: 'The Lamp',
          media_type: 'episode',
          season: 4,
          episode: 2,
          playback_progress: 0.3,
        },
      ],
    };

    const { unmount } = render(
      <ItemDetailsModal
        itemId={10}
        initialDetails={showWithWatchedFirstEp}
        onClose={vi.fn()}
        onPlayItem={onPlayItem}
      />
    );

    const primaryPlayLink = screen.getByRole('link', { name: /^Play$/i });
    expect(primaryPlayLink).toHaveAttribute('href', '/watch/102');
    fireEvent.click(primaryPlayLink);
    expect(onPlayItem).toHaveBeenCalledWith(102);
    unmount();

    vi.spyOn(api, 'getItemDetails').mockRejectedValueOnce(
      new ApiError(
        403,
        'LIBRARY_LOCKED',
        { code: 'LIBRARY_LOCKED', library_id: 'priv-vault' },
        'LIBRARY_LOCKED'
      )
    );
    vi.spyOn(api, 'getSubtitles').mockResolvedValueOnce([]);

    render(
      <ItemDetailsModal
        itemId={555}
        onClose={vi.fn()}
        onLibraryLocked={onLibraryLocked}
      />
    );

    await waitFor(() => {
      expect(onLibraryLocked).toHaveBeenCalledWith('priv-vault');
    });
  });
});


