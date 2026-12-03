import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { ProfileSelect } from './ProfileSelect';
import { api } from '../../api/client';
import type { User } from '../../types';

describe('ProfileSelect Component', () => {
  const mockProfiles: User[] = [
    { id: 'admin-1', username: 'admin', role: 'admin' },
    { id: 'user-2', username: 'family', role: 'standard' },
  ];

  const onSuccess = vi.fn();
  const onCancel = vi.fn();
  const onSignOut = vi.fn();

  beforeEach(() => {
    vi.restoreAllMocks();
    onSuccess.mockClear();
    onCancel.mockClear();
    onSignOut.mockClear();
  });

  it('renders "Who\'s watching?" heading and profile list from api', async () => {
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(mockProfiles);

    render(<ProfileSelect onSuccess={onSuccess} />);

    expect(screen.getByText(/Who's watching\?/i)).toBeDefined();

    await waitFor(() => {
      expect(screen.getByText('admin')).toBeDefined();
      expect(screen.getByText('family')).toBeDefined();
    });
  });

  it('renders error alert and Retry button without ghost admin card when api.getProfiles fails, and reloads on Retry', async () => {
    const getProfilesSpy = vi
      .spyOn(api, 'getProfiles')
      .mockRejectedValueOnce(new Error('Network error'))
      .mockResolvedValueOnce(mockProfiles);

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent(/Network error/i);
    });

    expect(screen.queryByText('admin')).toBeNull();

    const retryBtn = screen.getByRole('button', { name: /retry/i });
    fireEvent.click(retryBtn);

    await waitFor(() => {
      expect(getProfilesSpy).toHaveBeenCalledTimes(2);
      expect(screen.getByText('admin')).toBeInTheDocument();
      expect(screen.getByText('family')).toBeInTheDocument();
    });
  });

  it('invokes onSetupRequired when api.getProfiles resolves an empty list', async () => {
    const onSetupRequired = vi.fn();
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce([]);

    render(<ProfileSelect onSuccess={onSuccess} onSetupRequired={onSetupRequired} />);

    await waitFor(() => {
      expect(onSetupRequired).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByText('admin')).toBeNull();
  });

  it('opens PinKeypad when clicking a profile', async () => {
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(mockProfiles);

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByText('admin')).toBeDefined();
    });

    fireEvent.click(screen.getByText('admin'));

    // Should now show PIN keypad for admin
    expect(screen.getByTestId('pin-keypad-container')).toBeDefined();
    expect(screen.getByText(/Enter your 4-digit PIN/i)).toBeDefined();

    // Clicking "Switch Profile" or Cancel in keypad returns to profile list
    fireEvent.click(screen.getByText('Switch Profile'));
    expect(screen.queryByTestId('pin-keypad-container')).toBeNull();
    expect(screen.getByText(/Who's watching\?/i)).toBeDefined();
  });

  it('renders active badge and triggers onCancel and onSignOut when currentUser is provided', async () => {
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(mockProfiles);

    render(
      <ProfileSelect
        currentUser={mockProfiles[0]}
        onSuccess={onSuccess}
        onCancel={onCancel}
        onSignOut={onSignOut}
      />
    );

    await waitFor(() => {
      expect(screen.getByText('Active')).toBeDefined();
    });

    const cancelBtn = screen.getByRole('button', { name: /cancel/i });
    fireEvent.click(cancelBtn);
    expect(onCancel).toHaveBeenCalledTimes(1);

    const signOutBtn = screen.getByRole('button', { name: /sign out/i });
    fireEvent.click(signOutBtn);
    expect(onSignOut).toHaveBeenCalledTimes(1);
  });

  it('logs in directly without rendering PinKeypad when clicking a PIN-less profile (has_pin: false)', async () => {
    const profilesWithPinless: User[] = [
      { id: 'admin-1', username: 'admin', role: 'admin', has_pin: true },
      { id: 'kids-1', username: 'Kids', role: 'standard', has_pin: false },
    ];
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(profilesWithPinless);
    const loginSpy = vi.spyOn(api, 'loginWithPin').mockResolvedValueOnce({
      token: 'kids-jwt',
      user: { id: 'kids-1', username: 'Kids', role: 'standard', has_pin: false },
    });

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByText('Kids')).toBeInTheDocument();
      expect(screen.getByText('No PIN')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('Kids'));

    expect(screen.queryByTestId('pin-keypad-container')).toBeNull();

    await waitFor(() => {
      expect(loginSpy).toHaveBeenCalledWith('', 'kids-1');
      expect(onSuccess).toHaveBeenCalledWith('kids-jwt', {
        id: 'kids-1',
        username: 'Kids',
        role: 'standard',
        has_pin: false,
      });
    });
  });

  it('displays error banner if PIN-less profile login fails', async () => {
    const profilesWithPinless: User[] = [
      { id: 'kids-1', username: 'Kids', role: 'standard', has_pin: false },
    ];
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(profilesWithPinless);
    vi.spyOn(api, 'loginWithPin').mockRejectedValueOnce(
      new Error('Too many failed attempts. Try again later.')
    );

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByText('Kids')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('Kids'));

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent(
        'Too many failed attempts. Try again later.'
      );
    });
  });

  it('opens PinKeypad when clicking a profile with has_pin: true or undefined', async () => {
    const profilesWithPin: User[] = [
      { id: 'u-pin', username: 'Omar', role: 'standard', has_pin: true },
      { id: 'u-undef', username: 'Legacy', role: 'standard' },
    ];
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(profilesWithPin);

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByText('Omar')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('Omar'));
    expect(screen.getByTestId('pin-keypad-container')).toBeInTheDocument();

    fireEvent.click(screen.getByText('Switch Profile'));
    expect(screen.queryByTestId('pin-keypad-container')).toBeNull();

    fireEvent.click(screen.getByText('Legacy'));
    expect(screen.getByTestId('pin-keypad-container')).toBeInTheDocument();
  });

  it('applies custom avatar_color as backgroundColor on the avatar frame badge', async () => {
    const coloredProfiles: User[] = [
      {
        id: 'u-crimson',
        username: 'Nour',
        role: 'standard',
        has_pin: false,
        avatar_color: '#E50914',
      },
    ];
    vi.spyOn(api, 'getProfiles').mockResolvedValueOnce(coloredProfiles);

    render(<ProfileSelect onSuccess={onSuccess} />);

    await waitFor(() => {
      expect(screen.getByText('Nour')).toBeInTheDocument();
    });

    const avatarFrame = screen.getByTestId('profile-avatar-u-crimson');
    expect(avatarFrame).toHaveStyle({ backgroundColor: '#E50914' });
  });
});

