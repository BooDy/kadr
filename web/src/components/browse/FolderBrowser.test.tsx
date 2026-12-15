import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor, act } from '@testing-library/react';
import { FolderBrowser } from './FolderBrowser';
import { api } from '../../api/client';
import type { LibraryFolderResponse } from '../../types';

describe('FolderBrowser Component', () => {
  const mockLibraryId = 'lib-movies-1';
  const mockOnPlayItem = vi.fn();

  const mockRootResponse: LibraryFolderResponse = {
    library_id: 'lib-movies-1',
    library_name: 'Movies Library',
    current_path: '',
    parent_path: null,
    breadcrumbs: [
      { name: 'Root', path: '' },
    ],
    directories: [
      { name: 'Action', path: 'Action', item_count: 5 },
      { name: 'Sci-Fi', path: 'Sci-Fi', item_count: 12 },
    ],
    items: [
      {
        id: 101,
        title: 'Inception',
        subtitle: 'Your mind is the scene of the crime',
        poster_url: 'https://images.example.com/inception.jpg',
        media_type: 'movie',
        release_year: 2010,
        rating: 8.8,
        badge: '4K',
        playback_progress: 0.5,
      },
      {
        id: 102,
        title: 'The Matrix',
        subtitle: 'Welcome to the Real World',
        poster_url: '',
        media_type: 'movie',
        release_year: 1999,
        rating: 8.7,
      },
    ],
  };

  const mockSubfolderResponse: LibraryFolderResponse = {
    library_id: 'lib-movies-1',
    library_name: 'Movies Library',
    current_path: 'Sci-Fi',
    parent_path: '',
    breadcrumbs: [
      { name: 'Root', path: '' },
      { name: 'Sci-Fi', path: 'Sci-Fi' },
    ],
    directories: [
      { name: 'Cyberpunk', path: 'Sci-Fi/Cyberpunk', item_count: 3 },
    ],
    items: [
      {
        id: 103,
        title: 'Blade Runner 2049',
        subtitle: 'There are still pages left in your story',
        poster_url: 'https://images.example.com/br2049.jpg',
        media_type: 'movie',
        release_year: 2017,
        rating: 8.0,
        badge: 'HDR',
      },
    ],
  };

  const mockEmptyResponse: LibraryFolderResponse = {
    library_id: 'lib-movies-1',
    library_name: 'Movies Library',
    current_path: 'EmptyFolder',
    parent_path: '',
    breadcrumbs: [
      { name: 'Root', path: '' },
      { name: 'EmptyFolder', path: 'EmptyFolder' },
    ],
    directories: [],
    items: [],
  };

  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.clearAllMocks();
  });

  afterEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    vi.restoreAllMocks();
  });

  it('renders breadcrumbs and directory cards when browsing root', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockRootResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    // Verify loading indicator is present or api is called
    expect(api.getLibraryFolders).toHaveBeenCalledWith(mockLibraryId, '');

    // Wait for directories and breadcrumbs to load
    await waitFor(() => {
      expect(screen.getByText('Root')).toBeInTheDocument();
      expect(screen.getByText('Action')).toBeInTheDocument();
      expect(screen.getByText('Sci-Fi')).toBeInTheDocument();
    });

    // Check item counts
    expect(screen.getByText('5 items')).toBeInTheDocument();
    expect(screen.getByText('12 items')).toBeInTheDocument();

    // In root, "Up one level" button should not be rendered
    expect(screen.queryByRole('button', { name: /up one level/i })).not.toBeInTheDocument();
  });

  it('clicking a directory card calls api.getLibraryFolders with subpath and updates breadcrumbs', async () => {
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders')
      .mockResolvedValueOnce(mockRootResponse)
      .mockResolvedValueOnce(mockSubfolderResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('Sci-Fi')).toBeInTheDocument();
    });

    // Click Sci-Fi directory card
    fireEvent.click(screen.getByText('Sci-Fi'));

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenCalledWith(mockLibraryId, 'Sci-Fi');
      expect(screen.getByText('Cyberpunk')).toBeInTheDocument();
      expect(screen.getByText('Blade Runner 2049')).toBeInTheDocument();
    });

    // Should now show "Up one level" button
    expect(screen.getByRole('button', { name: /up one level/i })).toBeInTheDocument();
  });

  it('clicking "Up one level" navigates back to parent folder', async () => {
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders')
      .mockResolvedValueOnce(mockSubfolderResponse)
      .mockResolvedValueOnce(mockRootResponse);

    // Initial render in subfolder
    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('Cyberpunk')).toBeInTheDocument();
    });

    const upButton = screen.getByRole('button', { name: /up one level/i });
    expect(upButton).toBeInTheDocument();

    fireEvent.click(upButton);

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenLastCalledWith(mockLibraryId, '');
      expect(screen.getByText('Action')).toBeInTheDocument();
    });
  });

  it('renders media cards with title, rating/badge, and progress', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockRootResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('Inception')).toBeInTheDocument();
      expect(screen.getByText('The Matrix')).toBeInTheDocument();
    });

    // Check badge and release years
    expect(screen.getByText('4K')).toBeInTheDocument();
    expect(screen.getByText(/2010/)).toBeInTheDocument();
    expect(screen.getByText(/1999/)).toBeInTheDocument();

    // Check rating
    expect(screen.getByText(/8.8/)).toBeInTheDocument();
  });

  it('clicking a media card opens ItemDetailsModal; clicking play calls onPlayItem', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockRootResponse);
    vi.spyOn(api, 'getItemDetails').mockResolvedValueOnce({
      card: mockRootResponse.items[0],
      genres: ['Sci-Fi', 'Action'],
      duration_seconds: 8880,
      stream_url: '/api/v1/stream/101',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValueOnce([]);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('Inception')).toBeInTheDocument();
    });

    // Clicking the play CTA link on the poster calls onPlayItem directly
    const playLinks = screen.getAllByRole('link', { name: /^Play /i });
    expect(playLinks.length).toBeGreaterThan(0);
    expect(playLinks[0]).toHaveAttribute('href', '/watch/101');
    fireEvent.click(playLinks[0]);

    expect(mockOnPlayItem).toHaveBeenCalledWith(101);

    // Indexed media card exposes <a href="/items/101">
    expect(screen.getByRole('link', { name: 'Inception' })).toHaveAttribute(
      'href',
      '/items/101'
    );

    // Clicking the media card opens details modal
    fireEvent.click(screen.getByText('Inception'));

    await waitFor(() => {
      expect(api.getItemDetails).toHaveBeenCalledWith(101);
    });
  });

  it('empty state notice when a directory has no subfolders and no media items', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockEmptyResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('This folder is empty')).toBeInTheDocument();
    });

    // Verify directories and media cards sections are empty
    expect(screen.queryByText('Action')).not.toBeInTheDocument();
    expect(screen.queryByText('Inception')).not.toBeInTheDocument();
  });

  it('error state handling when API fails with button to return to root', async () => {
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders')
      .mockRejectedValueOnce(new Error('Network connection lost'))
      .mockResolvedValueOnce(mockRootResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText(/Network connection lost/i)).toBeInTheDocument();
    });

    // "Back to Root" button should be visible
    const backToRootBtn = screen.getByRole('button', { name: /back to root/i });
    expect(backToRootBtn).toBeInTheDocument();

    // Clicking Back to Root resets path and re-fetches
    fireEvent.click(backToRootBtn);

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenLastCalledWith(mockLibraryId, '');
      expect(screen.getByText('Action')).toBeInTheDocument();
    });
  });

  it('resets currentPath to root when libraryId prop changes', async () => {
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders')
      .mockResolvedValueOnce(mockRootResponse)
      .mockResolvedValueOnce(mockSubfolderResponse)
      .mockResolvedValueOnce({
        ...mockRootResponse,
        library_id: 'lib-shows-2',
        library_name: 'TV Shows',
      });

    const { rerender } = render(
      <FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />
    );

    await waitFor(() => {
      expect(screen.getByText('Sci-Fi')).toBeInTheDocument();
    });

    // Navigate to subfolder
    fireEvent.click(screen.getByText('Sci-Fi'));

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenCalledWith(mockLibraryId, 'Sci-Fi');
      expect(screen.getByText('Cyberpunk')).toBeInTheDocument();
    });

    // Change libraryId prop
    rerender(<FolderBrowser libraryId="lib-shows-2" onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenLastCalledWith('lib-shows-2', '');
    });
  });

  it('renders dynamic thumbnail endpoint for unindexed synthetic media card', async () => {
    const mockThumbnailResponse: LibraryFolderResponse = {
      library_id: 'lib-movies-1',
      library_name: 'Movies Library',
      current_path: '',
      parent_path: null,
      breadcrumbs: [{ name: 'Root', path: '' }],
      directories: [],
      items: [
        {
          id: 201,
          title: 'clip',
          poster_url: '/api/v1/libraries/lib-movies-1/thumbnail?path=clip.mp4',
          media_type: 'video',
        },
      ],
    };

    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockThumbnailResponse);

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      const img = screen.getByRole('img', { name: 'clip' });
      expect(img).toBeInTheDocument();
      expect(img).toHaveAttribute('src', '/api/v1/libraries/lib-movies-1/thumbnail?path=clip.mp4');
      expect(img).toHaveAttribute('alt', 'clip');
    });
  });

  it('gracefully degrades to Film icon placeholder on thumbnail error while preserving interactions and play button', async () => {
    const mockThumbnailResponse: LibraryFolderResponse = {
      library_id: 'lib-movies-1',
      library_name: 'Movies Library',
      current_path: '',
      parent_path: null,
      breadcrumbs: [{ name: 'Root', path: '' }],
      directories: [],
      items: [
        {
          id: 201,
          title: 'clip',
          poster_url: '/api/v1/libraries/lib-movies-1/thumbnail?path=clip.mp4',
          media_type: 'video',
        },
      ],
    };

    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockThumbnailResponse);
    vi.spyOn(api, 'getItemDetails').mockResolvedValueOnce({
      card: mockThumbnailResponse.items[0],
      genres: [],
      stream_url: '/api/v1/stream/201',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValueOnce([]);

    const { container } = render(
      <FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />
    );

    // Initial render displays the thumbnail image
    const img = await screen.findByRole('img', { name: 'clip' });
    expect(img).toBeInTheDocument();
    expect(img).toHaveAttribute('src', '/api/v1/libraries/lib-movies-1/thumbnail?path=clip.mp4');

    // Trigger image error
    fireEvent.error(img);

    // The image should no longer be present
    expect(screen.queryByRole('img', { name: 'clip' })).not.toBeInTheDocument();

    // Film icon placeholder is displayed
    const filmIcon = container.querySelector('svg.lucide-film');
    expect(filmIcon).toBeInTheDocument();

    // Title is still visible (rendered in fallback placeholder and card footer)
    const titleElements = screen.getAllByText('clip');
    expect(titleElements.length).toBeGreaterThanOrEqual(1);

    // Indexed card (id: 201) exposes <a href="/items/201"> and Play action <a href="/watch/201">
    expect(screen.getByRole('link', { name: 'clip' })).toHaveAttribute(
      'href',
      '/items/201'
    );
    const playLink = screen.getByRole('link', { name: 'Play clip' });
    expect(playLink).toHaveAttribute('href', '/watch/201');
    fireEvent.click(playLink);
    expect(mockOnPlayItem).toHaveBeenCalledWith(201);

    // Card click interaction still opens item details modal
    fireEvent.click(titleElements[0]);
    await waitFor(() => {
      expect(api.getItemDetails).toHaveBeenCalledWith(201);
    });
  });

  it('renders Images section and launches ImageViewerModal when clicking image or Start Slideshow', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValue({
      library_id: 'lib-1',
      library_name: 'Mixed Library',
      current_path: 'vacation',
      parent_path: null,
      breadcrumbs: [{ name: 'vacation', path: 'vacation' }],
      directories: [],
      items: [],
      images: [
        { name: 'beach.jpg', path: 'vacation/beach.jpg', url: '/api/v1/libraries/lib-1/image?path=beach.jpg', size_bytes: 1024 },
        { name: 'sunset.png', path: 'vacation/sunset.png', url: '/api/v1/libraries/lib-1/image?path=sunset.png', size_bytes: 2048 },
      ],
    });

    render(<FolderBrowser libraryId="lib-1" onPlayItem={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText('Images (2)')).toBeInTheDocument();
      expect(screen.getByText('beach.jpg')).toBeInTheDocument();
      expect(screen.getByText('sunset.png')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /start slideshow/i })).toBeInTheDocument();
      expect(screen.queryByText('This folder is empty')).not.toBeInTheDocument();
    });

    // Click "Start Slideshow" opens viewer
    fireEvent.click(screen.getByRole('button', { name: /start slideshow/i }));
    expect(screen.getByRole('dialog', { name: /image viewer/i })).toBeInTheDocument();
    expect(screen.getByText('Slideshow (4s)')).toBeInTheDocument();

    // Close viewer
    fireEvent.click(screen.getByRole('button', { name: /close image viewer/i }));
    expect(screen.queryByRole('dialog', { name: /image viewer/i })).not.toBeInTheDocument();

    // Click individual image opens viewer at that image
    fireEvent.click(screen.getByText('sunset.png'));
    expect(screen.getByRole('dialog', { name: /image viewer/i })).toBeInTheDocument();
    expect(screen.getByText('2 / 2')).toBeInTheDocument();

    // Close viewer and test keyboard activation
    fireEvent.click(screen.getByRole('button', { name: /close image viewer/i }));
    expect(screen.queryByRole('dialog', { name: /image viewer/i })).not.toBeInTheDocument();

    fireEvent.keyDown(screen.getByText('beach.jpg'), { key: 'Enter' });
    expect(screen.getByRole('dialog', { name: /image viewer/i })).toBeInTheDocument();
    expect(screen.getByText('1 / 2')).toBeInTheDocument();
  });

  it('loads initialPath on mount when provided', async () => {
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce({
      ...mockSubfolderResponse,
      current_path: 'Sci-Fi/Inception (2010)',
      breadcrumbs: [
        { name: 'Root', path: '' },
        { name: 'Sci-Fi', path: 'Sci-Fi' },
        { name: 'Inception (2010)', path: 'Sci-Fi/Inception (2010)' },
      ],
    });

    render(
      <FolderBrowser
        libraryId={mockLibraryId}
        initialPath="Sci-Fi/Inception (2010)"
        onPlayItem={mockOnPlayItem}
      />
    );

    expect(getFoldersSpy).toHaveBeenCalledWith(mockLibraryId, 'Sci-Fi/Inception (2010)');
    await waitFor(() => {
      expect(screen.getByText('Inception (2010)')).toBeInTheDocument();
    });
  });

  it('handles child ItemDetailsModal onNavigateToFolder: internal when library matches, callback when different', async () => {
    const onNavigateToFolder = vi.fn();
    const getFoldersSpy = vi.spyOn(api, 'getLibraryFolders')
      .mockResolvedValueOnce(mockRootResponse)
      .mockResolvedValueOnce(mockSubfolderResponse);

    vi.spyOn(api, 'getItemDetails').mockResolvedValueOnce({
      card: mockRootResponse.items[0],
      genres: ['Sci-Fi'],
      stream_url: '/api/v1/stream/101',
      library_id: mockLibraryId,
      folder_path: 'Sci-Fi',
    });
    vi.spyOn(api, 'getSubtitles').mockResolvedValueOnce([]);

    render(
      <FolderBrowser
        libraryId={mockLibraryId}
        onPlayItem={mockOnPlayItem}
        onNavigateToFolder={onNavigateToFolder}
      />
    );

    await waitFor(() => {
      expect(screen.getByText('Inception')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('Inception'));

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /browse folder/i })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /browse folder/i }));

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenCalledWith(mockLibraryId, 'Sci-Fi');
    });
    expect(onNavigateToFolder).not.toHaveBeenCalled();
  });

  it('opens AddToPlaylistModal when clicking Add Folder to Playlist', async () => {
    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce(mockSubfolderResponse);
    const getPlaylistsSpy = vi.spyOn(api, 'getPlaylists').mockResolvedValueOnce({ playlists: [] });

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    await waitFor(() => {
      expect(screen.getByText('Blade Runner 2049')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Add Folder to Playlist/i }));

    await waitFor(() => {
      expect(getPlaylistsSpy).toHaveBeenCalledWith(undefined);
      expect(screen.getByRole('dialog', { name: /Add Sci-Fi to playlist/i })).toBeInTheDocument();
    });
  });

  it('queues autoEnrichBatch on folder load and silently refreshes folder items on kadr:metadata-updated, resetting failed poster images on ?v= updates', async () => {
    const initialFolder: LibraryFolderResponse = {
      library_id: mockLibraryId,
      library_name: 'Movies Library',
      current_path: '',
      parent_path: null,
      breadcrumbs: [{ name: 'Root', path: '' }],
      directories: [],
      items: [
        {
          id: 501,
          title: 'Arrival',
          media_type: 'movie',
          poster_url: '/api/v1/artwork/501/poster',
          poster_is_placeholder: true,
        },
      ],
    };

    const getFoldersSpy = vi
      .spyOn(api, 'getLibraryFolders')
      .mockResolvedValueOnce(initialFolder)
      .mockResolvedValueOnce({
        ...initialFolder,
        items: [
          {
            id: 501,
            title: 'Arrival',
            media_type: 'movie',
            poster_url: '/api/v1/artwork/501/poster?v=1700000888',
            poster_is_placeholder: false,
          },
        ],
      });

    const batchSpy = vi.spyOn(api, 'autoEnrichBatch').mockResolvedValue({ queued: 1 });

    render(<FolderBrowser libraryId={mockLibraryId} onPlayItem={mockOnPlayItem} />);

    const img = await screen.findByRole('img', { name: 'Arrival' });
    await waitFor(() => {
      expect(batchSpy).toHaveBeenCalledWith([501]);
    });

    // Simulate initial broken image -> fallback icon
    fireEvent.error(img);
    expect(screen.queryByRole('img', { name: 'Arrival' })).not.toBeInTheDocument();

    // Dispatch kadr:metadata-updated -> silent refresh updates poster URL and resets imageFailed
    act(() => {
      window.dispatchEvent(new CustomEvent('kadr:metadata-updated'));
    });

    await waitFor(() => {
      expect(getFoldersSpy).toHaveBeenCalledTimes(2);
      const refreshedImg = screen.getByRole('img', { name: 'Arrival' });
      expect(refreshedImg).toHaveAttribute(
        'src',
        '/api/v1/artwork/501/poster?v=1700000888'
      );
    });
  });

  it('normalizes folder image URLs and unindexed video thumbnail URLs via api.appendMediaAuthParams', async () => {
    api.setToken('jwt-folder-1');
    api.storeUnlockToken('lib-priv', 'unlock-priv-1');
    const appendSpy = vi.spyOn(api, 'appendMediaAuthParams');

    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce({
      library_id: 'lib-priv',
      library_name: 'Private Vault',
      current_path: 'vacation',
      parent_path: null,
      breadcrumbs: [{ name: 'vacation', path: 'vacation' }],
      directories: [],
      items: [
        {
          id: 301,
          title: 'clip',
          poster_url: '/api/v1/libraries/lib-priv/thumbnail?path=clip.mp4',
          media_type: 'video',
        },
      ],
      images: [
        {
          name: 'beach.jpg',
          path: 'vacation/beach.jpg',
          url: '/api/v1/libraries/lib-priv/image?path=beach.jpg',
          size_bytes: 1024,
        },
      ],
    });

    render(<FolderBrowser libraryId="lib-priv" onPlayItem={vi.fn()} />);

    const thumbImg = await screen.findByRole('img', { name: 'clip' });
    expect(thumbImg).toHaveAttribute(
      'src',
      '/api/v1/libraries/lib-priv/thumbnail?path=clip.mp4&token=jwt-folder-1&unlocked=unlock-priv-1'
    );

    const galleryImg = screen.getByRole('img', { name: 'beach.jpg' });
    expect(galleryImg).toHaveAttribute(
      'src',
      '/api/v1/libraries/lib-priv/image?path=beach.jpg&token=jwt-folder-1&unlocked=unlock-priv-1'
    );
    expect(appendSpy).toHaveBeenCalledWith('/api/v1/libraries/lib-priv/image?path=beach.jpg');

    // Opening ImageViewerModal also receives auth-appended image URLs
    fireEvent.click(screen.getByText('beach.jpg'));
    const viewerDialog = screen.getByRole('dialog', { name: /image viewer/i });
    const modalImg = viewerDialog.querySelector('img');
    expect(modalImg).toHaveAttribute(
      'src',
      '/api/v1/libraries/lib-priv/image?path=beach.jpg&token=jwt-folder-1&unlocked=unlock-priv-1'
    );
  });

  it('paginates large folder media lists at FOLDER_PAGE_SIZE = 48 (48 items on page 1, 7 items on page 2) and falls back to <button> for unindexed items (id <= 0)', async () => {
    const fiftyFiveItems = Array.from({ length: 55 }, (_, idx) => ({
      id: idx === 0 ? 0 : 200 + idx,
      title: `Folder Clip ${idx + 1}`,
      media_type: 'movie',
    }));

    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce({
      library_id: mockLibraryId,
      library_name: 'Movies Library',
      current_path: 'Archive',
      parent_path: '',
      breadcrumbs: [
        { name: 'Root', path: '' },
        { name: 'Archive', path: 'Archive' },
      ],
      directories: [],
      items: fiftyFiveItems,
    });

    const onFolderStateChange = vi.fn();

    render(
      <FolderBrowser
        libraryId={mockLibraryId}
        initialPath="Archive"
        onPlayItem={mockOnPlayItem}
        onFolderStateChange={onFolderStateChange}
        getPageHref={(folder, p) =>
          `/libraries/${mockLibraryId}?view=folders&folder=${encodeURIComponent(folder)}${
            p > 1 ? `&page=${p}` : ''
          }`
        }
      />
    );

    await waitFor(() => {
      expect(screen.getByText('Media (55)')).toBeInTheDocument();
    });

    // Unindexed item (id: 0) uses button fallback instead of /items/0 link
    expect(screen.queryByRole('link', { name: 'Folder Clip 1' })).toBeNull();
    expect(
      screen.getByRole('button', { name: 'Play Folder Clip 1' })
    ).toBeInTheDocument();

    // Indexed item (id: 201) uses <a href="/items/201"> and <a href="/watch/201">
    expect(screen.getByRole('link', { name: 'Folder Clip 2' })).toHaveAttribute(
      'href',
      '/items/201'
    );
    expect(
      screen.getByRole('link', { name: 'Play Folder Clip 2' })
    ).toHaveAttribute('href', '/watch/201');

    // Page 1 shows items 1..48
    expect(screen.getByText('Showing 1–48 of 55 items')).toBeInTheDocument();
    expect(screen.getByText('Folder Clip 48')).toBeInTheDocument();
    expect(screen.queryByText('Folder Clip 49')).toBeNull();

    // Switch to Page 2 -> shows remaining 7 items (49..55)
    const page2Link = screen.getByRole('link', { name: 'Page 2' });
    expect(page2Link).toHaveAttribute(
      'href',
      '/libraries/lib-movies-1?view=folders&folder=Archive&page=2'
    );
    fireEvent.click(page2Link);

    await waitFor(() => {
      expect(screen.getByText('Showing 49–55 of 55 items')).toBeInTheDocument();
    });
    expect(screen.queryByText('Folder Clip 48')).toBeNull();
    expect(screen.getByText('Folder Clip 49')).toBeInTheDocument();
    expect(screen.getByText('Folder Clip 55')).toBeInTheDocument();
    expect(onFolderStateChange).toHaveBeenCalledWith('Archive', 2);
  });

  it('clamps out-of-range page={9} down to maxPages with { replace: true } when folder media loads', async () => {
    const fiftyFiveItems = Array.from({ length: 55 }, (_, idx) => ({
      id: 201 + idx,
      title: `Folder Clip ${idx + 1}`,
      media_type: 'movie',
    }));

    vi.spyOn(api, 'getLibraryFolders').mockResolvedValueOnce({
      library_id: mockLibraryId,
      library_name: 'Movies Library',
      current_path: 'Archive',
      parent_path: '',
      breadcrumbs: [
        { name: 'Root', path: '' },
        { name: 'Archive', path: 'Archive' },
      ],
      directories: [],
      items: fiftyFiveItems,
    });

    const onFolderStateChange = vi.fn();

    render(
      <FolderBrowser
        libraryId={mockLibraryId}
        initialPath="Archive"
        page={9}
        onPlayItem={mockOnPlayItem}
        onFolderStateChange={onFolderStateChange}
      />
    );

    await waitFor(() => {
      expect(onFolderStateChange).toHaveBeenCalledWith('Archive', 2, {
        replace: true,
      });
      expect(screen.getByText('Showing 49–55 of 55 items')).toBeInTheDocument();
    });
  });
});


