import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { ProfileSettingsModal } from './ProfileSettingsModal';
import { api } from '../../api/client';
import type { User } from '../../types';

describe('ProfileSettingsModal', () => {
  const onClose = vi.fn();
  const onUpdated = vi.fn();

  beforeEach(() => {
    vi.restoreAllMocks();
    onClose.mockClear();
    onUpdated.mockClear();
  });

  it('renames display name and picks or clears an avatar color swatch via api.updateMyProfile', async () => {
    const user: User = {
      id: 'u-1',
      username: 'family',
      role: 'standard',
      has_pin: true,
      avatar_color: '#0EA5E9',
    };

    const updatedUser: User = {
      id: 'u-1',
      username: 'Layla Cinema',
      role: 'standard',
      has_pin: true,
      avatar_color: '#E50914',
    };

    const updateSpy = vi.spyOn(api, 'updateMyProfile').mockResolvedValueOnce({
      profile: updatedUser,
      token: 'new-jwt-1',
      user: updatedUser,
    });

    const { rerender } = render(
      <ProfileSettingsModal user={user} onClose={onClose} onUpdated={onUpdated} />
    );

    const nameInput = screen.getByLabelText(/Display Name/i);
    fireEvent.change(nameInput, { target: { value: 'Layla Cinema' } });

    const crimsonSwatch = screen.getByRole('button', { name: /Crimson/i });
    fireEvent.click(crimsonSwatch);

    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        username: 'Layla Cinema',
        avatar_color: '#E50914',
      });
      expect(onUpdated).toHaveBeenCalledWith(updatedUser);
      expect(onClose).toHaveBeenCalledTimes(1);
    });

    // Clearing avatar color with "Default" button sends avatar_color: null
    onClose.mockClear();
    onUpdated.mockClear();
    const clearedUser: User = {
      id: 'u-1',
      username: 'Layla Cinema',
      role: 'standard',
      has_pin: true,
    };
    updateSpy.mockResolvedValueOnce({
      profile: clearedUser,
      token: 'new-jwt-2',
      user: clearedUser,
    });

    rerender(
      <ProfileSettingsModal user={updatedUser} onClose={onClose} onUpdated={onUpdated} />
    );

    fireEvent.click(screen.getByRole('button', { name: /^Default$/i }));
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenLastCalledWith({
        avatar_color: null,
      });
      expect(onUpdated).toHaveBeenCalledWith(clearedUser);
    });
  });

  it('requires both current_pin and new_pin when a Standard user with PIN changes PIN, and sends clear_pin when Remove PIN is selected', async () => {
    const user: User = {
      id: 'u-2',
      username: 'omar',
      role: 'standard',
      has_pin: true,
    };

    const updateSpy = vi.spyOn(api, 'updateMyProfile').mockResolvedValue({
      profile: { ...user, has_pin: true },
      token: 'jwt-pin',
      user: { ...user, has_pin: true },
    });

    const { unmount } = render(
      <ProfileSettingsModal user={user} onClose={onClose} onUpdated={onUpdated} />
    );

    fireEvent.click(screen.getByRole('radio', { name: /Change 4-digit PIN/i }));

    // Missing current_pin and new_pin -> blocks submission with validation error
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    expect(updateSpy).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/Current PIN/i);

    fireEvent.change(screen.getByLabelText(/Current PIN/i), { target: { value: '1234' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    expect(updateSpy).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/New PIN/i);

    fireEvent.change(screen.getByLabelText(/New PIN/i), { target: { value: '5678' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        current_pin: '1234',
        new_pin: '5678',
      });
    });

    unmount();
    updateSpy.mockClear();

    // Remove PIN flow
    const pinlessUser: User = { ...user, has_pin: false };
    updateSpy.mockResolvedValueOnce({
      profile: pinlessUser,
      token: 'jwt-pinless',
      user: pinlessUser,
    });

    render(<ProfileSettingsModal user={user} onClose={onClose} onUpdated={onUpdated} />);

    fireEvent.click(screen.getByRole('radio', { name: /Remove PIN/i }));

    // Requires current_pin to remove PIN
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));
    expect(updateSpy).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/Current PIN/i);

    fireEvent.change(screen.getByLabelText(/Current PIN/i), { target: { value: '1234' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        current_pin: '1234',
        clear_pin: true,
      });
      expect(onUpdated).toHaveBeenCalledWith(pinlessUser);
    });
  });

  it('allows PIN-less Standard user to set a new 4-digit PIN without Current PIN and hides Remove PIN', async () => {
    const pinlessUser: User = {
      id: 'kids-1',
      username: 'Kids',
      role: 'standard',
      has_pin: false,
    };

    const withPinUser: User = { ...pinlessUser, has_pin: true };
    const updateSpy = vi.spyOn(api, 'updateMyProfile').mockResolvedValueOnce({
      profile: withPinUser,
      token: 'jwt-kids-pin',
      user: withPinUser,
    });

    render(<ProfileSettingsModal user={pinlessUser} onClose={onClose} onUpdated={onUpdated} />);

    expect(screen.queryByRole('radio', { name: /Remove PIN/i })).toBeNull();

    fireEvent.click(screen.getByRole('radio', { name: /Set 4-digit PIN/i }));
    expect(screen.queryByLabelText(/Current PIN/i)).toBeNull();

    fireEvent.change(screen.getByLabelText(/New PIN/i), { target: { value: '4321' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        new_pin: '4321',
      });
      expect(onUpdated).toHaveBeenCalledWith(withPinUser);
    });
  });

  it('does not render the Remove PIN option for Admin users', () => {
    const adminUser: User = {
      id: 'admin-1',
      username: 'admin',
      role: 'admin',
      has_pin: true,
    };

    render(<ProfileSettingsModal user={adminUser} onClose={onClose} onUpdated={onUpdated} />);

    expect(screen.getByRole('radio', { name: /Keep unchanged/i })).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: /Change 4-digit PIN/i })).toBeInTheDocument();
    expect(screen.queryByRole('radio', { name: /Remove PIN/i })).toBeNull();
  });

  it('validates empty display name, displays API errors on failure, and closes on Escape', async () => {
    const user: User = {
      id: 'u-3',
      username: 'nour',
      role: 'standard',
      has_pin: true,
    };

    const updateSpy = vi
      .spyOn(api, 'updateMyProfile')
      .mockRejectedValueOnce(new Error('Username "admin" is already taken'));

    render(<ProfileSettingsModal user={user} onClose={onClose} onUpdated={onUpdated} />);

    const nameInput = screen.getByLabelText(/Display Name/i);
    fireEvent.change(nameInput, { target: { value: '   ' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    expect(updateSpy).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toHaveTextContent(/Display name cannot be empty/i);

    fireEvent.change(nameInput, { target: { value: 'admin' } });
    fireEvent.click(screen.getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent(/already taken/i);
    });

    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
