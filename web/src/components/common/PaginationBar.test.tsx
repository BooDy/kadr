import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent } from '@testing-library/react';
import { PaginationBar, buildPaginationTokens } from './PaginationBar';
import { resetHistoryTrackingForTests } from '../../router/history';

describe('buildPaginationTokens', () => {
  it('returns all page numbers when totalPages <= 7', () => {
    expect(buildPaginationTokens(1, 5)).toEqual([1, 2, 3, 4, 5]);
    expect(buildPaginationTokens(4, 7)).toEqual([1, 2, 3, 4, 5, 6, 7]);
  });

  it('builds trailing ellipsis window near start', () => {
    expect(buildPaginationTokens(2, 20)).toEqual([1, 2, 3, 4, 5, 'ellipsis', 20]);
    expect(buildPaginationTokens(4, 20)).toEqual([1, 2, 3, 4, 5, 'ellipsis', 20]);
  });

  it('builds dual ellipsis window in the middle', () => {
    expect(buildPaginationTokens(10, 20)).toEqual([
      1,
      'ellipsis',
      9,
      10,
      11,
      'ellipsis',
      20,
    ]);
  });

  it('builds leading ellipsis window near the end', () => {
    expect(buildPaginationTokens(17, 20)).toEqual([
      1,
      'ellipsis',
      16,
      17,
      18,
      19,
      20,
    ]);
    expect(buildPaginationTokens(20, 20)).toEqual([
      1,
      'ellipsis',
      16,
      17,
      18,
      19,
      20,
    ]);
  });
});

describe('<PaginationBar />', () => {
  beforeEach(() => {
    window.history.replaceState(null, '', '/');
    resetHistoryTrackingForTests();
  });

  it('returns null when totalItems <= pageSize (totalPages <= 1)', () => {
    const { container, rerender } = render(
      <PaginationBar
        currentPage={1}
        totalItems={0}
        pageSize={24}
        onPageChange={vi.fn()}
      />
    );
    expect(container).toBeEmptyDOMElement();

    rerender(
      <PaginationBar
        currentPage={1}
        totalItems={24}
        pageSize={24}
        onPageChange={vi.fn()}
      />
    );
    expect(container).toBeEmptyDOMElement();
  });

  it('renders range caption, marks active page with aria-current="page", disables boundary controls, and invokes onPageChange', () => {
    const onPageChange = vi.fn();

    const { rerender } = render(
      <PaginationBar
        currentPage={2}
        totalItems={120}
        pageSize={24}
        onPageChange={onPageChange}
      />
    );

    expect(screen.getByText('Showing 25–48 of 120 items')).toBeInTheDocument();
    expect(screen.getByRole('navigation', { name: 'Pagination' })).toBeInTheDocument();

    const activeBtn = screen.getByRole('button', { name: /Page 2|^2$/i });
    expect(activeBtn).toHaveAttribute('aria-current', 'page');

    const prevBtn = screen.getByRole('button', { name: 'Previous page' });
    const nextBtn = screen.getByRole('button', { name: 'Next page' });
    expect(prevBtn).not.toBeDisabled();
    expect(nextBtn).not.toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: /Page 3|^3$/i }));
    expect(onPageChange).toHaveBeenCalledWith(3);

    fireEvent.click(prevBtn);
    expect(onPageChange).toHaveBeenCalledWith(1);

    fireEvent.click(nextBtn);
    expect(onPageChange).toHaveBeenCalledWith(3);

    // Boundary page 1 disables Previous page
    rerender(
      <PaginationBar
        currentPage={1}
        totalItems={120}
        pageSize={24}
        onPageChange={onPageChange}
      />
    );
    expect(screen.getByRole('button', { name: 'Previous page' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Next page' })).not.toBeDisabled();

    // Boundary last page disables Next page
    rerender(
      <PaginationBar
        currentPage={5}
        totalItems={120}
        pageSize={24}
        onPageChange={onPageChange}
      />
    );
    expect(screen.getByRole('button', { name: 'Previous page' })).not.toBeDisabled();
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();
  });

  it('renders real <a href="..."> links when getPageHref is supplied and calls onPageChange on plain click', () => {
    const onPageChange = vi.fn();
    render(
      <PaginationBar
        currentPage={2}
        totalItems={120}
        pageSize={24}
        onPageChange={onPageChange}
        getPageHref={(p) => (p <= 1 ? '/favorites' : `/favorites?page=${p}`)}
      />
    );

    const page3Link = screen.getByRole('link', { name: /Page 3|^3$/i });
    expect(page3Link).toHaveAttribute('href', '/favorites?page=3');

    const prevLink = screen.getByRole('link', { name: 'Previous page' });
    expect(prevLink).toHaveAttribute('href', '/favorites');

    const nextLink = screen.getByRole('link', { name: 'Next page' });
    expect(nextLink).toHaveAttribute('href', '/favorites?page=3');

    fireEvent.click(page3Link);
    expect(onPageChange).toHaveBeenCalledWith(3);
    expect(window.location.pathname + window.location.search).toBe('/favorites?page=3');
  });

  it('does NOT call onPageChange or preventDefault on modifier clicks (ctrlKey) or middle-click (button: 1) when getPageHref is supplied', () => {
    window.history.replaceState(null, '', '/favorites?page=2');
    resetHistoryTrackingForTests();

    const onPageChange = vi.fn();
    render(
      <PaginationBar
        currentPage={2}
        totalItems={120}
        pageSize={24}
        onPageChange={onPageChange}
        getPageHref={(p) => (p <= 1 ? '/favorites' : `/favorites?page=${p}`)}
      />
    );

    const page3Link = screen.getByRole('link', { name: /Page 3|^3$/i });
    const observedAtWindow: boolean[] = [];
    const preventJsdomNav = (e: MouseEvent) => {
      observedAtWindow.push(e.defaultPrevented);
      e.preventDefault();
    };
    window.addEventListener('click', preventJsdomNav);

    try {
      const nonPlainInits: MouseEventInit[] = [
        { button: 0, ctrlKey: true },
        { button: 0, metaKey: true },
        { button: 0, shiftKey: true },
        { button: 1 },
      ];

      for (const init of nonPlainInits) {
        observedAtWindow.length = 0;
        const ev = new MouseEvent('click', {
          bubbles: true,
          cancelable: true,
          ...init,
        });
        fireEvent(page3Link, ev);
        expect(observedAtWindow).toEqual([false]);
        expect(onPageChange).not.toHaveBeenCalled();
        expect(window.location.pathname + window.location.search).toBe(
          '/favorites?page=2'
        );
      }
    } finally {
      window.removeEventListener('click', preventJsdomNav);
    }
  });
});
