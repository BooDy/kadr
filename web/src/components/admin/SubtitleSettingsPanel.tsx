import React, { useEffect, useState } from 'react';
import {
  Subtitles,
  Key,
  Globe,
  Ear,
  CheckCircle2,
  AlertCircle,
  Loader2,
  Save,
  Trash2,
} from 'lucide-react';
import { api, describeApiError } from '../../api/client';
import type {
  HearingImpairedPreference,
  SubtitleSettings,
  UpdateSubtitleSettingsPayload,
} from '../../types';

export interface SubtitleSettingsPanelProps {
  initialSettings?: SubtitleSettings | null;
  onSettingsChange?: (settings: SubtitleSettings) => void;
}

const LANGUAGE_PRESETS = ['en', 'ar', 'fr', 'es', 'de', 'ja', 'pt-br', 'zh'];

const HEARING_IMPAIRED_OPTIONS: {
  value: HearingImpairedPreference;
  label: string;
}[] = [
  { value: 'include', label: 'Include' },
  { value: 'prefer', label: 'Prefer SDH' },
  { value: 'exclude', label: 'Exclude SDH' },
];

function parseLanguagesInput(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(',')) {
    const clean = part.trim().toLowerCase().replace(/_/g, '-');
    if (clean && !seen.has(clean)) {
      seen.add(clean);
      out.push(clean);
    }
  }
  return out;
}

