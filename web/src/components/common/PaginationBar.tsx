import type { FC, ReactNode } from 'react';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { SpaLink, isPlainLeftClick } from '../../router/SpaLink';

export interface PaginationBarProps {
  currentPage: number; // 1-based
  totalItems: number;
  pageSize: number;
  loading?: boolean;
  onPageChange: (page: number) => void;
  getPageHref?: (page: number) => string;
  itemLabel?: string; // default "items"
}

export function buildPaginationTokens(
  currentPage: number,
  totalPages: number
): Array<number | 'ellipsis'> {
  if (totalPages <= 0) return [];
  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, idx) => idx + 1);
  }

  const clamped = Math.min(Math.max(1, Math.floor(currentPage)), totalPages);

  if (clamped <= 4) {
    return [1, 2, 3, 4, 5, 'ellipsis', totalPages];
  }

  if (clamped >= totalPages - 3) {
    return [
      1,
      'ellipsis',
      totalPages - 4,
      totalPages - 3,
      totalPages - 2,
      totalPages - 1,
      totalPages,
    ];
  }

  return [1, 'ellipsis', clamped - 1, clamped, clamped + 1, 'ellipsis', totalPages];
}

export const PaginationBar: FC<PaginationBarProps> = ({
  currentPage,
  totalItems,
  pageSize,
  loading = false,
  onPageChange,
  getPageHref,
  itemLabel = 'items',
}) => {
  const safePageSize = Math.max(1, Math.floor(pageSize));
  const safeTotalItems = Math.max(0, Math.floor(totalItems));
  const totalPages = Math.ceil(safeTotalItems / safePageSize);

  if (totalPages <= 1) {
    return null;
  }

  const safeCurrentPage = Math.min(
    Math.max(1, Math.floor(currentPage || 1)),
    totalPages
  );
  const startItem = (safeCurrentPage - 1) * safePageSize + 1;
  const endItem = Math.min(safeTotalItems, safeCurrentPage * safePageSize);
  const tokens = buildPaginationTokens(safeCurrentPage, totalPages);

  const prevDisabled = safeCurrentPage <= 1 || loading;
  const nextDisabled = safeCurrentPage >= totalPages || loading;

  const baseControlClass =
    'min-w-9 min-h-9 inline-flex items-center justify-center gap-1.5 px-3 py-1.5 rounded-xl text-xs font-semibold transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none';
  const inactiveControlClass =
    'bg-panel hover:bg-panel-hover border border-border-subtle text-text-main cursor-pointer';
  const activeControlClass =
    'bg-cta text-white shadow-sm border border-cta cursor-pointer';
  const disabledControlClass =
    'bg-panel border border-border-subtle text-muted opacity-50 cursor-not-allowed';

  const renderControl = (opts: {
    key: string;
    targetPage: number;
    disabled: boolean;
    active?: boolean;
    ariaLabel: string;
    children: ReactNode;
  }) => {
    const { key, targetPage, disabled, active = false, ariaLabel, children } = opts;
    const className = `${baseControlClass} ${
      disabled
        ? disabledControlClass
        : active
        ? activeControlClass
        : inactiveControlClass
    }`;

    if (!disabled && getPageHref) {
      return (
        <SpaLink
          key={key}
          href={getPageHref(targetPage)}
          aria-label={ariaLabel}
          aria-current={active ? 'page' : undefined}
          onPlainClick={(e) => {
            if (!e.defaultPrevented && isPlainLeftClick(e) && targetPage !== safeCurrentPage) {
              onPageChange(targetPage);
            }
          }}
          className={className}
        >
          {children}
        </SpaLink>
      );
    }

    return (
      <button
        key={key}
        type="button"
        disabled={disabled}
        aria-label={ariaLabel}
        aria-current={active ? 'page' : undefined}
        onClick={() => {
          if (!disabled && targetPage !== safeCurrentPage) {
            onPageChange(targetPage);
          }
        }}
        className={className}
      >
        {children}
      </button>
    );
  };

  return (
    <div className="flex flex-col sm:flex-row items-center justify-between gap-3 pt-4">
      <p className="text-xs font-medium text-muted">
        {`Showing ${startItem}–${endItem} of ${safeTotalItems} ${itemLabel}`}
      </p>

      <nav aria-label="Pagination" className="flex flex-wrap items-center gap-1.5">
        {renderControl({
          key: 'prev',
          targetPage: safeCurrentPage - 1,
          disabled: prevDisabled,
          ariaLabel: 'Previous page',
          children: (
            <>
              <ChevronLeft aria-hidden="true" className="w-4 h-4" />
              <span className="hidden sm:inline">Prev</span>
            </>
          ),
        })}

        {tokens.map((token, idx) => {
          if (token === 'ellipsis') {
            return (
              <span
                key={`ellipsis-${idx}`}
                aria-hidden="true"
                className="min-w-7 min-h-9 inline-flex items-center justify-center px-1 text-xs font-mono text-muted select-none"
              >
                …
              </span>
            );
          }

          const isActive = token === safeCurrentPage;
          return renderControl({
            key: `page-${token}`,
            targetPage: token,
            disabled: loading,
            active: isActive,
            ariaLabel: `Page ${token}`,
            children: token,
          });
        })}

        {renderControl({
          key: 'next',
          targetPage: safeCurrentPage + 1,
          disabled: nextDisabled,
          ariaLabel: 'Next page',
          children: (
            <>
              <span className="hidden sm:inline">Next</span>
              <ChevronRight aria-hidden="true" className="w-4 h-4" />
            </>
          ),
        })}
      </nav>
    </div>
  );
};

export default PaginationBar;
