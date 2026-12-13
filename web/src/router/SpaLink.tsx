import {
  forwardRef,
  type AnchorHTMLAttributes,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { navigateToHref } from './history';

export interface SpaLinkProps
  extends Omit<AnchorHTMLAttributes<HTMLAnchorElement>, 'href'> {
  href: string;
  replace?: boolean;
  onPlainClick?: (event: ReactMouseEvent<HTMLAnchorElement>) => void;
}

export function isPlainLeftClick(
  event: Pick<
    ReactMouseEvent<HTMLAnchorElement> | MouseEvent,
    'button' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey'
  >,
  target?: string,
  download?: boolean | string
): boolean {
  if (event.button !== 0) return false;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
    return false;
  }
  if (target && target !== '_self') return false;
  if (download !== undefined && download !== false) return false;
  return true;
}

export const SpaLink = forwardRef<HTMLAnchorElement, SpaLinkProps>(
  function SpaLink(
    { href, replace = false, onClick, onPlainClick, target, download, ...rest },
    ref
  ) {
    const handleClick = (e: ReactMouseEvent<HTMLAnchorElement>) => {
      onClick?.(e);
      if (e.defaultPrevented) {
        return;
      }
      if (!isPlainLeftClick(e, target, download)) {
        return;
      }
      onPlainClick?.(e);
      if (e.defaultPrevented) {
        return;
      }
      e.preventDefault();
      navigateToHref(href, { replace });
    };

    return (
      <a
        ref={ref}
        href={href}
        target={target}
        download={download}
        onClick={handleClick}
        {...rest}
      />
    );
  }
);
