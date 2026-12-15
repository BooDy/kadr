import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { GridWidget } from './GridWidget';
import { api } from '../../api/client';
import type { CardViewModel } from '../../types';

function makeItems(startId: number, count: number, prefix = 'Movie'): CardViewModel[] {
  return Array.from({ length: count }, (_, idx) => ({
    id: startId + idx,
    title: `${prefix} ${startId + idx}`,
    media_type: 'movie',
    release_year: 2024,
    is_favorite: false,
  }));
}

describe('GridWidget', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('renders semantic <a href="/items/:id"> cards without nested <button> inside <a>, calling onSelectItem on plain left-click and letting modifier clicks pass through', () => {
    const onSelectItem = vi.fn();
    const items = makeItems(101, 2);

    const { container } = render(
      <GridWidget
        title="Popular Movies"
        items={items}
        totalCount={2}
        onSelectItem={onSelectItem}
      />
    );

    const firstLink = screen.getByRole('link', { name: 'Movie 101' });
    expect(firstLink).toHaveAttribute('href', '/items/101');
    expect(screen.getByRole('link', { name: 'Movie 102' })).toHaveAttribute(
      'href',
      '/items/102'
    );

    // HTML5 validity: zero <button> descendants inside any <a>
    const anchors = container.querySelectorAll('a');
    expect(anchors.length).toBeGreaterThanOrEqual(2);
    for (const anchor of anchors) {
      expect(anchor.querySelector('button')).toBeNull();
    }

    // Plain left-click calls onSelectItem and prevents default navigation
    const plainClickEvent = new MouseEvent('click', {
      bubbles: true,
      cancelable: true,
      button: 0,
    });
    firstLink.dispatchEvent(plainClickEvent);
    expect(plainClickEvent.defaultPrevented).toBe(true);
    expect(onSelectItem).toHaveBeenCalledTimes(1);
    expect(onSelectItem).toHaveBeenCalledWith(items[0]);

    // Modifier click (Ctrl+Click) does NOT prevent default and does NOT invoke onSelectItem
    const ctrlClickEvent = new MouseEvent('click', {
      bubbles: true,
      cancelable: true,
      button: 0,
      ctrlKey: true,
    });
    firstLink.dispatchEvent(ctrlClickEvent);
    expect(ctrlClickEvent.defaultPrevented).toBe(false);
    expect(onSelectItem).toHaveBeenCalledTimes(1);
  });

  it('renders numbered <PaginationBar /> when totalCount={60} and pageSize={24}, and replaces page 1 items with page 2 items', async () => {
    const page1Items = makeItems(1, 24, 'PageOne');
    const page2Items = makeItems(25, 24, 'PageTwo');
    const onPageChange = vi.fn();

    const getPageSpy = vi
      .spyOn(api, 'getWidgetDataPage')
      .mockResolvedValueOnce({
        widget_id: 'movies_grid',
        items: page2Items,
        total_count: 60,
        next_cursor: '48',
      });

    render(
      <GridWidget
        title="All Movies"
        widgetId="movies_grid"
        screenId="movies"
        targetDevice="web"
        items={page1Items}
        totalCount={60}
        pageSize={24}
        onPageChange={onPageChange}
        getPageHref={(p) => (p > 1 ? `/libraries/movies?page=${p}` : '/libraries/movies')}
        onSelectItem={vi.fn()}
      />
    );

    const legacyLoadLabel = ['Load', 'More'].join(' ');
    expect(screen.queryByRole('button', { name: new RegExp(legacyLoadLabel, 'i') })).toBeNull();

    const nav = screen.getByRole('navigation', { name: 'Pagination' });
    expect(nav).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Page 1' })).toHaveAttribute(
      'aria-current',
      'page'
    );
    const page2Link = screen.getByRole('link', { name: 'Page 2' });
    expect(page2Link).toHaveAttribute('href', '/libraries/movies?page=2');
    expect(screen.getByRole('link', { name: 'Page 3' })).toHaveAttribute(
      'href',
      '/libraries/movies?page=3'
    );

    expect(screen.getByText('PageOne 1')).toBeInTheDocument();

    fireEvent.click(page2Link);

    await waitFor(() => {
      expect(getPageSpy).toHaveBeenCalledWith(
        'movies_grid',
        1,
        24,
        undefined,
        'movies',
        'web'
      );
      expect(screen.getByText('PageTwo 25')).toBeInTheDocument();
    });

    // Single-page slice replacement: Page 1 items are replaced, not accumulated
    expect(screen.queryByText('PageOne 1')).toBeNull();
    expect(onPageChange).toHaveBeenCalledWith(2);
    expect(screen.getByText('Showing 25–48 of 60 items')).toBeInTheDocument();
  });

  it('fetches page index 2 (offset 48) immediately when mounted with page={3}', async () => {
    const page1Hydrated = makeItems(1, 24, 'Hydrated');
    const page3Items = makeItems(49, 12, 'PageThree');

    const getPageSpy = vi
      .spyOn(api, 'getWidgetDataPage')
      .mockResolvedValueOnce({
        widget_id: 'movies_grid',
        items: page3Items,
        total_count: 60,
      });

    render(
      <GridWidget
        title="All Movies"
        widgetId="movies_grid"
        screenId="movies"
        targetDevice="web"
        items={page1Hydrated}
        totalCount={60}
        page={3}
        pageSize={24}
        onSelectItem={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(getPageSpy).toHaveBeenCalledWith(
        'movies_grid',
        2,
        24,
        undefined,
        'movies',
        'web'
      );
      expect(screen.getByText('PageThree 49')).toBeInTheDocument();
    });

    expect(screen.queryByText('Hydrated 1')).toBeNull();
    expect(screen.getByText('Showing 49–60 of 60 items')).toBeInTheDocument();
  });

  it('clamps out-of-range page={5} down to maxPages with { replace: true }', async () => {
    const page2Items = makeItems(25, 6, 'PageTwo');
    const onPageChange = vi.fn();

    vi.spyOn(api, 'getWidgetDataPage')
      .mockResolvedValueOnce({
        widget_id: 'movies_grid',
        items: [],
        total_count: 30,
      })
      .mockResolvedValueOnce({
        widget_id: 'movies_grid',
        items: page2Items,
        total_count: 30,
      });

    render(
      <GridWidget
        title="All Movies"
        widgetId="movies_grid"
        screenId="movies"
        targetDevice="web"
        totalCount={30}
        page={5}
        pageSize={24}
        onPageChange={onPageChange}
        onSelectItem={vi.fn()}
      />
    );

    await waitFor(() => {
      expect(onPageChange).toHaveBeenCalledWith(2, { replace: true });
    });
  });
});
