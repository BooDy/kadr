import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { SetupWizard } from './SetupWizard';
import { api, ApiError } from '../../api/client';
import type { User } from '../../types';

describe('SetupWizard Component', () => {
  const createdAdmin: User = {
    id: 'admin-new-1',
    username: 'Boody',
    role: 'admin',
    has_pin: true,
    avatar_color: '#E50914',
    library_access_mode: 'all',
  };

  const onComplete = vi.fn();
  const onAlreadyConfigured = vi.fn();

  beforeEach(() => {
    vi.restoreAllMocks();
    onComplete.mockClear();
    onAlreadyConfigured.mockClear();
  });

  it('renders Step 1 with pre-filled initialServerName and validates inputs before calling api.completeSetup', async () => {
    const completeSetupSpy = vi.spyOn(api, 'completeSetup');

    render(
      <SetupWizard
        initialServerName="Living Room Kadr"
        onComplete={onComplete}
        onAlreadyConfigured={onAlreadyConfigured}
      />
    );

    const serverNameInput = screen.getByLabelText(/Server Name/i) as HTMLInputElement;
    const adminNameInput = screen.getByLabelText(/Administrator Name/i) as HTMLInputElement;
    const pinInput = screen.getByLabelText(/4-Digit Admin PIN/i) as HTMLInputElement;
    const confirmPinInput = screen.getByLabelText(/Confirm PIN/i) as HTMLInputElement;

    expect(serverNameInput.value).toBe('Living Room Kadr');
    expect(adminNameInput.value).toBe('admin');

    const submitStep1 = () =>
      fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    // 1. Empty server name
    fireEvent.change(serverNameInput, { target: { value: '   ' } });
    submitStep1();
    expect(screen.getByRole('alert')).toHaveTextContent(/server name/i);
    expect(completeSetupSpy).not.toHaveBeenCalled();

    // 2. Empty username
    fireEvent.change(serverNameInput, { target: { value: 'Home Cinema' } });
    fireEvent.change(adminNameInput, { target: { value: '   ' } });
    submitStep1();
    expect(screen.getByRole('alert')).toHaveTextContent(/administrator name/i);
    expect(completeSetupSpy).not.toHaveBeenCalled();

    // 3. Non-4-digit PIN (also strips non-digits)
    fireEvent.change(adminNameInput, { target: { value: 'Boody' } });
    fireEvent.change(pinInput, { target: { value: '12ab' } });
    expect(pinInput.value).toBe('12');
    submitStep1();
    expect(screen.getByRole('alert')).toHaveTextContent(/4 digits/i);
    expect(completeSetupSpy).not.toHaveBeenCalled();

    // 4. Mismatched Confirm PIN
    fireEvent.change(pinInput, { target: { value: '4826' } });
    fireEvent.change(confirmPinInput, { target: { value: '9999' } });
    submitStep1();
    expect(screen.getByRole('alert')).toHaveTextContent(/match/i);
    expect(completeSetupSpy).not.toHaveBeenCalled();
  });

  it('submits valid Step 1, advances to Step 2, and allows skipping library creation', async () => {
    const completeSetupSpy = vi.spyOn(api, 'completeSetup').mockResolvedValueOnce({
      token: 'fresh-admin-jwt',
      user: createdAdmin,
      server_name: 'Home Cinema',
    });
    const createLibrarySpy = vi.spyOn(api, 'createLibrary');

    render(
      <SetupWizard
        initialServerName="Kadr Media Server"
        onComplete={onComplete}
        onAlreadyConfigured={onAlreadyConfigured}
      />
    );

    fireEvent.change(screen.getByLabelText(/Server Name/i), {
      target: { value: 'Home Cinema' },
    });
    fireEvent.change(screen.getByLabelText(/Administrator Name/i), {
      target: { value: 'Boody' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Crimson/i }));
    fireEvent.change(screen.getByLabelText(/4-Digit Admin PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm PIN/i), {
      target: { value: '4826' },
    });

    fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    await waitFor(() => {
      expect(completeSetupSpy).toHaveBeenCalledWith({
        server_name: 'Home Cinema',
        username: 'Boody',
        pin: '4826',
        avatar_color: '#E50914',
      });
      expect(screen.getByRole('heading', { name: /First Media Library/i })).toBeInTheDocument();
    });

    // Step 1 should not call onComplete prematurely
    expect(onComplete).not.toHaveBeenCalled();

    // Click Skip for now
    fireEvent.click(screen.getByRole('button', { name: /Skip for now/i }));

    expect(createLibrarySpy).not.toHaveBeenCalled();
    expect(onComplete).toHaveBeenCalledWith('fresh-admin-jwt', createdAdmin);
  });

  it('opens FolderPickerModal on Step 2, deduplicates folders, creates private or public library, and invokes onComplete', async () => {
    vi.spyOn(api, 'completeSetup').mockResolvedValueOnce({
      token: 'fresh-admin-jwt',
      user: createdAdmin,
      server_name: 'Kadr Media Server',
    });
    vi.spyOn(api, 'browseFilesystem').mockImplementation(
      () =>
        new Promise((resolve) =>
          setTimeout(
            () =>
              resolve({
                current_path: '/media/movies',
                parent_path: '/media',
                directories: [{ name: '4k', path: '/media/movies/4k' }],
                shortcuts: [{ name: 'Media', path: '/media' }],
              }),
            15
          )
        )
    );
    const createLibrarySpy = vi.spyOn(api, 'createLibrary').mockResolvedValueOnce({
      id: 'lib-movies-1',
      name: '4K Vault',
      path: '/media/movies',
      paths: ['/media/movies'],
      media_type: 'movie',
      is_private: true,
      created_at: 1700000000,
    });

    render(
      <SetupWizard
        initialServerName="Kadr Media Server"
        onComplete={onComplete}
        onAlreadyConfigured={onAlreadyConfigured}
      />
    );

    // Complete Step 1
    fireEvent.change(screen.getByLabelText(/4-Digit Admin PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /First Media Library/i })).toBeInTheDocument();
    });

    fireEvent.change(screen.getByLabelText(/Library Name/i), {
      target: { value: '4K Vault' },
    });
    fireEvent.change(screen.getByLabelText(/Media Type/i), {
      target: { value: 'movie' },
    });

    // Open FolderPickerModal and select /media/movies
    fireEvent.click(screen.getByRole('button', { name: /Browse Server Folders/i }));
    await waitFor(() => {
      expect(screen.getByRole('dialog', { name: /Select Server Folder/i })).toBeInTheDocument();
      expect(screen.getByText('/media/movies')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });

    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: /Select Server Folder/i })).toBeNull();
      expect(screen.getAllByText('/media/movies')).toHaveLength(1);
    });

    // Re-selecting the same folder deduplicates, and selecting /media/movies/4k + removing it works cleanly
    fireEvent.click(screen.getByRole('button', { name: /Browse Server Folders/i }));
    await waitFor(() => {
      expect(screen.getByRole('dialog', { name: /Select Server Folder/i })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));
    await waitFor(() => {
      expect(screen.getAllByText('/media/movies')).toHaveLength(1);
    });

    fireEvent.click(screen.getByRole('button', { name: /Browse Server Folders/i }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /4k/i })).toBeInTheDocument();
    });
    vi.spyOn(api, 'browseFilesystem').mockResolvedValueOnce({
      current_path: '/media/movies/4k',
      parent_path: '/media/movies',
      directories: [],
      shortcuts: [],
    });
    fireEvent.click(screen.getByRole('button', { name: /4k/i }));
    await waitFor(() => {
      expect(screen.getByText('/media/movies/4k')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Select This Folder/i })).not.toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Select This Folder/i }));
    await waitFor(() => {
      expect(screen.getByText('/media/movies/4k')).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole('button', { name: /Remove folder \/media\/movies\/4k/i }));
    expect(screen.queryByText('/media/movies/4k')).toBeNull();

    // Enable Private Library and verify 4-digit library PIN validation
    fireEvent.click(screen.getByLabelText(/Private Library/i));
    fireEvent.click(screen.getByRole('button', { name: /Create Library & Launch Kadr/i }));
    expect(screen.getByRole('alert')).toHaveTextContent(/4 digits/i);
    expect(createLibrarySpy).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText(/Library PIN/i), {
      target: { value: '7391' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Create Library & Launch Kadr/i }));

    await waitFor(() => {
      expect(createLibrarySpy).toHaveBeenCalledWith({
        name: '4K Vault',
        paths: ['/media/movies'],
        media_type: 'movie',
        is_private: true,
        pin: '7391',
      });
      expect(onComplete).toHaveBeenCalledWith('fresh-admin-jwt', createdAdmin);
    });
  });

  it('invokes onAlreadyConfigured when api.completeSetup rejects with 409 SETUP_ALREADY_COMPLETED', async () => {
    vi.spyOn(api, 'completeSetup').mockRejectedValueOnce(
      new ApiError(409, 'Initial server setup has already been completed', {
        error: 'Initial server setup has already been completed',
        code: 'SETUP_ALREADY_COMPLETED',
      })
    );

    render(
      <SetupWizard
        initialServerName="Kadr Media Server"
        onComplete={onComplete}
        onAlreadyConfigured={onAlreadyConfigured}
      />
    );

    fireEvent.change(screen.getByLabelText(/4-Digit Admin PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.change(screen.getByLabelText(/Confirm PIN/i), {
      target: { value: '4826' },
    });
    fireEvent.click(screen.getByRole('button', { name: /Continue/i }));

    await waitFor(() => {
      expect(onAlreadyConfigured).toHaveBeenCalledTimes(1);
    });
    expect(onComplete).not.toHaveBeenCalled();
  });
});