export const SubtitleSettingsPanel: React.FC<SubtitleSettingsPanelProps> = ({
  initialSettings,
  onSettingsChange,
}) => {
  const [settings, setSettings] = useState<SubtitleSettings | null>(initialSettings ?? null);
  const [preferredLanguagesInput, setPreferredLanguagesInput] = useState<string>(
    initialSettings?.preferred_languages?.join(', ') || 'en'
  );
  const [hearingImpaired, setHearingImpaired] = useState<HearingImpairedPreference>(
    initialSettings?.hearing_impaired ?? 'include'
  );
  const [opensubtitlesEnabled, setOpensubtitlesEnabled] = useState<boolean>(
    initialSettings?.opensubtitles?.enabled ?? false
  );
  const [opensubtitlesApiKeyInput, setOpensubtitlesApiKeyInput] = useState<string>('');
  const [subdlEnabled, setSubdlEnabled] = useState<boolean>(
    initialSettings?.subdl?.enabled ?? false
  );
  const [subdlApiKeyInput, setSubdlApiKeyInput] = useState<string>('');

  const [loading, setLoading] = useState<boolean>(!initialSettings);
  const [saving, setSaving] = useState<boolean>(false);
  const [banner, setBanner] = useState<{ type: 'success' | 'error'; text: string } | null>(null);

  const applySettings = (res: SubtitleSettings) => {
    setSettings(res);
    setPreferredLanguagesInput(
      res.preferred_languages && res.preferred_languages.length > 0
        ? res.preferred_languages.join(', ')
        : 'en'
    );
    setHearingImpaired(res.hearing_impaired ?? 'include');
    setOpensubtitlesEnabled(res.opensubtitles?.enabled ?? false);
    setSubdlEnabled(res.subdl?.enabled ?? false);
  };

  useEffect(() => {
    let mounted = true;
    setLoading(true);
    api
      .getSubtitleSettings()
      .then((res) => {
        if (!mounted) return;
        applySettings(res);
        onSettingsChange?.(res);
      })
      .catch((err) => {
        if (mounted) {
          setBanner({ type: 'error', text: describeApiError(err) });
        }
      })
      .finally(() => {
        if (mounted) {
          setLoading(false);
        }
      });
    return () => {
      mounted = false;
    };
  }, [onSettingsChange]);

  const parsedLanguages = parseLanguagesInput(preferredLanguagesInput);

  const handleToggleLanguagePreset = (preset: string) => {
    const current = parseLanguagesInput(preferredLanguagesInput);
    const exists = current.includes(preset);
    const next = exists ? current.filter((l) => l !== preset) : [...current, preset];
    setPreferredLanguagesInput(next.join(', '));
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setBanner(null);
    try {
      const langs = parseLanguagesInput(preferredLanguagesInput);
      const payload: UpdateSubtitleSettingsPayload = {
        preferred_languages: langs.length > 0 ? langs : ['en'],
        hearing_impaired: hearingImpaired,
        opensubtitles_enabled: opensubtitlesEnabled,
        subdl_enabled: subdlEnabled,
      };
      if (opensubtitlesApiKeyInput.trim() !== '') {
        payload.opensubtitles_api_key = opensubtitlesApiKeyInput.trim();
      }
      if (subdlApiKeyInput.trim() !== '') {
        payload.subdl_api_key = subdlApiKeyInput.trim();
      }
      const updated = await api.updateSubtitleSettings(payload);
      applySettings(updated);
      setOpensubtitlesApiKeyInput('');
      setSubdlApiKeyInput('');
      onSettingsChange?.(updated);
      setBanner({ type: 'success', text: 'Subtitle settings saved.' });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setSaving(false);
    }
  };

  const handleClearOpenSubtitlesKey = async () => {
    setSaving(true);
    setBanner(null);
    try {
      const updated = await api.updateSubtitleSettings({ opensubtitles_api_key: '' });
      setSettings(updated);
      setOpensubtitlesApiKeyInput('');
      onSettingsChange?.(updated);
      setBanner({ type: 'success', text: 'OpenSubtitles API key cleared.' });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setSaving(false);
    }
  };

  const handleClearSubdlKey = async () => {
    setSaving(true);
    setBanner(null);
    try {
      const updated = await api.updateSubtitleSettings({ subdl_api_key: '' });
      setSettings(updated);
      setSubdlApiKeyInput('');
      onSettingsChange?.(updated);
      setBanner({ type: 'success', text: 'SubDL API key cleared.' });
    } catch (err) {
      setBanner({ type: 'error', text: describeApiError(err) });
    } finally {
      setSaving(false);
    }
  };

  if (loading) {
    return (
      <div className="mt-8 py-12 flex items-center justify-center gap-2 text-muted">
        <Loader2 className="w-5 h-5 animate-spin text-accent" aria-hidden="true" />
        <span>Loading subtitle settings...</span>
      </div>
    );
  }

  return (
    <div className="mt-8 max-w-3xl space-y-6">
      <div>
        <h2 className="text-xl font-semibold text-text-main flex items-center gap-2">
          <Subtitles className="w-5 h-5 text-accent" aria-hidden="true" />
          Online Subtitle Providers & Defaults
        </h2>
        <p className="text-muted text-sm mt-0.5">
          Configure preferred subtitle languages, SDH ranking preferences, and API keys for
          OpenSubtitles.com and SubDL.com multi-provider search and download.
        </p>
      </div>

      {banner && (
        <div
          role={banner.type === 'error' ? 'alert' : 'status'}
          className={`flex items-center gap-2 px-4 py-3 rounded-xl text-sm font-medium ${
            banner.type === 'success'
              ? 'bg-emerald-950/80 border border-emerald-500/50 text-emerald-300'
              : 'bg-cta/15 border border-cta/30 text-cta'
          }`}
        >
          {banner.type === 'success' ? (
            <CheckCircle2 className="w-4 h-4 shrink-0" aria-hidden="true" />
          ) : (
            <AlertCircle className="w-4 h-4 shrink-0" aria-hidden="true" />
          )}
          <span>{banner.text}</span>
        </div>
      )}

      <form
        onSubmit={handleSave}
        className="bg-panel border border-border-subtle rounded-xl p-6 space-y-6 shadow-sm"
      >
        {/* Preferred Subtitle Languages */}
        <div className="space-y-2">
          <label
            htmlFor="subtitle-preferred-languages"
            className="text-xs font-semibold text-muted uppercase tracking-wider flex items-center gap-1.5"
          >
            <Globe className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
            Preferred Subtitle Languages
          </label>
          <p id="subtitle-preferred-languages-hint" className="text-xs text-muted">
            Ordered comma-separated language codes used automatically when online subtitle search is
            left blank.
          </p>
          <input
            id="subtitle-preferred-languages"
            name="preferred_languages"
            type="text"
            value={preferredLanguagesInput}
            onChange={(e) => setPreferredLanguagesInput(e.target.value)}
            aria-describedby="subtitle-preferred-languages-hint"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            placeholder="en, ar"
            className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main font-mono placeholder:text-muted focus:outline-none focus:border-accent focus-visible:ring-3 focus-visible:ring-highlight"
          />
          <div className="flex flex-wrap gap-1.5 pt-1">
            {LANGUAGE_PRESETS.map((preset) => {
              const isSelected = parsedLanguages.includes(preset);
              return (
                <button
                  key={preset}
                  type="button"
                  aria-pressed={isSelected}
                  onClick={() => handleToggleLanguagePreset(preset)}
                  className={`px-2.5 py-1 rounded-lg text-xs font-mono border transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                    isSelected
                      ? 'bg-accent/20 text-accent border-accent/40 font-semibold'
                      : 'bg-canvas text-muted hover:text-text-main border-border-subtle'
                  }`}
                >
                  {preset}
                </button>
              );
            })}
          </div>
        </div>

        {/* Hearing-Impaired (SDH) Subtitles */}
        <div className="space-y-2 pt-4 border-t border-border-subtle">
          <div
            id="sdh-preference-label"
            className="text-xs font-semibold text-muted uppercase tracking-wider flex items-center gap-1.5"
          >
            <Ear className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
            Hearing-Impaired (SDH) Subtitles
          </div>
          <p className="text-xs text-muted">
            Choose whether SDH captions are included normally, boosted to the top of search
            results, or filtered out.
          </p>
          <div
            role="group"
            aria-labelledby="sdh-preference-label"
            className="flex flex-wrap gap-2 pt-1"
          >
            {HEARING_IMPAIRED_OPTIONS.map((opt) => {
              const isSelected = hearingImpaired === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  aria-pressed={isSelected}
                  onClick={() => setHearingImpaired(opt.value)}
                  className={`px-3.5 py-2 rounded-xl text-xs font-semibold border transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight ${
                    isSelected
                      ? 'bg-accent/20 text-accent border-accent/40'
                      : 'bg-canvas text-muted hover:text-text-main border-border-subtle'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>

        {/* OpenSubtitles.com Provider Section */}
        <div className="space-y-4 pt-4 border-t border-border-subtle">
          <label className="min-h-11 flex items-start justify-between gap-4 cursor-pointer">
            <div>
              <span className="text-sm font-semibold text-text-main block">
                Enable OpenSubtitles.com
              </span>
              <span className="text-xs text-muted block mt-0.5">
                Query OpenSubtitles REST API v1 using IMDb/TMDb IDs and release metadata.
              </span>
            </div>
            <input
              type="checkbox"
              name="opensubtitles_enabled"
              aria-label="Enable OpenSubtitles.com"
              checked={opensubtitlesEnabled}
              onChange={(e) => setOpensubtitlesEnabled(e.target.checked)}
              className="mt-1 h-4 w-4 rounded border-border-subtle accent-accent text-accent focus-visible:ring-3 focus-visible:ring-highlight"
            />
          </label>

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <label
                htmlFor="opensubtitles-api-key"
                className="text-xs font-semibold text-muted uppercase tracking-wider flex items-center gap-1.5"
              >
                <Key className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
                OpenSubtitles API Key
              </label>
              {settings?.opensubtitles?.api_key_configured ? (
                <div className="flex items-center gap-2">
                  <span className="text-xs px-2 py-0.5 rounded-full bg-emerald-950/80 border border-emerald-500/40 text-emerald-300 font-mono">
                    Configured ({settings.opensubtitles.api_key_hint || '••••'})
                  </span>
                  <button
                    type="button"
                    aria-label="Clear OpenSubtitles Key"
                    onClick={handleClearOpenSubtitlesKey}
                    disabled={saving}
                    className="inline-flex items-center gap-1 text-xs text-muted hover:text-cta transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight rounded"
                  >
                    <Trash2 className="w-3 h-3" aria-hidden="true" />
                    Clear Key
                  </button>
                </div>
              ) : (
                <span className="text-xs text-muted">Not configured</span>
              )}
            </div>
            <input
              id="opensubtitles-api-key"
              name="opensubtitles_api_key"
              type="password"
              autoComplete="off"
              value={opensubtitlesApiKeyInput}
              onChange={(e) => setOpensubtitlesApiKeyInput(e.target.value)}
              placeholder={
                settings?.opensubtitles?.api_key_configured
                  ? 'Leave blank to keep existing key, or paste a new key...'
                  : 'Paste OpenSubtitles.com API key...'
              }
              className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main font-mono placeholder:text-muted focus:outline-none focus:border-accent focus-visible:ring-3 focus-visible:ring-highlight"
            />
            <p className="text-xs text-muted">
              Create a free API consumer key at opensubtitles.com/consumers.
            </p>
          </div>
        </div>

        {/* SubDL.com Provider Section */}
        <div className="space-y-4 pt-4 border-t border-border-subtle">
          <label className="min-h-11 flex items-start justify-between gap-4 cursor-pointer">
            <div>
              <span className="text-sm font-semibold text-text-main block">
                Enable SubDL.com
              </span>
              <span className="text-xs text-muted block mt-0.5">
                Query SubDL API v1 in parallel with automatic ZIP archive subtitle extraction.
              </span>
            </div>
            <input
              type="checkbox"
              name="subdl_enabled"
              aria-label="Enable SubDL.com"
              checked={subdlEnabled}
              onChange={(e) => setSubdlEnabled(e.target.checked)}
              className="mt-1 h-4 w-4 rounded border-border-subtle accent-accent text-accent focus-visible:ring-3 focus-visible:ring-highlight"
            />
          </label>

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <label
                htmlFor="subdl-api-key"
                className="text-xs font-semibold text-muted uppercase tracking-wider flex items-center gap-1.5"
              >
                <Key className="w-3.5 h-3.5 text-accent" aria-hidden="true" />
                SubDL API Key
              </label>
              {settings?.subdl?.api_key_configured ? (
                <div className="flex items-center gap-2">
                  <span className="text-xs px-2 py-0.5 rounded-full bg-emerald-950/80 border border-emerald-500/40 text-emerald-300 font-mono">
                    Configured ({settings.subdl.api_key_hint || '••••'})
                  </span>
                  <button
                    type="button"
                    aria-label="Clear SubDL Key"
                    onClick={handleClearSubdlKey}
                    disabled={saving}
                    className="inline-flex items-center gap-1 text-xs text-muted hover:text-cta transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight rounded"
                  >
                    <Trash2 className="w-3 h-3" aria-hidden="true" />
                    Clear Key
                  </button>
                </div>
              ) : (
                <span className="text-xs text-muted">Not configured</span>
              )}
            </div>
            <input
              id="subdl-api-key"
              name="subdl_api_key"
              type="password"
              autoComplete="off"
              value={subdlApiKeyInput}
              onChange={(e) => setSubdlApiKeyInput(e.target.value)}
              placeholder={
                settings?.subdl?.api_key_configured
                  ? 'Leave blank to keep existing key, or paste a new key...'
                  : 'Paste SubDL.com API key...'
              }
              className="w-full bg-canvas border border-border-subtle rounded-xl px-3.5 py-2.5 text-sm text-text-main font-mono placeholder:text-muted focus:outline-none focus:border-accent focus-visible:ring-3 focus-visible:ring-highlight"
            />
            <p className="text-xs text-muted">
              Find your free API key at subdl.com/panel/api.
            </p>
          </div>
        </div>

        <div className="flex justify-end pt-4 border-t border-border-subtle">
          <button
            type="submit"
            disabled={saving}
            className="inline-flex items-center gap-2 px-5 py-2.5 bg-cta hover:bg-cta-hover text-white font-semibold rounded-xl text-sm shadow-md disabled:opacity-50 transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-highlight"
          >
            {saving ? (
              <>
                <Loader2 className="w-4 h-4 animate-spin" aria-hidden="true" />
                Saving...
              </>
            ) : (
              <>
                <Save className="w-4 h-4" aria-hidden="true" />
                Save Subtitle Settings
              </>
            )}
          </button>
        </div>
      </form>
    </div>
  );
};
