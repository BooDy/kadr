import React, { useEffect, useId, useRef, useState } from 'react';
import {
  AlertTriangle,
  Check,
  Loader2,
  Lock,
  Pencil,
  Plus,
  Shield,
  Trash2,
  Unlock,
  Users,
  X,
} from 'lucide-react';
import { api, describeApiError } from '../../api/client';
import type {
  AdminUpdateUserPayload,
  CreateUserPayload,
  Library,
  LibraryAccessMode,
  User,
  UserRole,
} from '../../types';
import { AVATAR_PALETTE } from '../../utils/avatarPalette';

export interface UsersPanelProps {
  users: User[];
  libraries?: Library[];
  currentUser?: User | null;
  onUsersChanged: (users: User[]) => void;
  onCurrentUserUpdated?: (user: User) => void;
  onStatusMessage?: (type: 'success' | 'error' | 'warning', text: string) => void;
}

type EditPinAction = 'keep' | 'set' | 'remove';
type InvalidField = 'username' | 'pin' | null;

function normalizeLibraryIds(ids: string[]): string[] {
  return Array.from(new Set(ids.map((id) => id.trim()).filter(Boolean))).sort();
}

function filterKnownLibraryIds(
  ids: string[],
  knownLibraryIds: ReadonlySet<string> | null
): string[] {
  const normalized = normalizeLibraryIds(ids);
  if (!knownLibraryIds) {
    return normalized;
  }
  return normalized.filter((id) => knownLibraryIds.has(id));
}

