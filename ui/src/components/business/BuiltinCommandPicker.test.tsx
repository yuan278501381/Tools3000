// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen, fireEvent } from '@testing-library/react';
import { I18nextProvider } from 'react-i18next';
import i18n from '../../i18n/config';
import { BuiltinCommandPicker } from './BuiltinCommandPicker';

afterEach(cleanup);

describe('BuiltinCommandPicker', () => {
  it('filters commands by bilingual keywords and finds Minimize to Tray immediately', async () => {
    await i18n.changeLanguage('zh');
    const onChange = vi.fn();

    render(
      <I18nextProvider i18n={i18n}>
        <BuiltinCommandPicker id="test-picker" value="0" onChange={onChange} />
      </I18nextProvider>,
    );

    const trigger = screen.getByRole('combobox');
    fireEvent.click(trigger);

    const searchInput = screen.getByRole('textbox');
    fireEvent.change(searchInput, { target: { value: '托盘' } });

    const options = screen.getAllByRole('option');
    expect(options.length).toBeGreaterThanOrEqual(1);
    const trayOpt = options.find((el) => /托盘/.test(el.textContent ?? ''));
    expect(trayOpt).toBeTruthy();

    fireEvent.click(trayOpt!);
    expect(onChange).toHaveBeenCalledWith('36');
  });

  it('supports category filtering and pinned extraOptions for HotCorner reuse', async () => {
    await i18n.changeLanguage('en');
    const onChange = vi.fn();

    render(
      <I18nextProvider i18n={i18n}>
        <BuiltinCommandPicker
          id="corner-picker"
          value="-1"
          extraOptions={[
            { value: '-1', label: 'No Action' },
            { value: '__custom_hotkey__', label: 'Custom Hotkey' },
          ]}
          onChange={onChange}
        />
      </I18nextProvider>,
    );

    fireEvent.click(screen.getByRole('combobox'));
    expect(screen.getByRole('option', { name: 'No Action' })).toBeTruthy();
    expect(screen.getByRole('option', { name: 'Custom Hotkey' })).toBeTruthy();

    fireEvent.click(screen.getByRole('option', { name: 'Custom Hotkey' }));
    expect(onChange).toHaveBeenCalledWith('__custom_hotkey__');
  });
});
