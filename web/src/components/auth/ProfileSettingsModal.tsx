import {
  useState,
  useEffect,
  useId,
  useRef,
  type FC,
  type FormEvent,
} from 'react';
import { X, Check, Loader2, Shield, Lock, Unlock } from 'lucide-react';
import { api, describeApiError } from '../../api/client';
import type { UpdateSelfProfilePayload, User } from '../../types';
import { AVATAR_PALETTE } from '../../utils/avatarPalette';

export interface ProfileSettingsModalProps {
  user: User;
  onClose: () => void;
  onUpdated: (user: User) => void;
}

type PinAction = 'keep' | 'change' | 'remove';
type InvalidField = 'username' | 'current_pin' | 'new_pin' | null;

export const ProfileSettingsModal: FC<ProfileSettingsModalProps> = ({
  user,
  onClose,
  onUpdated,
}) => {
  const baseId = useId();
  const headingId = `${baseId}-title`;
  const nameInputId = `${baseId}-username`;
  const currentPinId = `${baseId}-current-pin`;
  const newPinId = `${baseId}-new-pin`;
  const errorId = `${baseId}-error`;
  const keepRadioId = `${baseId}-pin-keep`;
  const changeRadioId = `${baseId}-pin-change`;
  const removeRadioId = `${baseId}-pin-remove`;

  const [username, setUsername] = useState(user.username);
  const [selectedColor, setSelectedColor] = useState<string | null>(
    user.avatar_color ? user.avatar_color.toUpperCase() : null
  );
  const [pinAction, setPinAction] = useState<PinAction>('keep');
  const [currentPin, setCurrentPin] = useState('');
  const [newPin, setNewPin] = useState('');
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [invalidField, setInvalidField] = useState<InvalidField>(null);

  const nameInputRef = useRef<HTMLInputElement | null>(null);
  const currentPinInputRef = useRef<HTMLInputElement | null>(null);
  const newPinInputRef = useRef<HTMLInputElement | null>(null);

  const hasExistingPin = user.has_pin !== false;
  const canRemovePin = user.role === 'standard' && hasExistingPin;

  useEffect(() => {
    setUsername(user.username);
    setSelectedColor(user.avatar_color ? user.avatar_color.toUpperCase() : null);
    setPinAction('keep');
    setCurrentPin('');
    setNewPin('');
    setIsSubmitting(false);
    setError(null);
    setInvalidField(null);
  }, [user]);

  useEffect(() => {
    const focusTimer = setTimeout(() => {
      nameInputRef.current?.focus();
    }, 0);
    return () => clearTimeout(focusTimer);
  }, []);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !isSubmitting) {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isSubmitting, onClose]);

  const clearValidationError = () => {
    if (error) setError(null);
    if (invalidField) setInvalidField(null);
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (isSubmitting) return;

    const trimmedName = username.trim();
    if (!trimmedName) {
      setError('Display name cannot be empty.');
      setInvalidField('username');
      nameInputRef.current?.focus();
      return;
    }
    if (trimmedName.length > 64) {
      setError('Display name cannot exceed 64 characters.');
      setInvalidField('username');
      nameInputRef.current?.focus();
      return;
    }
    for (let i = 0; i < trimmedName.length; i += 1) {
      const code = trimmedName.charCodeAt(i);
      if (code <= 0x1f || code === 0x7f) {
        setError('Display name cannot contain control characters.');
        setInvalidField('username');
        nameInputRef.current?.focus();
        return;
      }
    }

    if (pinAction === 'change') {
      if (hasExistingPin && !/^\d{4}$/.test(currentPin)) {
        setError('Current PIN must be exactly 4 digits.');
        setInvalidField('current_pin');
        currentPinInputRef.current?.focus();
        return;
      }
      if (!/^\d{4}$/.test(newPin)) {
        setError('New PIN must be exactly 4 digits.');
        setInvalidField('new_pin');
        newPinInputRef.current?.focus();
        return;
      }
    } else if (pinAction === 'remove') {
      if (hasExistingPin && !/^\d{4}$/.test(currentPin)) {
        setError('Current PIN must be exactly 4 digits to remove PIN.');
        setInvalidField('current_pin');
        currentPinInputRef.current?.focus();
        return;
      }
    }

    const payload: UpdateSelfProfilePayload = {};
    if (trimmedName !== user.username) {
      payload.username = trimmedName;
    }

    const initialColor = user.avatar_color ? user.avatar_color.toUpperCase() : null;
    if (selectedColor !== initialColor) {
      payload.avatar_color = selectedColor;
    }

    if (pinAction === 'change') {
      if (hasExistingPin) {
        payload.current_pin = currentPin;
      }
      payload.new_pin = newPin;
    } else if (pinAction === 'remove') {
      if (hasExistingPin) {
        payload.current_pin = currentPin;
      }
      payload.clear_pin = true;
    }

    if (Object.keys(payload).length === 0) {
      onClose();
      return;
    }

    setIsSubmitting(true);
    setError(null);
    setInvalidField(null);

    try {
      const res = await api.updateMyProfile(payload);
      onUpdated(res.user);
      onClose();
    } catch (err: unknown) {
      setError(describeApiError(err));
    } finally {
      setIsSubmitting(false);
    }
  };

  const previewInitials = (username.trim() || user.username).slice(0, 2) || 'U';

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby={headingId}
      onClick={() => {
        if (!isSubmitting) onClose();
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 backdrop-blur-sm p-4"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-lg rounded-2xl border border-border-subtle bg-panel p-6 sm:p-7 text-text-main shadow-2xl max-h-[90vh] overflow-y-auto"
      >
        {/* Modal Header */}
        <div className="flex items-center justify-between border-b border-border-subtle pb-4 mb-5">
          <div>
            <h2 id={headingId} className="text-lg sm:text-xl font-bold text-text-main">
              Profile Settings
            </h2>
            <p className="text-xs text-muted mt-0.5">
              Customize your display name, avatar badge color, and PIN security.
            </p>
          </div>
          <button
            type="button"
            disabled={isSubmitting}
            aria-label="Close Profile Settings"
            onClick={onClose}
            className="p-1.5 rounded-xl text-muted hover:text-text-main hover:bg-panel-hover border border-transparent hover:border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
          >
            <X aria-hidden="true" className="w-5 h-5" />
          </button>
        </div>

        <form onSubmit={handleSubmit} noValidate className="space-y-5">
          {/* Live Avatar + Display Name */}
          <div className="flex items-center gap-4">
            <div
              style={selectedColor ? { backgroundColor: selectedColor } : undefined}
              className={`relative h-16 w-16 shrink-0 rounded-xl p-0.5 ${
                selectedColor
                  ? ''
                  : 'bg-gradient-to-tr from-accent via-cta to-highlight'
              } shadow-md`}
            >
              <div className="h-full w-full rounded-[10px] bg-canvas flex items-center justify-center">
                <span className="text-xl font-black uppercase tracking-wider text-text-main">
                  {previewInitials}
                </span>
              </div>
              {user.role === 'admin' && (
                <div
                  title="Administrator Profile"
                  className="absolute -top-1.5 -right-1.5 bg-cta text-white p-1 rounded-full border border-border-subtle"
                >
                  <Shield aria-hidden="true" className="h-3 w-3" />
                </div>
              )}
            </div>

            <div className="flex-1 space-y-1.5">
              <label
                htmlFor={nameInputId}
                className="block text-xs font-medium uppercase tracking-wider text-muted"
              >
                Display Name
              </label>
              <input
                ref={nameInputRef}
                id={nameInputId}
                name="username"
                type="text"
                maxLength={64}
                autoComplete="nickname"
                aria-invalid={invalidField === 'username' ? 'true' : 'false'}
                aria-describedby={invalidField === 'username' && error ? errorId : undefined}
                value={username}
                onChange={(e) => {
                  setUsername(e.target.value);
                  clearValidationError();
                }}
                className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              />
            </div>
          </div>

          {/* Avatar Color Swatches */}
          <fieldset className="space-y-2.5">
            <legend className="text-xs font-medium uppercase tracking-wider text-muted">
              Avatar Color
            </legend>
            <div className="flex flex-wrap items-center gap-2.5">
              <button
                type="button"
                aria-pressed={selectedColor === null}
                onClick={() => {
                  setSelectedColor(null);
                  clearValidationError();
                }}
                className={`px-3 py-1.5 rounded-xl text-xs font-semibold border transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                  selectedColor === null
                    ? 'bg-accent/20 text-accent border-accent'
                    : 'bg-canvas text-muted hover:text-text-main border-border-subtle'
                }`}
              >
                Default
              </button>

              {AVATAR_PALETTE.map((swatch) => {
                const isSelected = selectedColor === swatch.hex;
                return (
                  <button
                    key={swatch.hex}
                    type="button"
                    aria-label={swatch.label}
                    aria-pressed={isSelected}
                    title={swatch.label}
                    onClick={() => {
                      setSelectedColor(swatch.hex);
                      clearValidationError();
                    }}
                    style={{ backgroundColor: swatch.hex }}
                    className={`h-8 w-8 rounded-full flex items-center justify-center border-2 transition-transform cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none ${
                      isSelected
                        ? 'border-white scale-110'
                        : 'border-border-subtle hover:scale-105'
                    }`}
                  >
                    {isSelected && (
                      <Check aria-hidden="true" className="w-4 h-4 text-white drop-shadow" />
                    )}
                  </button>
                );
              })}
            </div>
          </fieldset>

          {/* PIN Security */}
          <fieldset className="space-y-2.5">
            <legend className="text-xs font-medium uppercase tracking-wider text-muted flex items-center gap-1.5">
              {hasExistingPin ? (
                <Lock aria-hidden="true" className="w-3.5 h-3.5 text-accent" />
              ) : (
                <Unlock aria-hidden="true" className="w-3.5 h-3.5 text-muted" />
              )}
              <span>PIN Security</span>
            </legend>

            <div className="space-y-2">
              <div className="flex items-center gap-2.5 p-2.5 rounded-xl bg-canvas/60 border border-border-subtle">
                <input
                  id={keepRadioId}
                  type="radio"
                  name="pin_action"
                  value="keep"
                  checked={pinAction === 'keep'}
                  onChange={() => {
                    setPinAction('keep');
                    setCurrentPin('');
                    setNewPin('');
                    clearValidationError();
                  }}
                  className="h-4 w-4 accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
                <label
                  htmlFor={keepRadioId}
                  className="text-sm font-medium text-text-main cursor-pointer flex-1"
                >
                  Keep unchanged
                </label>
              </div>

              <div className="flex items-center gap-2.5 p-2.5 rounded-xl bg-canvas/60 border border-border-subtle">
                <input
                  id={changeRadioId}
                  type="radio"
                  name="pin_action"
                  value="change"
                  checked={pinAction === 'change'}
                  onChange={() => {
                    setPinAction('change');
                    clearValidationError();
                  }}
                  className="h-4 w-4 accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
                <label
                  htmlFor={changeRadioId}
                  className="text-sm font-medium text-text-main cursor-pointer flex-1"
                >
                  {hasExistingPin ? 'Change 4-digit PIN' : 'Set 4-digit PIN'}
                </label>
              </div>

              {canRemovePin && (
                <div className="flex items-center gap-2.5 p-2.5 rounded-xl bg-canvas/60 border border-border-subtle">
                  <input
                    id={removeRadioId}
                    type="radio"
                    name="pin_action"
                    value="remove"
                    checked={pinAction === 'remove'}
                    onChange={() => {
                      setPinAction('remove');
                      setNewPin('');
                      clearValidationError();
                    }}
                    className="h-4 w-4 accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                  />
                  <label
                    htmlFor={removeRadioId}
                    className="text-sm font-medium text-text-main cursor-pointer flex-1"
                  >
                    Remove PIN (one-click sign in)
                  </label>
                </div>
              )}
            </div>

            {pinAction === 'change' && (
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2">
                {hasExistingPin && (
                  <div className="space-y-1.5">
                    <label
                      htmlFor={currentPinId}
                      className="block text-xs font-medium uppercase tracking-wider text-muted"
                    >
                      Current PIN
                    </label>
                    <input
                      ref={currentPinInputRef}
                      id={currentPinId}
                      name="current_pin"
                      type="password"
                      inputMode="numeric"
                      autoComplete="current-password"
                      maxLength={4}
                      placeholder="4 digits"
                      aria-invalid={invalidField === 'current_pin' ? 'true' : 'false'}
                      aria-describedby={
                        invalidField === 'current_pin' && error ? errorId : undefined
                      }
                      value={currentPin}
                      onChange={(e) => {
                        setCurrentPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                        clearValidationError();
                      }}
                      className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                    />
                  </div>
                )}

                <div className="space-y-1.5">
                  <label
                    htmlFor={newPinId}
                    className="block text-xs font-medium uppercase tracking-wider text-muted"
                  >
                    New PIN
                  </label>
                  <input
                    ref={newPinInputRef}
                    id={newPinId}
                    name="new_pin"
                    type="password"
                    inputMode="numeric"
                    autoComplete="new-password"
                    maxLength={4}
                    placeholder="4 digits"
                    aria-invalid={invalidField === 'new_pin' ? 'true' : 'false'}
                    aria-describedby={
                      invalidField === 'new_pin' && error ? errorId : undefined
                    }
                    value={newPin}
                    onChange={(e) => {
                      setNewPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                      clearValidationError();
                    }}
                    className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                  />
                </div>
              </div>
            )}

            {pinAction === 'remove' && hasExistingPin && (
              <div className="pt-2 space-y-1.5">
                <label
                  htmlFor={currentPinId}
                  className="block text-xs font-medium uppercase tracking-wider text-muted"
                >
                  Current PIN
                </label>
                <input
                  ref={currentPinInputRef}
                  id={currentPinId}
                  name="current_pin"
                  type="password"
                  inputMode="numeric"
                  autoComplete="current-password"
                  maxLength={4}
                  placeholder="Enter 4-digit PIN to confirm removal"
                  aria-invalid={invalidField === 'current_pin' ? 'true' : 'false'}
                  aria-describedby={
                    invalidField === 'current_pin' && error ? errorId : undefined
                  }
                  value={currentPin}
                  onChange={(e) => {
                    setCurrentPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                    clearValidationError();
                  }}
                  className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
              </div>
            )}
          </fieldset>

          {error && (
            <div
              id={errorId}
              role="alert"
              className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
            >
              {error}
            </div>
          )}

          {/* Footer Actions */}
          <div className="flex items-center justify-end gap-3 pt-3 border-t border-border-subtle">
            <button
              type="button"
              disabled={isSubmitting}
              onClick={onClose}
              className="px-4 py-2 rounded-xl text-xs sm:text-sm font-semibold text-muted hover:text-text-main hover:bg-panel-hover border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={isSubmitting}
              className="flex items-center gap-2 px-5 py-2 rounded-xl text-xs sm:text-sm font-semibold bg-cta hover:bg-cta-hover text-text-main transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
            >
              {isSubmitting && (
                <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />
              )}
              <span>Save Changes</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
};

export default ProfileSettingsModal;
