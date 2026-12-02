import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { UsersPanel } from './UsersPanel';
import { api } from '../../api/client';
import type { Library, User } from '../../types';

describe('UsersPanel', () => {
  const sampleLibraries: Library[] = [
    {
      id: 'lib-movies',
      name: 'Movies',
      path: '/media/movies',
      media_type: 'movie',
      is_private: false,
      created_at: 1700000000,
    },
    {
      id: 'lib-kids',
      name: 'Kids',
      path: '/media/kids',
      media_type: 'show',
      is_private: false,
      created_at: 1700000010,
    },
    {
      id: 'lib-vault',
      name: 'Private Vault',
      path: '/media/vault',
      media_type: 'home_videos',
      is_private: true,
      created_at: 1700000020,
    },
  ];
  const adminUser: User = {
    id: 'admin-1',
    username: 'admin',
    role: 'admin',
    has_pin: true,
    avatar_color: '#E50914',
  };

  const standardPinless: User = {
    id: 'kids-1',
    username: 'Kids',
    role: 'standard',
    has_pin: false,
    avatar_color: '#0EA5E9',
  };

  const standardWithPin: User = {
    id: 'guest-1',
    username: 'viewer',
    role: 'standard',
    has_pin: true,
  };

  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('renders profile h3 headings, ADMIN/STANDARD badges, PIN vs No PIN indicators, and avatar_color styling', () => {
    render(
      <UsersPanel
        users={[adminUser, standardPinless, standardWithPin]}
        currentUser={adminUser}
        onUsersChanged={vi.fn()}
      />
    );

    const adminHeading = screen.getByRole('heading', { level: 3, name: 'admin' });
    const kidsHeading = screen.getByRole('heading', { level: 3, name: 'Kids' });
    const viewerHeading = screen.getByRole('heading', { level: 3, name: 'viewer' });

    expect(adminHeading).toBeInTheDocument();
    expect(kidsHeading).toBeInTheDocument();
    expect(viewerHeading).toBeInTheDocument();

    expect(screen.getByText('ADMIN')).toBeInTheDocument();
    expect(screen.getAllByText('STANDARD')).toHaveLength(2);

    expect(screen.getByText('No PIN')).toBeInTheDocument();
    expect(screen.getAllByText('PIN')).toHaveLength(2);

    const adminAvatar = screen.getByTestId('user-avatar-admin-1');
    const kidsAvatar = screen.getByTestId('user-avatar-kids-1');
    expect(adminAvatar).toHaveStyle({ backgroundColor: '#E50914' });
    expect(kidsAvatar).toHaveStyle({ backgroundColor: '#0EA5E9' });
  });

  it('locks "Require 4-digit PIN" ON for Admin role and allows PIN-less Standard creation with avatar swatch', async () => {
    const createdKids: User = {
      id: 'kids-new',
      username: 'Kids',
      role: 'standard',
      has_pin: false,
      avatar_color: '#0EA5E9',
    };
    const createSpy = vi.spyOn(api, 'createUser').mockResolvedValueOnce(createdKids);
    const onUsersChanged = vi.fn();
    const onStatusMessage = vi.fn();

    render(
      <UsersPanel
        users={[adminUser]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
        onStatusMessage={onStatusMessage}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: /Add User Profile/i }));
    const dialog = screen.getByRole('dialog');

    const nameInput = within(dialog).getByLabelText(/Profile Name/i);
    fireEvent.change(nameInput, { target: { value: 'Kids' } });

    const roleSelect = within(dialog).getByLabelText(/^Role$/i) as HTMLSelectElement;
    const requirePinCheckbox = within(dialog).getByLabelText(
      /Require 4-digit PIN/i
    ) as HTMLInputElement;

    // Switch to Admin: locks "Require 4-digit PIN" ON and disabled
    fireEvent.change(roleSelect, { target: { value: 'admin' } });
    expect(requirePinCheckbox).toBeChecked();
    expect(requirePinCheckbox).toBeDisabled();

    // Switch back to Standard: unlocks checkbox so it can be unchecked
    fireEvent.change(roleSelect, { target: { value: 'standard' } });
    expect(requirePinCheckbox).not.toBeDisabled();
    fireEvent.click(requirePinCheckbox);
    expect(requirePinCheckbox).not.toBeChecked();

    // Select Sky (#0EA5E9) swatch
    fireEvent.click(within(dialog).getByRole('button', { name: 'Sky' }));

    fireEvent.click(within(dialog).getByRole('button', { name: /Create Profile/i }));

    await waitFor(() => {
      expect(createSpy).toHaveBeenCalledWith({
        username: 'Kids',
        role: 'standard',
        pin: undefined,
        avatar_color: '#0EA5E9',
        library_access_mode: 'all',
      });
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser, createdKids]);
      expect(onStatusMessage).toHaveBeenCalledWith(
        'success',
        expect.stringContaining('Kids')
      );
    });
  });

  it('requires a 4-digit PIN when promoting a PIN-less Standard user to Admin, disables Role on sole Admin, and forwards onCurrentUserUpdated on self-edit', async () => {
    const promotedKids: User = {
      id: 'kids-1',
      username: 'Kids',
      role: 'admin',
      has_pin: true,
      avatar_color: '#0EA5E9',
    };
    const updateSpy = vi.spyOn(api, 'updateUser').mockResolvedValueOnce({
      profile: promotedKids,
    });
    const onUsersChanged = vi.fn();
    const onCurrentUserUpdated = vi.fn();

    const { unmount } = render(
      <UsersPanel
        users={[adminUser, standardPinless]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
        onCurrentUserUpdated={onCurrentUserUpdated}
      />
    );

    // Sole Admin has Role selector disabled with "Last administrator" note
    fireEvent.click(screen.getByRole('button', { name: 'Edit admin' }));
    let dialog = screen.getByRole('dialog');
    const soleAdminRoleSelect = within(dialog).getByLabelText(/^Role$/i);
    expect(soleAdminRoleSelect).toBeDisabled();
    expect(within(dialog).getByText(/Last administrator/i)).toBeInTheDocument();

    // Self-edit updates currentUser via onCurrentUserUpdated when res.user is returned
    const updatedAdmin: User = {
      ...adminUser,
      username: 'ChiefAdmin',
      avatar_color: '#10B981',
    };
    updateSpy.mockReset();
    updateSpy.mockResolvedValueOnce({
      profile: updatedAdmin,
      token: 'fresh-jwt',
      user: updatedAdmin,
    });

    fireEvent.change(within(dialog).getByLabelText(/Profile Name/i), {
      target: { value: 'ChiefAdmin' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Emerald' }));
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith('admin-1', {
        username: 'ChiefAdmin',
        avatar_color: '#10B981',
      });
      expect(onCurrentUserUpdated).toHaveBeenCalledWith(updatedAdmin);
      expect(onUsersChanged).toHaveBeenCalledWith([updatedAdmin, standardPinless]);
    });

    unmount();
    updateSpy.mockReset();
    updateSpy.mockResolvedValueOnce({ profile: promotedKids });
    onUsersChanged.mockClear();

    render(
      <UsersPanel
        users={[adminUser, standardPinless]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    // Promote PIN-less Standard user "Kids" to Admin
    fireEvent.click(screen.getByRole('button', { name: 'Edit Kids' }));
    dialog = screen.getByRole('dialog');

    const kidsRoleSelect = within(dialog).getByLabelText(/^Role$/i);
    expect(kidsRoleSelect).not.toBeDisabled();
    fireEvent.change(kidsRoleSelect, { target: { value: 'admin' } });

    // Attempt to save without entering a 4-digit PIN -> blocked with validation alert
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));
    expect(updateSpy).not.toHaveBeenCalled();
    expect(within(dialog).getByRole('alert')).toHaveTextContent(/4-digit PIN/i);

    // Enter 4-digit PIN and submit
    fireEvent.change(within(dialog).getByLabelText(/4-Digit PIN/i), {
      target: { value: '9876' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith('kids-1', {
        role: 'admin',
        pin: '9876',
      });
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser, promotedKids]);
    });
  });

  it('disables Delete on currentUser and sole Admin, and confirms before calling api.deleteUser on Standard user', async () => {
    const secondUser: User = {
      id: 'viewer-2',
      username: 'viewer',
      role: 'standard',
      has_pin: true,
    };
    const deleteSpy = vi
      .spyOn(api, 'deleteUser')
      .mockResolvedValueOnce({ deleted: true, id: 'viewer-2' });
    const onUsersChanged = vi.fn();

    // Case 1: currentUser is viewer-2, admin-1 is the sole Admin -> both Delete buttons disabled!
    const { rerender } = render(
      <UsersPanel
        users={[adminUser, secondUser]}
        currentUser={secondUser}
        onUsersChanged={onUsersChanged}
      />
    );

    expect(screen.getByRole('button', { name: 'Delete admin' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Delete viewer' })).toBeDisabled();

    // Case 2: currentUser is admin-1 -> admin-1 Delete disabled, viewer-2 Delete enabled
    rerender(
      <UsersPanel
        users={[adminUser, secondUser]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    expect(screen.getByRole('button', { name: 'Delete admin' })).toBeDisabled();
    const deleteViewerBtn = screen.getByRole('button', { name: 'Delete viewer' });
    expect(deleteViewerBtn).not.toBeDisabled();

    fireEvent.click(deleteViewerBtn);
    const confirmDialog = screen.getByRole('dialog');
    expect(
      within(confirmDialog).getByRole('heading', { name: /Delete Profile.*viewer/i })
    ).toBeInTheDocument();
    expect(deleteSpy).not.toHaveBeenCalled();

    fireEvent.click(within(confirmDialog).getByRole('button', { name: /Delete Profile/i }));

    await waitFor(() => {
      expect(deleteSpy).toHaveBeenCalledWith('viewer-2');
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser]);
    });
  });

  it('allows admin to remove PIN on a Standard profile via clear_pin: true', async () => {
    const clearedViewer: User = {
      ...standardWithPin,
      has_pin: false,
    };
    const updateSpy = vi.spyOn(api, 'updateUser').mockResolvedValueOnce({
      profile: clearedViewer,
    });
    const onUsersChanged = vi.fn();

    render(
      <UsersPanel
        users={[adminUser, standardWithPin]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: 'Edit viewer' }));
    const dialog = screen.getByRole('dialog');

    fireEvent.click(within(dialog).getByRole('radio', { name: /Remove PIN/i }));
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith('guest-1', {
        clear_pin: true,
      });
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser, clearedViewer]);
    });
  });

  it('renders All Libraries, 1 Library, 2 Libraries, and No Libraries badges on Standard profile cards', () => {
    const unrestrictedStandard: User = {
      id: 'std-all',
      username: 'Alice',
      role: 'standard',
      has_pin: true,
      library_access_mode: 'all',
      allowed_library_ids: [],
    };
    const oneLibStandard: User = {
      id: 'std-one',
      username: 'Bobby',
      role: 'standard',
      has_pin: false,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-kids'],
    };
    const twoLibStandard: User = {
      id: 'std-two',
      username: 'Clara',
      role: 'standard',
      has_pin: true,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-kids', 'lib-movies'],
    };
    const zeroLibStandard: User = {
      id: 'std-zero',
      username: 'LockedOut',
      role: 'standard',
      has_pin: false,
      library_access_mode: 'selected',
      allowed_library_ids: [],
    };

    render(
      <UsersPanel
        users={[
          adminUser,
          unrestrictedStandard,
          oneLibStandard,
          twoLibStandard,
          zeroLibStandard,
        ]}
        libraries={sampleLibraries}
        currentUser={adminUser}
        onUsersChanged={vi.fn()}
      />
    );

    expect(screen.getByText('All Libraries')).toBeInTheDocument();
    expect(screen.getByText('1 Library')).toBeInTheDocument();
    expect(screen.getByText('2 Libraries')).toBeInTheDocument();
    expect(screen.getByText('No Libraries')).toBeInTheDocument();
  });

  it('supports Selected Libraries Only checklist, Select All / Clear, Private badge, and Admin role note in Create Profile modal', async () => {
    const createdJunior: User = {
      id: 'junior-1',
      username: 'Junior',
      role: 'standard',
      has_pin: true,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-kids'],
    };
    const createSpy = vi.spyOn(api, 'createUser').mockResolvedValueOnce(createdJunior);
    const onUsersChanged = vi.fn();

    render(
      <UsersPanel
        users={[adminUser]}
        libraries={sampleLibraries}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: /Add User Profile/i }));
    const dialog = screen.getByRole('dialog');

    fireEvent.change(within(dialog).getByLabelText(/Profile Name/i), {
      target: { value: 'Junior' },
    });
    fireEvent.change(within(dialog).getByLabelText(/^4-Digit PIN$/i), {
      target: { value: '2468' },
    });

    // Switch from All Libraries to Selected Libraries Only
    fireEvent.click(within(dialog).getByRole('button', { name: /Selected Libraries Only/i }));

    const moviesCheckbox = within(dialog).getByRole('checkbox', { name: 'Movies' });
    const kidsCheckbox = within(dialog).getByRole('checkbox', { name: 'Kids' });
    const vaultCheckbox = within(dialog).getByRole('checkbox', { name: 'Private Vault' });
    expect(within(dialog).getByText('Private')).toBeInTheDocument();

    // Select All checks all libraries, Clear unchecks all
    fireEvent.click(within(dialog).getByRole('button', { name: /^Select All$/i }));
    expect(moviesCheckbox).toBeChecked();
    expect(kidsCheckbox).toBeChecked();
    expect(vaultCheckbox).toBeChecked();

    fireEvent.click(within(dialog).getByRole('button', { name: /^Clear$/i }));
    expect(moviesCheckbox).not.toBeChecked();
    expect(kidsCheckbox).not.toBeChecked();
    expect(vaultCheckbox).not.toBeChecked();

    // Check only Kids
    fireEvent.click(kidsCheckbox);
    expect(kidsCheckbox).toBeChecked();

    // Switching role to Admin hides the checklist and displays the Admin note
    const roleSelect = within(dialog).getByLabelText(/^Role$/i);
    fireEvent.change(roleSelect, { target: { value: 'admin' } });
    expect(within(dialog).queryByRole('checkbox', { name: 'Kids' })).not.toBeInTheDocument();
    expect(
      within(dialog).getByText(/Administrators always have access to all libraries/i)
    ).toBeInTheDocument();

    // Switch back to Standard -> checklist reappears with Kids still selected, then submit
    fireEvent.change(roleSelect, { target: { value: 'standard' } });
    expect(within(dialog).getByRole('checkbox', { name: 'Kids' })).toBeChecked();

    fireEvent.click(within(dialog).getByRole('button', { name: /Create Profile/i }));

    await waitFor(() => {
      expect(createSpy).toHaveBeenCalledWith({
        username: 'Junior',
        role: 'standard',
        pin: '2468',
        avatar_color: undefined,
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids'],
      });
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser, createdJunior]);
    });
  });

  it('pre-populates Edit Profile modal from user library access and submits updated allowlist or All Libraries reset', async () => {
    const restrictedUser: User = {
      id: 'kids-1',
      username: 'KidsProfile',
      role: 'standard',
      has_pin: false,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-kids'],
    };
    const updatedTwoLibs: User = {
      ...restrictedUser,
      allowed_library_ids: ['lib-kids', 'lib-movies'],
    };
    const updatedAllLibs: User = {
      ...restrictedUser,
      library_access_mode: 'all',
      allowed_library_ids: [],
    };

    const updateSpy = vi
      .spyOn(api, 'updateUser')
      .mockResolvedValueOnce({ profile: updatedTwoLibs })
      .mockResolvedValueOnce({ profile: updatedAllLibs });
    const onUsersChanged = vi.fn();

    const { rerender } = render(
      <UsersPanel
        users={[adminUser, restrictedUser]}
        libraries={sampleLibraries}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: 'Edit KidsProfile' }));
    let dialog = screen.getByRole('dialog');

    const moviesCheckbox = within(dialog).getByRole('checkbox', { name: 'Movies' });
    const kidsCheckbox = within(dialog).getByRole('checkbox', { name: 'Kids' });
    const vaultCheckbox = within(dialog).getByRole('checkbox', { name: 'Private Vault' });

    expect(kidsCheckbox).toBeChecked();
    expect(moviesCheckbox).not.toBeChecked();
    expect(vaultCheckbox).not.toBeChecked();

    // Add Movies and save
    fireEvent.click(moviesCheckbox);
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith('kids-1', {
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids', 'lib-movies'],
      });
      expect(onUsersChanged).toHaveBeenCalledWith([adminUser, updatedTwoLibs]);
    });

    // Re-render with updated user and switch back to All Libraries
    rerender(
      <UsersPanel
        users={[adminUser, updatedTwoLibs]}
        libraries={sampleLibraries}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: 'Edit KidsProfile' }));
    dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: /^All Libraries$/i }));
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenLastCalledWith('kids-1', {
        library_access_mode: 'all',
      });
    });
  });

  it('prunes stale deleted library IDs from badges, modal counters, and Edit Profile payloads while distinguishing libraries={[]} from omitted libraries prop', async () => {
    const soleStaleUser: User = {
      id: 'std-sole-stale',
      username: 'Orphaned',
      role: 'standard',
      has_pin: false,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-deleted'],
    };
    const partialStaleUser: User = {
      id: 'std-partial-stale',
      username: 'KidsAndStale',
      role: 'standard',
      has_pin: false,
      library_access_mode: 'selected',
      allowed_library_ids: ['lib-kids', 'lib-deleted'],
    };

    const cleanedKidsOnly: User = {
      ...partialStaleUser,
      allowed_library_ids: ['lib-kids'],
    };
    const cleanedKidsAndMovies: User = {
      ...partialStaleUser,
      allowed_library_ids: ['lib-kids', 'lib-movies'],
    };

    const updateSpy = vi
      .spyOn(api, 'updateUser')
      .mockResolvedValueOnce({ profile: cleanedKidsOnly })
      .mockResolvedValueOnce({ profile: cleanedKidsAndMovies });
    const onUsersChanged = vi.fn();

    const { rerender, unmount } = render(
      <UsersPanel
        users={[adminUser, soleStaleUser, partialStaleUser]}
        libraries={sampleLibraries}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );

    // Card badges prune 'lib-deleted': Orphaned -> No Libraries, KidsAndStale -> 1 Library
    expect(screen.getByText('No Libraries')).toBeInTheDocument();
    expect(screen.getByText('1 Library')).toBeInTheDocument();
    expect(screen.queryByText('2 Libraries')).not.toBeInTheDocument();

    // Open Edit modal on KidsAndStale -> counter shows "1 of 3 selected" (not "2 of 3 selected")
    fireEvent.click(screen.getByRole('button', { name: 'Edit KidsAndStale' }));
    let dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('1 of 3 selected')).toBeInTheDocument();

    // Saving immediately cleans up the pruned stale ID against raw editingUser.allowed_library_ids
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith('std-partial-stale', {
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids'],
      });
    });

    // Re-open with stale ID still on user prop, check Movies, and verify 'lib-deleted' is NOT sent
    fireEvent.click(screen.getByRole('button', { name: 'Edit KidsAndStale' }));
    dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByRole('checkbox', { name: 'Movies' }));
    expect(within(dialog).getByText('2 of 3 selected')).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole('button', { name: /Save Changes/i }));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenLastCalledWith('std-partial-stale', {
        library_access_mode: 'selected',
        allowed_library_ids: ['lib-kids', 'lib-movies'],
      });
    });

    // Zero libraries configured (libraries={[]}) still filters stale IDs -> No Libraries & 0 of 0 selected
    rerender(
      <UsersPanel
        users={[adminUser, soleStaleUser]}
        libraries={[]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );
    expect(screen.getByText('No Libraries')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Edit Orphaned' }));
    dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('0 of 0 selected')).toBeInTheDocument();

    unmount();

    // Standalone unit test omitting libraries prop (libraries === undefined) preserves raw count
    render(
      <UsersPanel
        users={[adminUser, soleStaleUser]}
        currentUser={adminUser}
        onUsersChanged={onUsersChanged}
      />
    );
    expect(screen.getByText('1 Library')).toBeInTheDocument();
  });
});