function areStringArraysEqual(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

interface LibraryAccessFieldsetProps {
  idPrefix: string;
  role: UserRole;
  libraries?: Library[];
  accessMode: LibraryAccessMode;
  allowedIds: string[];
  onAccessModeChange: (mode: LibraryAccessMode) => void;
  onAllowedIdsChange: (ids: string[]) => void;
}

const LibraryAccessFieldset: React.FC<LibraryAccessFieldsetProps> = ({
  idPrefix,
  role,
  libraries,
  accessMode,
  allowedIds,
  onAccessModeChange,
  onAllowedIdsChange,
}) => {
  const librariesLoaded = libraries !== undefined;
  const resolvedLibraries = libraries ?? [];
  const libraryIdSet = librariesLoaded
    ? new Set(resolvedLibraries.map((lib) => lib.id))
    : null;
  const selectedIds = filterKnownLibraryIds(allowedIds, libraryIdSet);
  const selectedCount = selectedIds.length;

  const toggleLibrary = (libraryId: string, checked: boolean) => {
    if (checked) {
      onAllowedIdsChange(normalizeLibraryIds([...selectedIds, libraryId]));
    } else {
      onAllowedIdsChange(selectedIds.filter((id) => id !== libraryId));
    }
  };

  return (
    <fieldset className="space-y-2.5">
      <legend className="text-xs font-medium text-text-main">Library Access</legend>

      {role === 'admin' ? (
        <p className="text-xs text-muted bg-canvas/60 border border-border-subtle rounded-xl px-3 py-2.5">
          Administrators always have access to all libraries.
        </p>
      ) : (
        <div className="space-y-2.5">
          <div className="grid grid-cols-2 gap-1.5 p-1 rounded-xl bg-canvas border border-border-subtle">
            <button
              type="button"
              aria-pressed={accessMode === 'all'}
              onClick={() => onAccessModeChange('all')}
              className={`px-3 py-1.5 rounded-lg text-xs font-semibold transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                accessMode === 'all'
                  ? 'bg-accent text-canvas shadow-sm'
                  : 'text-muted hover:text-text-main'
              }`}
            >
              All Libraries
            </button>
            <button
              type="button"
              aria-pressed={accessMode === 'selected'}
              onClick={() => onAccessModeChange('selected')}
              className={`px-3 py-1.5 rounded-lg text-xs font-semibold transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                accessMode === 'selected'
                  ? 'bg-accent text-canvas shadow-sm'
                  : 'text-muted hover:text-text-main'
              }`}
            >
              Selected Libraries Only
            </button>
          </div>

          {accessMode === 'all' ? (
            <p className="text-xs text-muted">
              Can browse and stream all public libraries (and unlock private libraries with their
              PIN).
            </p>
          ) : (
            <div className="space-y-2">
              <div className="flex items-center justify-between text-xs">
                <span className="text-muted">
                  {librariesLoaded
                    ? `${selectedCount} of ${resolvedLibraries.length} selected`
                    : `${selectedCount} selected`}
                </span>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    disabled={!librariesLoaded || resolvedLibraries.length === 0}
                    onClick={() =>
                      onAllowedIdsChange(
                        normalizeLibraryIds(resolvedLibraries.map((lib) => lib.id))
                      )
                    }
                    className="text-accent hover:underline font-medium cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-highlight rounded px-1"
                  >
                    Select All
                  </button>
                  <span aria-hidden="true" className="text-border-subtle">
                    •
                  </span>
                  <button
                    type="button"
                    disabled={!librariesLoaded || selectedCount === 0}
                    onClick={() => onAllowedIdsChange([])}
                    className="text-muted hover:text-text-main hover:underline font-medium cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-highlight rounded px-1"
                  >
                    Clear
                  </button>
                </div>
              </div>

              <div className="max-h-44 overflow-y-auto space-y-1.5 rounded-xl bg-canvas/60 border border-border-subtle p-2">
                {!librariesLoaded ? (
                  <p className="text-xs text-muted px-2 py-2">
                    Library list unavailable — existing library grants will be preserved.
                  </p>
                ) : resolvedLibraries.length === 0 ? (
                  <p className="text-xs text-muted px-2 py-2">No libraries configured yet.</p>
                ) : (
                  resolvedLibraries.map((lib) => {
                    const checkboxId = `${idPrefix}-lib-${lib.id}`;
                    const isChecked = selectedIds.includes(lib.id);
                    return (
                      <div
                        key={lib.id}
                        className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg hover:bg-panel/60 transition-colors"
                      >
                        <div className="flex items-center gap-2.5 min-w-0 flex-1">
                          <input
                            id={checkboxId}
                            name="allowed_library_ids"
                            type="checkbox"
                            checked={isChecked}
                            onChange={(e) => toggleLibrary(lib.id, e.target.checked)}
                            className="h-4 w-4 rounded bg-canvas border-border-subtle accent-accent cursor-pointer shrink-0 focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                          />
                          <label
                            htmlFor={checkboxId}
                            className="text-sm font-medium text-text-main truncate cursor-pointer flex-1"
                          >
                            {lib.name}
                          </label>
                        </div>

                        <div className="flex items-center gap-1.5 shrink-0">
                          {lib.is_private && (
                            <span className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded-full font-semibold bg-highlight/15 text-highlight border border-highlight/30">
                              <Lock aria-hidden="true" className="w-2.5 h-2.5" />
                              Private
                            </span>
                          )}
                          <span className="text-[10px] px-1.5 py-0.5 rounded-full font-medium bg-canvas text-muted border border-border-subtle">
                            {lib.media_type}
                          </span>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>

              {librariesLoaded && selectedCount === 0 && resolvedLibraries.length > 0 && (
                <p className="text-xs text-amber-300">
                  No libraries selected — this profile will have an empty catalog until libraries
                  are granted.
                </p>
              )}

              <p className="text-xs text-muted">
                Private libraries still require entering their 4-digit library PIN to unlock.
              </p>
            </div>
          )}
        </div>
      )}
    </fieldset>
  );
};

function validateProfileName(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return 'Profile name cannot be empty.';
  }
  if (Array.from(trimmed).length > 64) {
    return 'Profile name cannot exceed 64 characters.';
  }
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) {
      return 'Profile name cannot contain control characters.';
    }
  }
  return null;
}

export const UsersPanel: React.FC<UsersPanelProps> = ({
  users,
  libraries,
  currentUser,
  onUsersChanged,
  onCurrentUserUpdated,
  onStatusMessage,
}) => {
  const baseId = useId();
  const knownLibraryIds =
    libraries !== undefined ? new Set(libraries.map((lib) => lib.id)) : null;

  // Create modal state
  const [isCreateOpen, setIsCreateOpen] = useState(false);
  const [createUsername, setCreateUsername] = useState('');
  const [createRole, setCreateRole] = useState<UserRole>('standard');
  const [createRequirePin, setCreateRequirePin] = useState(true);
  const [createPin, setCreatePin] = useState('');
  const [createColor, setCreateColor] = useState<string | null>(null);
  const [createAccessMode, setCreateAccessMode] = useState<LibraryAccessMode>('all');
  const [createAllowedIds, setCreateAllowedIds] = useState<string[]>([]);
  const [isCreating, setIsCreating] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);
  const [createInvalidField, setCreateInvalidField] = useState<InvalidField>(null);

  // Edit modal state
  const [editingUser, setEditingUser] = useState<User | null>(null);
  const [editUsername, setEditUsername] = useState('');
  const [editRole, setEditRole] = useState<UserRole>('standard');
  const [editColor, setEditColor] = useState<string | null>(null);
  const [editAccessMode, setEditAccessMode] = useState<LibraryAccessMode>('all');
  const [editAllowedIds, setEditAllowedIds] = useState<string[]>([]);
  const [editPinAction, setEditPinAction] = useState<EditPinAction>('keep');
  const [editPin, setEditPin] = useState('');
  const [isUpdating, setIsUpdating] = useState(false);
  const [editError, setEditError] = useState<string | null>(null);
  const [editInvalidField, setEditInvalidField] = useState<InvalidField>(null);

  // Delete confirmation modal state
  const [deletingUser, setDeletingUser] = useState<User | null>(null);
  const [isDeleting, setIsDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  // Refs for focus management
  const createNameRef = useRef<HTMLInputElement | null>(null);
  const createPinRef = useRef<HTMLInputElement | null>(null);
  const editNameRef = useRef<HTMLInputElement | null>(null);
  const editPinRef = useRef<HTMLInputElement | null>(null);
  const cancelDeleteRef = useRef<HTMLButtonElement | null>(null);

  const adminCount = users.filter((u) => u.role === 'admin').length;

  useEffect(() => {
    if (!isCreateOpen) return;
    const t = setTimeout(() => createNameRef.current?.focus(), 0);
    return () => clearTimeout(t);
  }, [isCreateOpen]);

  useEffect(() => {
    if (!editingUser) return;
    const t = setTimeout(() => editNameRef.current?.focus(), 0);
    return () => clearTimeout(t);
  }, [editingUser]);

  useEffect(() => {
    if (!deletingUser) return;
    const t = setTimeout(() => cancelDeleteRef.current?.focus(), 0);
    return () => clearTimeout(t);
  }, [deletingUser]);

  useEffect(() => {
    if (!isCreateOpen && !editingUser && !deletingUser) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (isCreateOpen && !isCreating) {
        e.stopPropagation();
        setIsCreateOpen(false);
      } else if (editingUser && !isUpdating) {
        e.stopPropagation();
        setEditingUser(null);
      } else if (deletingUser && !isDeleting) {
        e.stopPropagation();
        setDeletingUser(null);
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isCreateOpen, isCreating, editingUser, isUpdating, deletingUser, isDeleting]);

  const openCreateModal = () => {
    setCreateUsername('');
    setCreateRole('standard');
    setCreateRequirePin(true);
    setCreatePin('');
    setCreateColor(null);
    setCreateAccessMode('all');
    setCreateAllowedIds([]);
    setCreateError(null);
    setCreateInvalidField(null);
    setIsCreateOpen(true);
  };

  const closeCreateModal = () => {
    if (isCreating) return;
    setIsCreateOpen(false);
  };

  const openEditModal = (user: User) => {
    setEditingUser(user);
    setEditUsername(user.username);
    setEditRole(user.role);
    setEditColor(user.avatar_color ? user.avatar_color.toUpperCase() : null);
    const initialMode: LibraryAccessMode =
      user.role === 'standard' && user.library_access_mode === 'selected'
        ? 'selected'
        : 'all';
    setEditAccessMode(initialMode);
    setEditAllowedIds(
      initialMode === 'selected'
        ? filterKnownLibraryIds(user.allowed_library_ids ?? [], knownLibraryIds)
        : []
    );
    setEditPinAction('keep');
    setEditPin('');
    setEditError(null);
    setEditInvalidField(null);
  };

  const closeEditModal = () => {
    if (isUpdating) return;
    setEditingUser(null);
  };

  const openDeleteModal = (user: User) => {
    setDeletingUser(user);
    setDeleteError(null);
  };

  const closeDeleteModal = () => {
    if (isDeleting) return;
    setDeletingUser(null);
  };

  const effectiveCreateRequirePin = createRole === 'admin' || createRequirePin;

  const handleCreateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (isCreating) return;

    const nameErr = validateProfileName(createUsername);
    if (nameErr) {
      setCreateError(nameErr);
      setCreateInvalidField('username');
      createNameRef.current?.focus();
      return;
    }

    if (effectiveCreateRequirePin && !/^\d{4}$/.test(createPin)) {
      setCreateError('PIN must be exactly 4 numeric digits.');
      setCreateInvalidField('pin');
      createPinRef.current?.focus();
      return;
    }

    setIsCreating(true);
    setCreateError(null);
    setCreateInvalidField(null);

    try {
      const createPayload: CreateUserPayload = {
        username: createUsername.trim(),
        role: createRole,
        pin: effectiveCreateRequirePin ? createPin : undefined,
        avatar_color: createColor ?? undefined,
      };
      if (createRole === 'standard') {
        createPayload.library_access_mode = createAccessMode;
        if (createAccessMode === 'selected') {
          createPayload.allowed_library_ids = filterKnownLibraryIds(
            createAllowedIds,
            knownLibraryIds
          );
        }
      }
      const created = await api.createUser(createPayload);
      onUsersChanged([...users, created]);
      setIsCreateOpen(false);
      onStatusMessage?.('success', `User profile "${created.username}" created successfully.`);
    } catch (err: unknown) {
      setCreateError(describeApiError(err));
    } finally {
      setIsCreating(false);
    }
  };

  const handleEditSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editingUser || isUpdating) return;

    const nameErr = validateProfileName(editUsername);
    if (nameErr) {
      setEditError(nameErr);
      setEditInvalidField('username');
      editNameRef.current?.focus();
      return;
    }

    const userHasExistingPin = editingUser.has_pin !== false;
    const mustProvidePin = editRole === 'admin' && !userHasExistingPin;

    if (mustProvidePin || editPinAction === 'set') {
      if (!/^\d{4}$/.test(editPin)) {
        setEditError(
          mustProvidePin
            ? 'Administrator profiles require a 4-digit PIN.'
            : 'PIN must be exactly 4 numeric digits.'
        );
        setEditInvalidField('pin');
        editPinRef.current?.focus();
        return;
      }
    }

    const trimmedName = editUsername.trim();
    const initialColor = editingUser.avatar_color ? editingUser.avatar_color.toUpperCase() : null;
    const payload: AdminUpdateUserPayload = {};

    if (trimmedName !== editingUser.username) {
      payload.username = trimmedName;
    }
    if (editRole !== editingUser.role) {
      payload.role = editRole;
    }
    if (editColor !== initialColor) {
      payload.avatar_color = editColor;
    }

    if (mustProvidePin || editPinAction === 'set') {
      payload.pin = editPin;
    } else if (editPinAction === 'remove' && editRole === 'standard' && userHasExistingPin) {
      payload.clear_pin = true;
    }

    if (editRole === 'standard') {
      const initialAccessMode: LibraryAccessMode =
        editingUser.role === 'standard' && editingUser.library_access_mode === 'selected'
          ? 'selected'
          : 'all';
      const initialAllowedIds =
        initialAccessMode === 'selected'
          ? normalizeLibraryIds(editingUser.allowed_library_ids ?? [])
          : [];
      const nextAllowedIds = filterKnownLibraryIds(editAllowedIds, knownLibraryIds);

      if (editAccessMode === 'all') {
        if (editAccessMode !== initialAccessMode) {
          payload.library_access_mode = 'all';
        }
      } else if (
        editAccessMode !== initialAccessMode ||
        !areStringArraysEqual(nextAllowedIds, initialAllowedIds)
      ) {
        payload.library_access_mode = 'selected';
        payload.allowed_library_ids = nextAllowedIds;
      }
    }

    if (Object.keys(payload).length === 0) {
      setEditingUser(null);
      return;
    }

    setIsUpdating(true);
    setEditError(null);
    setEditInvalidField(null);

    try {
      const res = await api.updateUser(editingUser.id, payload);
      onUsersChanged(users.map((u) => (u.id === editingUser.id ? res.profile : u)));
      if (res.user) {
        onCurrentUserUpdated?.(res.user);
      }
      setEditingUser(null);
      onStatusMessage?.('success', `User profile "${res.profile.username}" updated successfully.`);
    } catch (err: unknown) {
      setEditError(describeApiError(err));
    } finally {
      setIsUpdating(false);
    }
  };

  const handleConfirmDelete = async () => {
    if (!deletingUser || isDeleting) return;

    setIsDeleting(true);
    setDeleteError(null);

    try {
      await api.deleteUser(deletingUser.id);
      const removedName = deletingUser.username;
      onUsersChanged(users.filter((u) => u.id !== deletingUser.id));
      setDeletingUser(null);
      onStatusMessage?.('success', `User profile "${removedName}" deleted.`);
    } catch (err: unknown) {
      setDeleteError(describeApiError(err));
    } finally {
      setIsDeleting(false);
    }
  };

  const createHeadingId = `${baseId}-create-heading`;
  const createNameId = `${baseId}-create-name`;
  const createRoleId = `${baseId}-create-role`;
  const createRequirePinId = `${baseId}-create-require-pin`;
  const createPinId = `${baseId}-create-pin`;
  const createErrorId = `${baseId}-create-error`;

  const editHeadingId = `${baseId}-edit-heading`;
  const editNameId = `${baseId}-edit-name`;
  const editRoleId = `${baseId}-edit-role`;
  const editRoleHintId = `${baseId}-edit-role-hint`;
  const editPinId = `${baseId}-edit-pin`;
  const editKeepRadioId = `${baseId}-edit-pin-keep`;
  const editSetRadioId = `${baseId}-edit-pin-set`;
  const editRemoveRadioId = `${baseId}-edit-pin-remove`;
  const editErrorId = `${baseId}-edit-error`;

  const deleteHeadingId = `${baseId}-delete-heading`;
  const deleteDescId = `${baseId}-delete-desc`;

  const editingHasPin = editingUser ? editingUser.has_pin !== false : true;
  const isEditingSoleAdmin = Boolean(
    editingUser && editingUser.role === 'admin' && adminCount <= 1
  );
  const editMustProvidePin = Boolean(
    editingUser && editRole === 'admin' && !editingHasPin
  );

  return (
    <div className="mt-8 space-y-6">
      <div className="flex items-center justify-between gap-4">
        <div>
          <h2 className="text-xl font-semibold text-text-main">Registered User Profiles</h2>
          <p className="text-muted text-sm mt-0.5">
            Manage household profiles, roles, avatar colors, and optional 4-digit PIN security.
          </p>
        </div>
        <button
          type="button"
          onClick={openCreateModal}
          className="flex items-center gap-2 px-4 py-2 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm transition-colors shadow-md cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight shrink-0"
        >
          <Plus aria-hidden="true" className="w-4 h-4" />
          Add User Profile
        </button>
      </div>

      {/* Profiles Grid */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
        {users.map((u) => {
          const hasPin = u.has_pin !== false;
          const isSelf = currentUser?.id === u.id;
          const isSoleAdmin = u.role === 'admin' && adminCount <= 1;
          const isDeleteDisabled = isSelf || isSoleAdmin;
          const deleteTitle = isSelf
            ? 'Cannot delete your own active profile'
            : isSoleAdmin
            ? 'Cannot delete the last administrator'
            : `Delete ${u.username}`;

          return (
            <div
              key={u.id}
              className="bg-panel border border-border-subtle rounded-xl p-5 flex items-center justify-between gap-3 hover:bg-panel-hover transition-colors shadow-sm"
            >
              <div className="flex items-center gap-3.5 min-w-0">
                <div
                  data-testid={`user-avatar-${u.id}`}
                  style={u.avatar_color ? { backgroundColor: u.avatar_color } : undefined}
                  className={`relative w-11 h-11 rounded-full flex items-center justify-center font-bold shrink-0 border border-border-subtle ${
                    u.avatar_color ? 'text-white' : 'bg-canvas text-accent'
                  }`}
                >
                  <span>{u.username.slice(0, 2).toUpperCase() || 'U'}</span>
                  {u.role === 'admin' && (
                    <span
                      title="Administrator"
                      className="absolute -top-1 -right-1 bg-cta text-white p-0.5 rounded-full border border-border-subtle"
                    >
                      <Shield aria-hidden="true" className="w-2.5 h-2.5" />
                    </span>
                  )}
                </div>

                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <h3 className="font-semibold text-text-main truncate">{u.username}</h3>
                    {isSelf && (
                      <span className="text-[10px] font-semibold uppercase tracking-wider px-1.5 py-0.5 rounded bg-accent/15 text-accent border border-accent/30 shrink-0">
                        You
                      </span>
                    )}
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5 mt-1">
                    {u.role === 'admin' ? (
                      <span className="text-[11px] px-2 py-0.5 rounded-full font-semibold bg-cta/20 text-accent border border-accent/30">
                        ADMIN
                      </span>
                    ) : (
                      <span className="text-[11px] px-2 py-0.5 rounded-full font-medium bg-canvas text-muted border border-border-subtle">
                        STANDARD
                      </span>
                    )}

                    {hasPin ? (
                      <span className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full font-medium bg-canvas/80 text-text-main border border-border-subtle">
                        <Lock aria-hidden="true" className="w-2.5 h-2.5 text-accent" />
                        PIN
                      </span>
                    ) : (
                      <span className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full font-medium bg-canvas/60 text-muted border border-border-subtle">
                        <Unlock aria-hidden="true" className="w-2.5 h-2.5 text-muted" />
                        No PIN
                      </span>
                    )}

                    {u.role === 'standard' &&
                      (() => {
                        const isSelectedMode = u.library_access_mode === 'selected';
                        const count = isSelectedMode
                          ? filterKnownLibraryIds(u.allowed_library_ids ?? [], knownLibraryIds)
                              .length
                          : 0;
                        if (!isSelectedMode) {
                          return (
                            <span className="text-[11px] px-2 py-0.5 rounded-full font-medium bg-canvas/80 text-text-main border border-border-subtle">
                              All Libraries
                            </span>
                          );
                        }
                        if (count === 0) {
                          return (
                            <span className="text-[11px] px-2 py-0.5 rounded-full font-semibold bg-amber-950/80 text-amber-300 border border-amber-500/40">
                              No Libraries
                            </span>
                          );
                        }
                        return (
                          <span className="text-[11px] px-2 py-0.5 rounded-full font-medium bg-accent/15 text-accent border border-accent/30">
                            {count} {count === 1 ? 'Library' : 'Libraries'}
                          </span>
                        );
                      })()}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  aria-label={`Edit ${u.username}`}
                  title={`Edit ${u.username}`}
                  onClick={() => openEditModal(u)}
                  className="p-2 text-muted hover:text-text-main hover:bg-canvas/80 rounded-xl border border-transparent hover:border-border-subtle transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  <Pencil aria-hidden="true" className="w-4 h-4" />
                </button>
                <button
                  type="button"
                  disabled={isDeleteDisabled}
                  aria-label={`Delete ${u.username}`}
                  title={deleteTitle}
                  onClick={() => openDeleteModal(u)}
                  className="p-2 text-muted hover:text-cta hover:bg-cta/10 rounded-xl border border-transparent hover:border-cta/30 transition-colors disabled:opacity-30 disabled:cursor-not-allowed cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  <Trash2 aria-hidden="true" className="w-4 h-4" />
                </button>
              </div>
            </div>
          );
        })}
      </div>

      {/* Create Profile Modal */}
      {isCreateOpen && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby={createHeadingId}
          onClick={closeCreateModal}
          className="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="bg-panel border border-border-subtle rounded-2xl max-w-md w-full p-6 shadow-2xl max-h-[90vh] overflow-y-auto"
          >
            <div className="flex items-center justify-between pb-4 border-b border-border-subtle">
              <h2
                id={createHeadingId}
                className="text-lg font-bold text-text-main flex items-center gap-2"
              >
                <Users aria-hidden="true" className="w-5 h-5 text-accent" />
                Add User Profile
              </h2>
              <button
                type="button"
                disabled={isCreating}
                aria-label="Close Add User Profile"
                onClick={closeCreateModal}
                className="p-1.5 text-muted hover:text-text-main rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight disabled:opacity-50"
              >
                <X aria-hidden="true" className="w-5 h-5" />
              </button>
            </div>

            <form onSubmit={handleCreateSubmit} noValidate className="mt-4 space-y-4">
              <div>
                <label
                  htmlFor={createNameId}
                  className="block text-xs font-medium text-text-main mb-1"
                >
                  Profile Name
                </label>
                <input
                  ref={createNameRef}
                  id={createNameId}
                  name="username"
                  type="text"
                  maxLength={64}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  placeholder="e.g. Layla, Kids"
                  aria-invalid={createInvalidField === 'username' ? 'true' : 'false'}
                  aria-describedby={
                    createInvalidField === 'username' && createError ? createErrorId : undefined
                  }
                  value={createUsername}
                  onChange={(e) => {
                    setCreateUsername(e.target.value);
                    if (createError) setCreateError(null);
                    if (createInvalidField) setCreateInvalidField(null);
                  }}
                  className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                />
              </div>

              <div>
                <label
                  htmlFor={createRoleId}
                  className="block text-xs font-medium text-text-main mb-1"
                >
                  Role
                </label>
                <select
                  id={createRoleId}
                  name="role"
                  value={createRole}
                  onChange={(e) => {
                    const nextRole = e.target.value as UserRole;
                    setCreateRole(nextRole);
                    if (nextRole === 'admin') {
                      setCreateRequirePin(true);
                    }
                    if (createError) setCreateError(null);
                    if (createInvalidField) setCreateInvalidField(null);
                  }}
                  className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  <option value="standard">Standard User</option>
                  <option value="admin">Administrator</option>
                </select>
              </div>

              {/* Library Access Controls */}
              <LibraryAccessFieldset
                idPrefix={`${baseId}-create`}
                role={createRole}
                libraries={libraries}
                accessMode={createAccessMode}
                allowedIds={createAllowedIds}
                onAccessModeChange={(mode) => {
                  setCreateAccessMode(mode);
                  if (createError) setCreateError(null);
                }}
                onAllowedIdsChange={(ids) => {
                  setCreateAllowedIds(ids);
                  if (createError) setCreateError(null);
                }}
              />

              {/* Avatar Color Swatches */}
              <fieldset className="space-y-2">
                <legend className="text-xs font-medium text-text-main">Avatar Color</legend>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    aria-pressed={createColor === null}
                    onClick={() => setCreateColor(null)}
                    className={`px-2.5 py-1 rounded-xl text-xs font-semibold border transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                      createColor === null
                        ? 'bg-accent/20 text-accent border-accent'
                        : 'bg-canvas text-muted hover:text-text-main border-border-subtle'
                    }`}
                  >
                    Default
                  </button>
                  {AVATAR_PALETTE.map((swatch) => {
                    const isSelected = createColor === swatch.hex;
                    return (
                      <button
                        key={swatch.hex}
                        type="button"
                        aria-label={swatch.label}
                        aria-pressed={isSelected}
                        title={swatch.label}
                        onClick={() => setCreateColor(swatch.hex)}
                        style={{ backgroundColor: swatch.hex }}
                        className={`h-7 w-7 rounded-full flex items-center justify-center border-2 transition-transform cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                          isSelected
                            ? 'border-white scale-110'
                            : 'border-border-subtle hover:scale-105'
                        }`}
                      >
                        {isSelected && (
                          <Check aria-hidden="true" className="w-3.5 h-3.5 text-white drop-shadow" />
                        )}
                      </button>
                    );
                  })}
                </div>
              </fieldset>

              {/* Optional / Locked PIN Toggle */}
              <div className="space-y-2 pt-1">
                <div className="flex items-center gap-2.5">
                  <input
                    id={createRequirePinId}
                    name="require_pin"
                    type="checkbox"
                    checked={effectiveCreateRequirePin}
                    disabled={createRole === 'admin'}
                    onChange={(e) => {
                      const next = e.target.checked;
                      setCreateRequirePin(next);
                      if (!next) {
                        setCreatePin('');
                      }
                      if (createError) setCreateError(null);
                      if (createInvalidField) setCreateInvalidField(null);
                    }}
                    className="h-4 w-4 rounded bg-canvas border-border-subtle accent-accent cursor-pointer disabled:opacity-60 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                  />
                  <label
                    htmlFor={createRequirePinId}
                    className="text-sm font-medium text-text-main cursor-pointer"
                  >
                    Require 4-digit PIN
                  </label>
                </div>
                <p className="text-xs text-muted">
                  {createRole === 'admin'
                    ? 'Administrators always require a 4-digit PIN.'
                    : effectiveCreateRequirePin
                    ? 'Prompts for a 4-digit PIN when selecting this profile.'
                    : 'Allows instant one-click sign-in on shared TVs.'}
                </p>
              </div>

              {effectiveCreateRequirePin && (
                <div>
                  <label
                    htmlFor={createPinId}
                    className="block text-xs font-medium text-text-main mb-1"
                  >
                    4-Digit PIN
                  </label>
                  <input
                    ref={createPinRef}
                    id={createPinId}
                    name="pin"
                    type="password"
                    inputMode="numeric"
                    autoComplete="new-password"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    maxLength={4}
                    placeholder="4 digits"
                    aria-invalid={createInvalidField === 'pin' ? 'true' : 'false'}
                    aria-describedby={
                      createInvalidField === 'pin' && createError ? createErrorId : undefined
                    }
                    value={createPin}
                    onChange={(e) => {
                      setCreatePin(e.target.value.replace(/\D/g, '').slice(0, 4));
                      if (createError) setCreateError(null);
                      if (createInvalidField) setCreateInvalidField(null);
                    }}
                    className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm font-mono tracking-widest text-text-main placeholder:text-muted focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                  />
                </div>
              )}

              {createError && (
                <div
                  id={createErrorId}
                  role="alert"
                  className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
                >
                  {createError}
                </div>
              )}

              <div className="pt-4 border-t border-border-subtle flex justify-end gap-3">
                <button
                  type="button"
                  disabled={isCreating}
                  onClick={closeCreateModal}
                  className="px-4 py-2 bg-panel-hover hover:bg-canvas text-text-main border border-border-subtle rounded-xl text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={isCreating}
                  className="flex items-center gap-2 px-4 py-2 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm transition-colors shadow-md disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  {isCreating && <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />}
                  <span>{isCreating ? 'Creating...' : 'Create Profile'}</span>
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Edit Profile Modal */}
      {editingUser && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby={editHeadingId}
          onClick={closeEditModal}
          className="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="bg-panel border border-border-subtle rounded-2xl max-w-md w-full p-6 shadow-2xl max-h-[90vh] overflow-y-auto"
          >
            <div className="flex items-center justify-between pb-4 border-b border-border-subtle">
              <h2
                id={editHeadingId}
                className="text-lg font-bold text-text-main flex items-center gap-2"
              >
                <Pencil aria-hidden="true" className="w-5 h-5 text-accent" />
                Edit User Profile
              </h2>
              <button
                type="button"
                disabled={isUpdating}
                aria-label="Close Edit User Profile"
                onClick={closeEditModal}
                className="p-1.5 text-muted hover:text-text-main rounded-xl cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight disabled:opacity-50"
              >
                <X aria-hidden="true" className="w-5 h-5" />
              </button>
            </div>

            <form onSubmit={handleEditSubmit} noValidate className="mt-4 space-y-4">
              <div>
                <label
                  htmlFor={editNameId}
                  className="block text-xs font-medium text-text-main mb-1"
                >
                  Profile Name
                </label>
                <input
                  ref={editNameRef}
                  id={editNameId}
                  name="username"
                  type="text"
                  maxLength={64}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  aria-invalid={editInvalidField === 'username' ? 'true' : 'false'}
                  aria-describedby={
                    editInvalidField === 'username' && editError ? editErrorId : undefined
                  }
                  value={editUsername}
                  onChange={(e) => {
                    setEditUsername(e.target.value);
                    if (editError) setEditError(null);
                    if (editInvalidField) setEditInvalidField(null);
                  }}
                  className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                />
              </div>

              <div>
                <label
                  htmlFor={editRoleId}
                  className="block text-xs font-medium text-text-main mb-1"
                >
                  Role
                </label>
                <select
                  id={editRoleId}
                  name="role"
                  disabled={isEditingSoleAdmin}
                  aria-describedby={isEditingSoleAdmin ? editRoleHintId : undefined}
                  value={editRole}
                  onChange={(e) => {
                    const nextRole = e.target.value as UserRole;
                    setEditRole(nextRole);
                    if (nextRole === 'admin' && editPinAction === 'remove') {
                      setEditPinAction('keep');
                    }
                    if (editError) setEditError(null);
                    if (editInvalidField) setEditInvalidField(null);
                  }}
                  className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main disabled:opacity-60 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  <option value="standard">Standard User</option>
                  <option value="admin">Administrator</option>
                </select>
                {isEditingSoleAdmin && (
                  <p id={editRoleHintId} className="text-xs text-highlight mt-1">
                    Last administrator — create or promote another admin before demoting.
                  </p>
                )}
              </div>

              {/* Library Access Controls */}
              <LibraryAccessFieldset
                idPrefix={`${baseId}-edit`}
                role={editRole}
                libraries={libraries}
                accessMode={editAccessMode}
                allowedIds={editAllowedIds}
                onAccessModeChange={(mode) => {
                  setEditAccessMode(mode);
                  if (editError) setEditError(null);
                }}
                onAllowedIdsChange={(ids) => {
                  setEditAllowedIds(ids);
                  if (editError) setEditError(null);
                }}
              />

              {/* Avatar Color Swatches */}
              <fieldset className="space-y-2">
                <legend className="text-xs font-medium text-text-main">Avatar Color</legend>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    aria-pressed={editColor === null}
                    onClick={() => setEditColor(null)}
                    className={`px-2.5 py-1 rounded-xl text-xs font-semibold border transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                      editColor === null
                        ? 'bg-accent/20 text-accent border-accent'
                        : 'bg-canvas text-muted hover:text-text-main border-border-subtle'
                    }`}
                  >
                    Default
                  </button>
                  {AVATAR_PALETTE.map((swatch) => {
                    const isSelected = editColor === swatch.hex;
                    return (
                      <button
                        key={swatch.hex}
                        type="button"
                        aria-label={swatch.label}
                        aria-pressed={isSelected}
                        title={swatch.label}
                        onClick={() => setEditColor(swatch.hex)}
                        style={{ backgroundColor: swatch.hex }}
                        className={`h-7 w-7 rounded-full flex items-center justify-center border-2 transition-transform cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                          isSelected
                            ? 'border-white scale-110'
                            : 'border-border-subtle hover:scale-105'
                        }`}
                      >
                        {isSelected && (
                          <Check aria-hidden="true" className="w-3.5 h-3.5 text-white drop-shadow" />
                        )}
                      </button>
                    );
                  })}
                </div>
              </fieldset>

              {/* PIN Management */}
              {editMustProvidePin ? (
                <div className="space-y-1.5">
                  <label
                    htmlFor={editPinId}
                    className="block text-xs font-medium text-text-main"
                  >
                    4-Digit PIN (Required for Administrator)
                  </label>
                  <p className="text-xs text-highlight">
                    Promoting a PIN-less profile to Administrator requires setting a 4-digit PIN.
                  </p>
                  <input
                    ref={editPinRef}
                    id={editPinId}
                    name="pin"
                    type="password"
                    inputMode="numeric"
                    autoComplete="new-password"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    maxLength={4}
                    placeholder="4 digits"
                    aria-invalid={editInvalidField === 'pin' ? 'true' : 'false'}
                    aria-describedby={
                      editInvalidField === 'pin' && editError ? editErrorId : undefined
                    }
                    value={editPin}
                    onChange={(e) => {
                      setEditPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                      if (editError) setEditError(null);
                      if (editInvalidField) setEditInvalidField(null);
                    }}
                    className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm font-mono tracking-widest text-text-main placeholder:text-muted focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                  />
                </div>
              ) : (
                <fieldset className="space-y-2">
                  <legend className="text-xs font-medium text-text-main">PIN Security</legend>

                  <div className="space-y-2">
                    <div className="flex items-center gap-2.5 p-2 rounded-xl bg-canvas/60 border border-border-subtle">
                      <input
                        id={editKeepRadioId}
                        type="radio"
                        name="edit_pin_action"
                        value="keep"
                        checked={editPinAction === 'keep'}
                        onChange={() => {
                          setEditPinAction('keep');
                          setEditPin('');
                          if (editError) setEditError(null);
                          if (editInvalidField) setEditInvalidField(null);
                        }}
                        className="h-4 w-4 accent-accent cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      />
                      <label
                        htmlFor={editKeepRadioId}
                        className="text-sm font-medium text-text-main cursor-pointer flex-1"
                      >
                        {editingHasPin ? 'Keep current PIN' : 'Keep without PIN'}
                      </label>
                    </div>

                    <div className="flex items-center gap-2.5 p-2 rounded-xl bg-canvas/60 border border-border-subtle">
                      <input
                        id={editSetRadioId}
                        type="radio"
                        name="edit_pin_action"
                        value="set"
                        checked={editPinAction === 'set'}
                        onChange={() => {
                          setEditPinAction('set');
                          if (editError) setEditError(null);
                          if (editInvalidField) setEditInvalidField(null);
                        }}
                        className="h-4 w-4 accent-accent cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      />
                      <label
                        htmlFor={editSetRadioId}
                        className="text-sm font-medium text-text-main cursor-pointer flex-1"
                      >
                        {editingHasPin ? 'Reset 4-digit PIN' : 'Set 4-digit PIN'}
                      </label>
                    </div>

                    {editRole === 'standard' && editingHasPin && (
                      <div className="flex items-center gap-2.5 p-2 rounded-xl bg-canvas/60 border border-border-subtle">
                        <input
                          id={editRemoveRadioId}
                          type="radio"
                          name="edit_pin_action"
                          value="remove"
                          checked={editPinAction === 'remove'}
                          onChange={() => {
                            setEditPinAction('remove');
                            setEditPin('');
                            if (editError) setEditError(null);
                            if (editInvalidField) setEditInvalidField(null);
                          }}
                          className="h-4 w-4 accent-accent cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                        />
                        <label
                          htmlFor={editRemoveRadioId}
                          className="text-sm font-medium text-text-main cursor-pointer flex-1"
                        >
                          Remove PIN (one-click sign in)
                        </label>
                      </div>
                    )}
                  </div>

                  {editPinAction === 'set' && (
                    <div className="pt-1.5">
                      <label
                        htmlFor={editPinId}
                        className="block text-xs font-medium text-text-main mb-1"
                      >
                        4-Digit PIN
                      </label>
                      <input
                        ref={editPinRef}
                        id={editPinId}
                        name="pin"
                        type="password"
                        inputMode="numeric"
                        autoComplete="new-password"
                        autoCorrect="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        maxLength={4}
                        placeholder="4 digits"
                        aria-invalid={editInvalidField === 'pin' ? 'true' : 'false'}
                        aria-describedby={
                          editInvalidField === 'pin' && editError ? editErrorId : undefined
                        }
                        value={editPin}
                        onChange={(e) => {
                          setEditPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                          if (editError) setEditError(null);
                          if (editInvalidField) setEditInvalidField(null);
                        }}
                        className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm font-mono tracking-widest text-text-main placeholder:text-muted focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                      />
                    </div>
                  )}
                </fieldset>
              )}

              {editError && (
                <div
                  id={editErrorId}
                  role="alert"
                  className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
                >
                  {editError}
                </div>
              )}

              <div className="pt-4 border-t border-border-subtle flex justify-end gap-3">
                <button
                  type="button"
                  disabled={isUpdating}
                  onClick={closeEditModal}
                  className="px-4 py-2 bg-panel-hover hover:bg-canvas text-text-main border border-border-subtle rounded-xl text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="submit"
                  disabled={isUpdating}
                  className="flex items-center gap-2 px-4 py-2 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm transition-colors shadow-md disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
                >
                  {isUpdating && <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />}
                  <span>{isUpdating ? 'Saving...' : 'Save Changes'}</span>
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Delete Confirmation Modal */}
      {deletingUser && (
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby={deleteHeadingId}
          aria-describedby={deleteDescId}
          onClick={closeDeleteModal}
          className="fixed inset-0 z-50 bg-black/80 backdrop-blur-sm flex items-center justify-center p-4"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="bg-panel border border-border-subtle rounded-2xl max-w-md w-full p-6 shadow-2xl space-y-4"
          >
            <div className="flex items-start gap-3">
              <div className="p-2.5 rounded-xl bg-cta/15 border border-cta/30 text-cta shrink-0">
                <AlertTriangle aria-hidden="true" className="w-5 h-5" />
              </div>
              <div>
                <h2 id={deleteHeadingId} className="text-lg font-bold text-text-main">
                  Delete Profile &ldquo;{deletingUser.username}&rdquo;?
                </h2>
                <p id={deleteDescId} className="text-sm text-muted mt-1">
                  This permanently removes <strong className="text-text-main">{deletingUser.username}</strong>,
                  their watch history, favorites, personal playlists, and custom layout overrides,
                  and immediately signs out any active sessions.
                </p>
              </div>
            </div>

            {deleteError && (
              <div
                role="alert"
                className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
              >
                {deleteError}
              </div>
            )}

            <div className="pt-3 border-t border-border-subtle flex justify-end gap-3">
              <button
                ref={cancelDeleteRef}
                type="button"
                disabled={isDeleting}
                onClick={closeDeleteModal}
                className="px-4 py-2 bg-panel-hover hover:bg-canvas text-text-main border border-border-subtle rounded-xl text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight disabled:opacity-50"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={isDeleting}
                onClick={handleConfirmDelete}
                className="flex items-center gap-2 px-4 py-2 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm transition-colors shadow-md disabled:opacity-50 cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
              >
                {isDeleting && <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />}
                <span>{isDeleting ? 'Deleting...' : 'Delete Profile'}</span>
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};

export default UsersPanel;
