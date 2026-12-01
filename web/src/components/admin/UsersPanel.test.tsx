import { describe, it, expect, beforeEach, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { UsersPanel } from './UsersPanel';
import { api } from '../../api/client';
import type { User } from '../../types';

describe('UsersPanel', () => {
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
});
