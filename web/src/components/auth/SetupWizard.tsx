import {
  useState,
  useEffect,
  useId,
  useRef,
  type FC,
  type FormEvent,
} from 'react';
import {
  Check,
  Folder,
  FolderPlus,
  Loader2,
  Lock,
  Server,
  Shield,
  Sparkles,
  X,
} from 'lucide-react';
import { api, ApiError, describeApiError } from '../../api/client';
import type { InitialSetupResponse, MediaType, User } from '../../types';
import { AVATAR_PALETTE } from '../../utils/avatarPalette';
import { FolderPickerModal } from '../admin/FolderPickerModal';

export interface SetupWizardProps {
  initialServerName?: string;
  onComplete: (token: string, user: User) => void;
  onAlreadyConfigured: () => void;
}

type Step1InvalidField = 'server_name' | 'username' | 'pin' | 'confirm_pin' | null;
type Step2InvalidField = 'library_name' | 'library_paths' | 'library_pin' | null;

function hasControlChars(input: string): boolean {
  for (let i = 0; i < input.length; i += 1) {
    const code = input.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) {
      return true;
    }
  }
  return false;
}

function isAlreadyConfiguredError(err: unknown): boolean {
  if (err instanceof ApiError) {
    if (err.status === 409 || err.code === 'SETUP_ALREADY_COMPLETED') {
      return true;
    }
    if (
      err.details &&
      typeof err.details === 'object' &&
      'code' in err.details &&
      (err.details as { code?: unknown }).code === 'SETUP_ALREADY_COMPLETED'
    ) {
      return true;
    }
  }
  if (err && typeof err === 'object') {
    if ('status' in err && (err as { status?: unknown }).status === 409) {
      return true;
    }
    if (
      'code' in err &&
      (err as { code?: unknown }).code === 'SETUP_ALREADY_COMPLETED'
    ) {
      return true;
    }
  }
  return false;
}

