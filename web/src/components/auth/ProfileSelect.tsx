import { useState, useEffect, useCallback, useRef, type FC } from 'react';
import { LogOut, ArrowLeft, Shield, Loader2, RefreshCw, Sparkles } from 'lucide-react';
import { api, describeApiError } from '../../api/client';
import type { User } from '../../types';
import { PinKeypad } from './PinKeypad';

export interface ProfileSelectProps {
  onSuccess: (token: string, user: User) => void;
  currentUser?: User | null;
  onCancel?: () => void;
  onSignOut?: () => void;
  onSetupRequired?: () => void;
}

// Distinct gradients for profile avatars when no custom avatar_color is set
const AVATAR_GRADIENTS = [
  'from-accent via-cta to-highlight',
  'from-highlight via-accent to-cta',
  'from-cta via-highlight to-accent',
  'from-accent to-highlight',
  'from-cta to-accent',
];

export const ProfileSelect: FC<ProfileSelectProps> = ({
  onSuccess,
  currentUser,
  onCancel,
  onSignOut,
  onSetupRequired,
}) => {
  const [profiles, setProfiles] = useState<User[]>([]);
  const [isLoading, setIsLoading] = useState<boolean>(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [selectedUser, setSelectedUser] = useState<User | null>(null);
  const [signingInId, setSigningInId] = useState<string | null>(null);
  const [loginError, setLoginError] = useState<string | null>(null);

  const isMountedRef = useRef(true);
  const onSetupRequiredRef = useRef(onSetupRequired);
  onSetupRequiredRef.current = onSetupRequired;

  const loadProfiles = useCallback(async () => {
    setIsLoading(true);
    setLoadError(null);
    try {
      const fetched = await api.getProfiles();
      if (!isMountedRef.current) return;
      const list = Array.isArray(fetched) ? fetched : [];
      setProfiles(list);
      if (list.length === 0) {
        onSetupRequiredRef.current?.();
      }
    } catch (err: unknown) {
      if (!isMountedRef.current) return;
      setProfiles([]);
      setLoadError(describeApiError(err));
    } finally {
      if (isMountedRef.current) {
        setIsLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    isMountedRef.current = true;
    void loadProfiles();
    return () => {
      isMountedRef.current = false;
    };
  }, [loadProfiles]);

  const handleSelectProfile = async (profile: User) => {
    setLoginError(null);

    if (profile.has_pin === false) {
      setSigningInId(profile.id);
      try {
        const res = await api.loginWithPin('', profile.id);
        onSuccess(res.token, res.user);
      } catch (err: unknown) {
        setLoginError(describeApiError(err));
      } finally {
        setSigningInId(null);
      }
      return;
    }

    setSelectedUser(profile);
  };

  // When a PIN-protected profile is selected, show the PIN keypad
  if (selectedUser) {
    return (
      <div className="w-full flex flex-col items-center justify-center py-6 px-4 bg-canvas text-text-main">
        <button
          type="button"
          onClick={() => setSelectedUser(null)}
          className="mb-6 flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-muted hover:text-text-main transition-colors focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none rounded-xl px-3 py-1.5"
        >
          <ArrowLeft aria-hidden="true" className="h-4 w-4" />
          Switch Profile
        </button>

        <PinKeypad
          user={selectedUser}
          onSuccess={onSuccess}
          onCancel={() => setSelectedUser(null)}
        />
      </div>
    );
  }

  return (
    <div className="w-full max-w-4xl mx-auto flex flex-col items-center justify-center py-8 px-4 bg-canvas text-text-main">
      {/* Title Header */}
      <div className="text-center mb-8 flex flex-col items-center">
        <img
          src="/kadr-logo-ui.png"
          alt="KADR Logo"
          className="h-20 w-20 object-contain drop-shadow-2xl mb-4 hover:scale-105 transition-transform duration-200"
        />
        <h2 className="text-3xl sm:text-4xl font-extrabold tracking-tight text-text-main mb-2">
          Who&apos;s watching?
        </h2>
        <p className="text-sm text-muted max-w-md mx-auto">
          Select your profile to unlock custom layouts, personalized carousels, and resume playback.
        </p>
      </div>

      {loginError && (
        <div
          role="alert"
          className="mb-6 px-4 py-2.5 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta max-w-md text-center"
        >
          {loginError}
        </div>
      )}

      {isLoading ? (
        <div
          role="status"
          className="flex flex-col items-center justify-center gap-3 py-12 mb-8 text-muted"
        >
          <Loader2 aria-hidden="true" className="h-8 w-8 text-accent animate-spin" />
          <span className="text-xs sm:text-sm font-medium">Loading profiles...</span>
        </div>
      ) : loadError ? (
        <div className="flex flex-col items-center gap-4 mb-10 max-w-md w-full">
          <div
            role="alert"
            className="w-full px-4 py-3 rounded-xl bg-cta/15 border border-cta/40 text-xs sm:text-sm font-medium text-cta text-center"
          >
            {loadError}
          </div>
          <button
            type="button"
            onClick={() => void loadProfiles()}
            className="flex items-center gap-2 px-5 py-2.5 rounded-xl text-xs sm:text-sm font-semibold bg-panel hover:bg-panel-hover text-text-main border border-border-subtle transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            <RefreshCw aria-hidden="true" className="h-4 w-4 text-accent" />
            <span>Retry</span>
          </button>
        </div>
      ) : profiles.length === 0 ? (
        <div className="flex flex-col items-center gap-4 mb-10 max-w-md text-center p-6 rounded-2xl bg-panel border border-border-subtle">
          <p className="text-sm text-text-main font-medium">
            No user profiles have been configured on this server yet.
          </p>
          {onSetupRequired && (
            <button
              type="button"
              onClick={onSetupRequired}
              className="flex items-center gap-2 px-5 py-2.5 rounded-xl text-xs sm:text-sm font-semibold bg-cta hover:bg-cta-hover text-white shadow-md transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
            >
              <Sparkles aria-hidden="true" className="h-4 w-4" />
              <span>Complete Initial Setup</span>
            </button>
          )}
        </div>
      ) : (
        /* Profiles Grid */
        <div className="flex flex-wrap items-center justify-center gap-6 sm:gap-8 mb-12">
          {profiles.map((profile, idx) => {
            const gradient = AVATAR_GRADIENTS[idx % AVATAR_GRADIENTS.length];
            const isCurrent = currentUser?.id === profile.id;
            const isSigningIn = signingInId === profile.id;

            return (
              <button
                key={profile.id}
                type="button"
                disabled={signingInId !== null}
                onClick={() => void handleSelectProfile(profile)}
                className="group flex flex-col items-center rounded-xl p-1 bg-panel hover:bg-panel-hover border border-border-subtle transition-all duration-200 focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none disabled:opacity-60 cursor-pointer"
              >
                <div className="p-3 flex flex-col items-center">
                  {/* Profile Avatar Card */}
                  <div
                    data-testid={`profile-avatar-${profile.id}`}
                    style={
                      profile.avatar_color
                        ? { backgroundColor: profile.avatar_color }
                        : undefined
                    }
                    className={`relative h-24 w-24 sm:h-28 sm:w-28 rounded-xl p-0.5 ${
                      profile.avatar_color ? '' : `bg-gradient-to-tr ${gradient}`
                    } shadow-md group-hover:scale-105 transition-transform duration-200`}
                  >
                    <div className="h-full w-full rounded-[10px] bg-canvas flex flex-col items-center justify-center overflow-hidden">
                      {isSigningIn ? (
                        <Loader2
                          aria-hidden="true"
                          className="h-7 w-7 text-accent animate-spin"
                        />
                      ) : (
                        <span className="text-2xl sm:text-3xl font-black uppercase tracking-wider text-text-main group-hover:scale-110 transition-transform duration-200">
                          {profile.username.slice(0, 2) || 'U'}
                        </span>
                      )}
                    </div>

                    {/* Role badge */}
                    {profile.role === 'admin' && (
                      <div
                        title="Administrator Profile"
                        className="absolute -top-1.5 -right-1.5 bg-cta text-white p-1 rounded-full shadow-md border border-border-subtle"
                      >
                        <Shield aria-hidden="true" className="h-3 w-3" />
                      </div>
                    )}
                  </div>

                  {/* Username & Metadata */}
                  <div className="mt-3 text-center flex flex-col items-center gap-1.5">
                    <span className="block text-sm sm:text-base font-semibold text-text-main group-hover:text-white transition-colors">
                      {profile.username}
                    </span>

                    <div className="flex items-center flex-wrap justify-center gap-1.5">
                      {profile.role === 'admin' ? (
                        <span className="inline-block text-[10px] font-semibold uppercase tracking-wider bg-cta text-white px-2 py-0.5 rounded-full shadow-xs">
                          Admin
                        </span>
                      ) : (
                        <span className="inline-block text-[10px] font-semibold uppercase tracking-wider bg-panel text-muted border border-border-subtle px-2 py-0.5 rounded-full">
                          Standard
                        </span>
                      )}

                      {profile.has_pin === false && (
                        <span className="inline-block text-[10px] font-semibold uppercase tracking-wider bg-canvas/70 text-muted border border-border-subtle px-2 py-0.5 rounded-full">
                          No PIN
                        </span>
                      )}

                      {isCurrent && (
                        <span className="inline-block text-[10px] font-semibold text-accent uppercase tracking-wider bg-accent/15 px-2 py-0.5 rounded border border-accent/30">
                          Active
                        </span>
                      )}
                    </div>
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      )}

      {/* Footer controls (for Quick Switch or Sign Out) */}
      <div className="flex items-center gap-4">
        {currentUser && onCancel && (
          <button
            type="button"
            onClick={onCancel}
            className="px-5 py-2 rounded-xl text-xs font-semibold text-muted hover:text-text-main hover:bg-canvas/40 border border-border-subtle transition-all focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            Cancel
          </button>
        )}

        {currentUser && onSignOut && (
          <button
            type="button"
            onClick={onSignOut}
            className="flex items-center gap-2 px-5 py-2 rounded-xl text-xs font-semibold text-muted hover:text-text-main hover:bg-canvas/40 border border-border-subtle transition-all focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
          >
            <LogOut aria-hidden="true" className="h-3.5 w-3.5" />
            Sign Out
          </button>
        )}
      </div>
    </div>
  );
};

export default ProfileSelect;
