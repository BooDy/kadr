import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { SubtitleSettingsPanel } from './SubtitleSettingsPanel';
import { api } from '../../api/client';

describe('SubtitleSettingsPanel', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('loads subtitle settings, toggles language preset chips and SDH preference, and saves both provider keys', async () => {
    vi.spyOn(api, 'getSubtitleSettings').mockResolvedValue({
      preferred_languages: ['en'],
      hearing_impaired: 'include',
      opensubtitles: {
        enabled: false,
        api_key_configured: false,
        api_key_hint: null,
      },
      subdl: {
        enabled: false,
        api_key_configured: false,
        api_key_hint: null,
      },
    });

    const updateSpy = vi.spyOn(api, 'updateSubtitleSettings').mockResolvedValue({
      preferred_languages: ['en', 'ar', 'pt-br'],
      hearing_impaired: 'prefer',
      opensubtitles: {
        enabled: true,
        api_key_configured: true,
        api_key_hint: '••••1234',
      },
      subdl: {
        enabled: true,
        api_key_configured: true,
        api_key_hint: '••••5678',
      },
    });

    const onSettingsChange = vi.fn();
    render(<SubtitleSettingsPanel onSettingsChange={onSettingsChange} />);

    await waitFor(() => {
      expect(
        screen.getByRole('heading', { name: /Online Subtitle Providers & Defaults/i })
      ).toBeInTheDocument();
    });

    const langInput = screen.getByLabelText(/Preferred Subtitle Languages/i) as HTMLInputElement;
    expect(langInput.value).toBe('en');

    // Toggle 'ar' and 'pt-br' on, then toggle 'en' off and back on to test chip toggle both ways
    fireEvent.click(screen.getByRole('button', { name: 'ar' }));
    fireEvent.click(screen.getByRole('button', { name: 'pt-br' }));
    expect(langInput.value).toBe('en, ar, pt-br');

    fireEvent.click(screen.getByRole('button', { name: 'en' }));
    expect(langInput.value).toBe('ar, pt-br');
    fireEvent.click(screen.getByRole('button', { name: 'en' }));
    expect(langInput.value).toBe('ar, pt-br, en');

    // Switch SDH preference to Prefer SDH -> Exclude SDH -> Prefer SDH
    const preferBtn = screen.getByRole('button', { name: 'Prefer SDH' });
    const excludeBtn = screen.getByRole('button', { name: 'Exclude SDH' });
    fireEvent.click(excludeBtn);
    expect(excludeBtn).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(preferBtn);
    expect(preferBtn).toHaveAttribute('aria-pressed', 'true');

    // Enable both providers and enter keys
    fireEvent.click(screen.getByLabelText('Enable OpenSubtitles.com'));
    fireEvent.click(screen.getByLabelText('Enable SubDL.com'));

    fireEvent.change(document.getElementById('opensubtitles-api-key')!, {
      target: { value: 'os-api-key-1234' },
    });
    fireEvent.change(document.getElementById('subdl-api-key')!, {
      target: { value: 'subdl-api-key-5678' },
    });

    const saveBtn = screen.getByRole('button', { name: /Save Subtitle Settings/i });
    expect(saveBtn).not.toBeDisabled();
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        preferred_languages: ['ar', 'pt-br', 'en'],
        hearing_impaired: 'prefer',
        opensubtitles_enabled: true,
        opensubtitles_api_key: 'os-api-key-1234',
        subdl_enabled: true,
        subdl_api_key: 'subdl-api-key-5678',
      });
      expect(screen.getByText('Configured (••••1234)')).toBeInTheDocument();
      expect(screen.getByText('Configured (••••5678)')).toBeInTheDocument();
      expect(screen.getByText(/Subtitle settings saved/i)).toBeInTheDocument();
      expect(onSettingsChange).toHaveBeenCalled();
    });
  });

  it('clears configured OpenSubtitles and SubDL API keys independently', async () => {
    vi.spyOn(api, 'getSubtitleSettings').mockResolvedValue({
      preferred_languages: ['en', 'ar'],
      hearing_impaired: 'exclude',
      opensubtitles: {
        enabled: true,
        api_key_configured: true,
        api_key_hint: '••••1111',
      },
      subdl: {
        enabled: true,
        api_key_configured: true,
        api_key_hint: '••••2222',
      },
    });

    const updateSpy = vi
      .spyOn(api, 'updateSubtitleSettings')
      .mockResolvedValueOnce({
        preferred_languages: ['en', 'ar'],
        hearing_impaired: 'exclude',
        opensubtitles: {
          enabled: false,
          api_key_configured: false,
          api_key_hint: null,
        },
        subdl: {
          enabled: true,
          api_key_configured: true,
          api_key_hint: '••••2222',
        },
      })
      .mockResolvedValueOnce({
        preferred_languages: ['en', 'ar'],
        hearing_impaired: 'exclude',
        opensubtitles: {
          enabled: false,
          api_key_configured: false,
          api_key_hint: null,
        },
        subdl: {
          enabled: false,
          api_key_configured: false,
          api_key_hint: null,
        },
      });

    render(<SubtitleSettingsPanel />);

    await waitFor(() => {
      expect(screen.getByText('Configured (••••1111)')).toBeInTheDocument();
      expect(screen.getByText('Configured (••••2222)')).toBeInTheDocument();
      expect(screen.getByText(/opensubtitles\.com\/consumers/i)).toBeInTheDocument();
      expect(screen.getByText(/subdl\.com\/panel\/api/i)).toBeInTheDocument();
    });

    // Make unsaved edits to preferred languages, SDH preference, and SubDL toggle before clearing OpenSubtitles key
    const langInput = screen.getByLabelText(/Preferred Subtitle Languages/i) as HTMLInputElement;
    fireEvent.change(langInput, { target: { value: 'en, ar, fr' } });
    const preferBtn = screen.getByRole('button', { name: 'Prefer SDH' });
    fireEvent.click(preferBtn);
    const subdlToggle = screen.getByLabelText('Enable SubDL.com') as HTMLInputElement;
    fireEvent.click(subdlToggle);
    expect(subdlToggle.checked).toBe(false);

    const clearOsBtn = screen.getByRole('button', { name: 'Clear OpenSubtitles Key' });
    expect(clearOsBtn).not.toBeDisabled();
    fireEvent.click(clearOsBtn);

    await waitFor(() => {
      expect(updateSpy).toHaveBeenNthCalledWith(1, { opensubtitles_api_key: '' });
      expect(screen.queryByText('Configured (••••1111)')).not.toBeInTheDocument();
      expect(screen.getByText(/OpenSubtitles API key cleared/i)).toBeInTheDocument();
    });

    // Unsaved edits in other form fields must remain intact after clearing a provider key
    expect(langInput.value).toBe('en, ar, fr');
    expect(preferBtn).toHaveAttribute('aria-pressed', 'true');
    expect(subdlToggle.checked).toBe(false);

    const clearSubdlBtn = screen.getByRole('button', { name: 'Clear SubDL Key' });
    expect(clearSubdlBtn).not.toBeDisabled();
    fireEvent.click(clearSubdlBtn);

    await waitFor(() => {
      expect(updateSpy).toHaveBeenNthCalledWith(2, { subdl_api_key: '' });
      expect(screen.queryByText('Configured (••••2222)')).not.toBeInTheDocument();
      expect(screen.getByText(/SubDL API key cleared/i)).toBeInTheDocument();
    });
  });
});