export const SetupWizard: FC<SetupWizardProps> = ({
  initialServerName = 'Kadr Media Server',
  onComplete,
  onAlreadyConfigured,
}) => {
  const baseId = useId();
  const step1HeadingId = `${baseId}-step1-heading`;
  const step2HeadingId = `${baseId}-step2-heading`;
  const serverNameId = `${baseId}-server-name`;
  const usernameId = `${baseId}-username`;
  const pinId = `${baseId}-pin`;
  const confirmPinId = `${baseId}-confirm-pin`;
  const step1ErrorId = `${baseId}-step1-error`;

  const libraryNameId = `${baseId}-lib-name`;
  const mediaTypeId = `${baseId}-media-type`;
  const privateToggleId = `${baseId}-private-lib`;
  const libraryPinId = `${baseId}-lib-pin`;
  const step2ErrorId = `${baseId}-step2-error`;

  const [step, setStep] = useState<1 | 2>(1);
  const [setupResult, setSetupResult] = useState<InitialSetupResponse | null>(null);

  // Step 1 state
  const [serverName, setServerName] = useState(initialServerName || 'Kadr Media Server');
  const [hasEditedServerName, setHasEditedServerName] = useState(false);
  const [username, setUsername] = useState('admin');
  const [selectedColor, setSelectedColor] = useState<string | null>(null);
  const [pin, setPin] = useState('');
  const [confirmPin, setConfirmPin] = useState('');
  const [isSubmittingStep1, setIsSubmittingStep1] = useState(false);
  const [step1Error, setStep1Error] = useState<string | null>(null);
  const [step1InvalidField, setStep1InvalidField] = useState<Step1InvalidField>(null);

  // Step 2 state
  const [libraryName, setLibraryName] = useState('');
  const [mediaType, setMediaType] = useState<MediaType>('movie');
  const [libraryPaths, setLibraryPaths] = useState<string[]>([]);
  const [isPickerOpen, setIsPickerOpen] = useState(false);
  const [isPrivate, setIsPrivate] = useState(false);
  const [libraryPin, setLibraryPin] = useState('');
  const [isSubmittingStep2, setIsSubmittingStep2] = useState(false);
  const [step2Error, setStep2Error] = useState<string | null>(null);
  const [step2InvalidField, setStep2InvalidField] = useState<Step2InvalidField>(null);

  const serverNameRef = useRef<HTMLInputElement | null>(null);
  const usernameRef = useRef<HTMLInputElement | null>(null);
  const pinRef = useRef<HTMLInputElement | null>(null);
  const confirmPinRef = useRef<HTMLInputElement | null>(null);

  const step2HeadingRef = useRef<HTMLHeadingElement | null>(null);
  const libraryNameRef = useRef<HTMLInputElement | null>(null);
  const browseFoldersBtnRef = useRef<HTMLButtonElement | null>(null);
  const libraryPinRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!hasEditedServerName && initialServerName) {
      setServerName(initialServerName);
    }
  }, [hasEditedServerName, initialServerName]);

  useEffect(() => {
    if (step === 2) {
      step2HeadingRef.current?.focus();
    }
  }, [step]);

  const clearStep1Validation = () => {
    if (step1Error) setStep1Error(null);
    if (step1InvalidField) setStep1InvalidField(null);
  };

  const clearStep2Validation = () => {
    if (step2Error) setStep2Error(null);
    if (step2InvalidField) setStep2InvalidField(null);
  };

  const handleStep1Submit = async (e: FormEvent) => {
    e.preventDefault();
    if (isSubmittingStep1) return;

    const trimmedServer = serverName.trim();
    if (!trimmedServer || trimmedServer.length > 80 || hasControlChars(trimmedServer)) {
      setStep1Error('Please enter a valid server name (1–80 characters, no control characters).');
      setStep1InvalidField('server_name');
      serverNameRef.current?.focus();
      return;
    }

    const trimmedUser = username.trim();
    if (!trimmedUser || trimmedUser.length > 64 || hasControlChars(trimmedUser)) {
      setStep1Error('Please enter a valid administrator name (1–64 characters, no control characters).');
      setStep1InvalidField('username');
      usernameRef.current?.focus();
      return;
    }

    if (!/^\d{4}$/.test(pin)) {
      setStep1Error('Administrator PIN must be exactly 4 digits.');
      setStep1InvalidField('pin');
      pinRef.current?.focus();
      return;
    }

    if (confirmPin !== pin) {
      setStep1Error('Confirm PIN does not match the 4-digit PIN.');
      setStep1InvalidField('confirm_pin');
      confirmPinRef.current?.focus();
      return;
    }

    setIsSubmittingStep1(true);
    setStep1Error(null);
    setStep1InvalidField(null);

    try {
      const res = await api.completeSetup({
        server_name: trimmedServer,
        username: trimmedUser,
        pin,
        ...(selectedColor ? { avatar_color: selectedColor } : {}),
      });
      setSetupResult(res);
      setStep(2);
    } catch (err: unknown) {
      if (isAlreadyConfiguredError(err)) {
        onAlreadyConfigured();
        return;
      }
      setStep1Error(describeApiError(err));
    } finally {
      setIsSubmittingStep1(false);
    }
  };

  const handleStep2Submit = async (e: FormEvent) => {
    e.preventDefault();
    if (isSubmittingStep2 || !setupResult) return;

    const trimmedLibName = libraryName.trim();
    if (!trimmedLibName) {
      setStep2Error('Please enter a library name.');
      setStep2InvalidField('library_name');
      libraryNameRef.current?.focus();
      return;
    }

    if (libraryPaths.length === 0) {
      setStep2Error('Please select at least one server folder, or click "Skip for now".');
      setStep2InvalidField('library_paths');
      browseFoldersBtnRef.current?.focus();
      return;
    }

    if (isPrivate && !/^\d{4}$/.test(libraryPin)) {
      setStep2Error('Private library PIN must be exactly 4 digits.');
      setStep2InvalidField('library_pin');
      libraryPinRef.current?.focus();
      return;
    }

    setIsSubmittingStep2(true);
    setStep2Error(null);
    setStep2InvalidField(null);

    try {
      await api.createLibrary({
        name: trimmedLibName,
        paths: libraryPaths,
        media_type: mediaType,
        is_private: isPrivate,
        pin: isPrivate ? libraryPin : undefined,
      });
      onComplete(setupResult.token, setupResult.user);
    } catch (err: unknown) {
      setStep2Error(describeApiError(err));
    } finally {
      setIsSubmittingStep2(false);
    }
  };

  const handleSkipStep2 = () => {
    if (!setupResult || isSubmittingStep2) return;
    onComplete(setupResult.token, setupResult.user);
  };

  const previewInitials = (username.trim() || 'AD').slice(0, 2);

  return (
    <div className="w-full max-w-xl mx-auto py-6 px-4 text-text-main">
      {/* Brand & Multi-Step Progress Header */}
      <div className="text-center mb-6 flex flex-col items-center">
        <img
          src="/kadr-logo-ui.png"
          alt="KADR Logo"
          className="h-16 w-16 object-contain drop-shadow-2xl mb-3"
        />
        <span className="inline-flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-widest text-accent bg-accent/10 border border-accent/25 rounded-full px-3 py-1 mb-2">
          <Sparkles aria-hidden="true" className="w-3.5 h-3.5" />
          First-Run Onboarding
        </span>
        <p className="text-xs sm:text-sm text-muted max-w-md">
          Configure your Kadr server identity, create your administrator profile, and connect your media folders.
        </p>
      </div>

      <nav aria-label="Setup progress" className="mb-6">
        <ol className="grid grid-cols-2 gap-3">
          <li
            aria-current={step === 1 ? 'step' : undefined}
            className={`flex items-center gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs font-semibold transition-colors ${
              step === 1
                ? 'bg-panel border-accent/60 text-text-main shadow-sm'
                : 'bg-panel/60 border-border-subtle text-accent'
            }`}
          >
            <span
              className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[11px] font-bold ${
                step === 1
                  ? 'bg-cta text-white'
                  : 'bg-accent/20 text-accent border border-accent/40'
              }`}
            >
              {step > 1 ? <Check aria-hidden="true" className="w-3.5 h-3.5" /> : '1'}
            </span>
            <span className="truncate">Server &amp; Admin</span>
          </li>

          <li
            aria-current={step === 2 ? 'step' : undefined}
            className={`flex items-center gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs font-semibold transition-colors ${
              step === 2
                ? 'bg-panel border-accent/60 text-text-main shadow-sm'
                : 'bg-canvas/60 border-border-subtle text-muted'
            }`}
          >
            <span
              className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[11px] font-bold ${
                step === 2
                  ? 'bg-cta text-white'
                  : 'bg-panel text-muted border border-border-subtle'
              }`}
            >
              2
            </span>
            <span className="truncate">Media Library</span>
          </li>
        </ol>
      </nav>

      {/* Step 1: Server Name & Administrator Profile */}
      {step === 1 && (
        <div className="rounded-2xl border border-border-subtle bg-panel p-6 sm:p-8 shadow-2xl">
          <div className="border-b border-border-subtle pb-4 mb-5">
            <h1
              id={step1HeadingId}
              className="text-xl sm:text-2xl font-extrabold tracking-tight text-text-main flex items-center gap-2.5"
            >
              <Server aria-hidden="true" className="w-5 h-5 text-accent shrink-0" />
              Welcome to Kadr
            </h1>
            <p className="text-xs sm:text-sm text-muted mt-1">
              Name your server and choose a 4-digit PIN for the initial administrator profile. No default passwords exist.
            </p>
          </div>

          <form
            aria-labelledby={step1HeadingId}
            onSubmit={handleStep1Submit}
            noValidate
            className="space-y-5"
          >
            {/* Server Name */}
            <div className="space-y-1.5">
              <label
                htmlFor={serverNameId}
                className="block text-xs font-semibold uppercase tracking-wider text-text-main"
              >
                Server Name
              </label>
              <input
                ref={serverNameRef}
                id={serverNameId}
                name="server_name"
                type="text"
                required
                maxLength={80}
                enterKeyHint="next"
                aria-invalid={step1InvalidField === 'server_name' ? 'true' : 'false'}
                aria-describedby={
                  step1InvalidField === 'server_name' && step1Error ? step1ErrorId : undefined
                }
                value={serverName}
                onChange={(e) => {
                  setHasEditedServerName(true);
                  setServerName(e.target.value);
                  clearStep1Validation();
                }}
                placeholder="e.g. Living Room Cinema"
                className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              />
              <p className="text-xs text-muted">
                Shown during local network autodiscovery on Smart TVs and mobile apps (1–80 characters).
              </p>
            </div>

            {/* Live Avatar + Administrator Name */}
            <div className="flex items-center gap-4 pt-1">
              <div
                style={selectedColor ? { backgroundColor: selectedColor } : undefined}
                className={`relative h-16 w-16 shrink-0 rounded-xl p-0.5 ${
                  selectedColor ? '' : 'bg-gradient-to-tr from-accent via-cta to-highlight'
                } shadow-md`}
              >
                <div className="h-full w-full rounded-[10px] bg-canvas flex items-center justify-center">
                  <span className="text-xl font-black uppercase tracking-wider text-text-main">
                    {previewInitials}
                  </span>
                </div>
                <div
                  title="Administrator Profile"
                  className="absolute -top-1.5 -right-1.5 bg-cta text-white p-1 rounded-full border border-border-subtle"
                >
                  <Shield aria-hidden="true" className="h-3 w-3" />
                </div>
              </div>

              <div className="flex-1 space-y-1.5">
                <label
                  htmlFor={usernameId}
                  className="block text-xs font-semibold uppercase tracking-wider text-text-main"
                >
                  Administrator Name
                </label>
                <input
                  ref={usernameRef}
                  id={usernameId}
                  name="username"
                  type="text"
                  required
                  maxLength={64}
                  autoComplete="username"
                  autoCorrect="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  enterKeyHint="next"
                  aria-invalid={step1InvalidField === 'username' ? 'true' : 'false'}
                  aria-describedby={
                    step1InvalidField === 'username' && step1Error ? step1ErrorId : undefined
                  }
                  value={username}
                  onChange={(e) => {
                    setUsername(e.target.value);
                    clearStep1Validation();
                  }}
                  placeholder="admin"
                  className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
              </div>
            </div>

            {/* Avatar Color Swatches */}
            <fieldset className="space-y-2.5">
              <legend className="text-xs font-semibold uppercase tracking-wider text-muted">
                Avatar Color
              </legend>
              <div className="flex flex-wrap items-center gap-2.5">
                <button
                  type="button"
                  aria-pressed={selectedColor === null}
                  onClick={() => {
                    setSelectedColor(null);
                    clearStep1Validation();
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
                        clearStep1Validation();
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

            {/* 4-Digit Admin PIN + Confirm PIN */}
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div className="space-y-1.5">
                <label
                  htmlFor={pinId}
                  className="block text-xs font-semibold uppercase tracking-wider text-text-main"
                >
                  4-Digit Admin PIN
                </label>
                <input
                  ref={pinRef}
                  id={pinId}
                  name="pin"
                  type="password"
                  required
                  inputMode="numeric"
                  autoComplete="new-password"
                  maxLength={4}
                  enterKeyHint="next"
                  placeholder="4 digits"
                  aria-invalid={step1InvalidField === 'pin' ? 'true' : 'false'}
                  aria-describedby={
                    step1InvalidField === 'pin' && step1Error ? step1ErrorId : undefined
                  }
                  value={pin}
                  onChange={(e) => {
                    setPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                    clearStep1Validation();
                  }}
                  className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
              </div>

              <div className="space-y-1.5">
                <label
                  htmlFor={confirmPinId}
                  className="block text-xs font-semibold uppercase tracking-wider text-text-main"
                >
                  Confirm PIN
                </label>
                <input
                  ref={confirmPinRef}
                  id={confirmPinId}
                  name="confirm_pin"
                  type="password"
                  required
                  inputMode="numeric"
                  autoComplete="new-password"
                  maxLength={4}
                  enterKeyHint="done"
                  placeholder="Re-enter 4 digits"
                  aria-invalid={step1InvalidField === 'confirm_pin' ? 'true' : 'false'}
                  aria-describedby={
                    step1InvalidField === 'confirm_pin' && step1Error ? step1ErrorId : undefined
                  }
                  value={confirmPin}
                  onChange={(e) => {
                    setConfirmPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                    clearStep1Validation();
                  }}
                  className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                />
              </div>
            </div>

            {step1Error && (
              <div
                id={step1ErrorId}
                role="alert"
                className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
              >
                {step1Error}
              </div>
            )}

            <div className="pt-4 border-t border-border-subtle flex justify-end">
              <button
                type="submit"
                disabled={isSubmittingStep1}
                className="w-full sm:w-auto flex items-center justify-center gap-2 px-6 py-2.5 rounded-xl text-sm font-semibold bg-cta hover:bg-cta-hover text-white shadow-md transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
              >
                {isSubmittingStep1 && (
                  <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />
                )}
                <span>Continue to Media Library</span>
              </button>
            </div>
          </form>
        </div>
      )}

      {/* Step 2: Optional First Media Library */}
      {step === 2 && setupResult && (
        <div className="rounded-2xl border border-border-subtle bg-panel p-6 sm:p-8 shadow-2xl">
          <div className="border-b border-border-subtle pb-4 mb-5">
            <h1
              ref={step2HeadingRef}
              id={step2HeadingId}
              tabIndex={-1}
              className="text-xl sm:text-2xl font-extrabold tracking-tight text-text-main flex items-center gap-2.5 focus:outline-none"
            >
              <FolderPlus aria-hidden="true" className="w-5 h-5 text-accent shrink-0" />
              First Media Library
            </h1>
            <p className="text-xs sm:text-sm text-muted mt-1">
              Connect your first media folder so Kadr can begin scanning right away, or skip and add libraries later in Admin.
            </p>
          </div>

          <form
            aria-labelledby={step2HeadingId}
            onSubmit={handleStep2Submit}
            noValidate
            className="space-y-5"
          >
            {/* Library Name */}
            <div className="space-y-1.5">
              <label
                htmlFor={libraryNameId}
                className="block text-xs font-semibold uppercase tracking-wider text-text-main"
              >
                Library Name
              </label>
              <input
                ref={libraryNameRef}
                id={libraryNameId}
                name="library_name"
                type="text"
                placeholder="e.g. Movies, TV Shows, Anime"
                aria-invalid={step2InvalidField === 'library_name' ? 'true' : 'false'}
                aria-describedby={
                  step2InvalidField === 'library_name' && step2Error ? step2ErrorId : undefined
                }
                value={libraryName}
                onChange={(e) => {
                  setLibraryName(e.target.value);
                  clearStep2Validation();
                }}
                className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 text-sm text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              />
            </div>

            {/* Media Type */}
            <div className="space-y-1.5">
              <label
                htmlFor={mediaTypeId}
                className="block text-xs font-semibold uppercase tracking-wider text-text-main"
              >
                Media Type
              </label>
              <select
                id={mediaTypeId}
                name="media_type"
                value={mediaType}
                onChange={(e) => {
                  setMediaType(e.target.value as MediaType);
                  clearStep2Validation();
                }}
                className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 text-sm text-text-main focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
              >
                <option value="movie">Movies (Feature films)</option>
                <option value="show">TV Shows (Episodic series)</option>
                <option value="anime">Anime (Anime series &amp; films)</option>
                <option value="music">Music &amp; Concerts (Audio albums &amp; live concerts)</option>
                <option value="home_videos">Home Videos &amp; Clips (Personal recordings)</option>
                <option value="audiobook">Audiobooks &amp; Podcasts (Spoken word content)</option>
              </select>
            </div>

            {/* Server Folders */}
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <span className="block text-xs font-semibold uppercase tracking-wider text-text-main">
                  Folder Paths on Server
                </span>
                <button
                  ref={browseFoldersBtnRef}
                  type="button"
                  onClick={() => {
                    clearStep2Validation();
                    setIsPickerOpen(true);
                  }}
                  className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl text-xs font-semibold text-accent hover:text-text-main bg-accent/10 hover:bg-accent/20 border border-accent/30 transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                >
                  <Folder aria-hidden="true" className="w-3.5 h-3.5" />
                  <span>Browse Server Folders</span>
                </button>
              </div>

              {libraryPaths.length === 0 ? (
                <div className="p-4 border border-dashed border-border-subtle bg-canvas/40 rounded-xl text-center">
                  <Folder aria-hidden="true" className="w-6 h-6 text-muted mx-auto mb-1.5" />
                  <p className="text-xs text-muted">
                    No folders selected yet. Click &ldquo;Browse Server Folders&rdquo; to pick one or more directories.
                  </p>
                </div>
              ) : (
                <div className="space-y-2">
                  {libraryPaths.map((folderPath) => (
                    <div
                      key={folderPath}
                      className="flex items-center justify-between px-3 py-2 bg-canvas/80 border border-border-subtle rounded-xl text-xs font-mono text-text-main"
                    >
                      <div className="flex items-center gap-2 min-w-0 mr-2">
                        <Folder aria-hidden="true" className="w-3.5 h-3.5 text-accent shrink-0" />
                        <span className="truncate" title={folderPath}>
                          {folderPath}
                        </span>
                      </div>
                      <button
                        type="button"
                        aria-label={`Remove folder ${folderPath}`}
                        onClick={() => {
                          setLibraryPaths((prev) => prev.filter((p) => p !== folderPath));
                          clearStep2Validation();
                        }}
                        className="p-1 text-muted hover:text-cta hover:bg-cta/10 rounded-lg transition-colors cursor-pointer focus-visible:ring-2 focus-visible:ring-highlight focus-visible:outline-none shrink-0"
                      >
                        <X aria-hidden="true" className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Optional Private Library Toggle + 4-Digit PIN */}
            <div className="pt-1 space-y-3">
              <div>
                <div className="flex items-center gap-2.5">
                  <input
                    id={privateToggleId}
                    name="is_private"
                    type="checkbox"
                    checked={isPrivate}
                    onChange={(e) => {
                      setIsPrivate(e.target.checked);
                      if (!e.target.checked) {
                        setLibraryPin('');
                      }
                      clearStep2Validation();
                    }}
                    className="h-4 w-4 rounded border-border-subtle bg-canvas accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                  />
                  <label
                    htmlFor={privateToggleId}
                    className="text-xs sm:text-sm font-medium text-text-main cursor-pointer flex items-center gap-1.5"
                  >
                    <Lock aria-hidden="true" className="w-3.5 h-3.5 text-highlight" />
                    <span>Private Library</span>
                  </label>
                </div>
                <p className="text-xs text-muted mt-1">
                  Private libraries require a separate 4-digit PIN to unlock and stay hidden from standard browsing.
                </p>
              </div>

              {isPrivate && (
                <div className="space-y-1.5">
                  <label
                    htmlFor={libraryPinId}
                    className="block text-xs font-semibold uppercase tracking-wider text-text-main"
                  >
                    4-Digit Library PIN
                  </label>
                  <input
                    ref={libraryPinRef}
                    id={libraryPinId}
                    name="library_pin"
                    type="password"
                    inputMode="numeric"
                    autoComplete="new-password"
                    maxLength={4}
                    placeholder="4 digits"
                    aria-invalid={step2InvalidField === 'library_pin' ? 'true' : 'false'}
                    aria-describedby={
                      step2InvalidField === 'library_pin' && step2Error ? step2ErrorId : undefined
                    }
                    value={libraryPin}
                    onChange={(e) => {
                      setLibraryPin(e.target.value.replace(/\D/g, '').slice(0, 4));
                      clearStep2Validation();
                    }}
                    className="w-full rounded-xl bg-canvas border border-border-subtle px-3.5 py-2.5 font-mono text-sm tracking-widest text-text-main placeholder:text-muted focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
                  />
                </div>
              )}
            </div>

            {step2Error && (
              <div
                id={step2ErrorId}
                role="alert"
                className="p-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta"
              >
                {step2Error}
              </div>
            )}

            <div className="pt-4 border-t border-border-subtle flex flex-col-reverse sm:flex-row items-stretch sm:items-center justify-between gap-3">
              <button
                type="button"
                disabled={isSubmittingStep2}
                onClick={handleSkipStep2}
                className="px-4 py-2.5 rounded-xl text-xs sm:text-sm font-semibold text-muted hover:text-text-main hover:bg-panel-hover border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
              >
                Skip for now
              </button>

              <button
                type="submit"
                disabled={isSubmittingStep2}
                className="flex items-center justify-center gap-2 px-6 py-2.5 rounded-xl text-xs sm:text-sm font-semibold bg-cta hover:bg-cta-hover text-white shadow-md transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-50"
              >
                {isSubmittingStep2 && (
                  <Loader2 aria-hidden="true" className="w-4 h-4 animate-spin" />
                )}
                <span>Create Library &amp; Launch Kadr</span>
              </button>
            </div>
          </form>

          <FolderPickerModal
            isOpen={isPickerOpen}
            onClose={() => setIsPickerOpen(false)}
            onSelect={(selectedPath) => {
              setLibraryPaths((prev) =>
                prev.includes(selectedPath) ? prev : [...prev, selectedPath]
              );
              clearStep2Validation();
            }}
          />
        </div>
      )}
    </div>
  );
};

export default SetupWizard;
