/* @vitest-environment jsdom */

import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { SearchRenameModal } from './SearchRenameModal';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (_key: string, defaultValue?: string) => defaultValue ?? _key,
  }),
}));

describe('SearchRenameModal backdrop drag-select guard (#101)', () => {
  afterEach(() => {
    cleanup();
  });

  it('does NOT close when dragging selection from rename input onto backdrop, and closes on true backdrop click', () => {
    const onClose = vi.fn();
    const { container } = render(
      <SearchRenameModal
        renameTarget={{
          visible: true,
          result: { name: 'report.docx', path: 'D:\\Docs\\report.docx', isDirectory: false },
          newName: 'report.docx',
        }}
        onClose={onClose}
        onChangeName={vi.fn()}
        onConfirm={vi.fn()}
      />,
    );

    const backdrop = container.querySelector('.search-modal-overlay') as HTMLElement;
    const input = screen.getByDisplayValue('report.docx');
    expect(backdrop).toBeTruthy();

    // 在输入框内 mouseDown，拖到遮罩外 mouseUp + click：绝不调用 onClose
    fireEvent.mouseDown(input);
    fireEvent.mouseUp(backdrop);
    fireEvent.click(backdrop);
    expect(onClose).not.toHaveBeenCalled();

    // 在遮罩上 mouseDown + mouseUp + click：正常调用 onClose
    fireEvent.mouseDown(backdrop);
    fireEvent.mouseUp(backdrop);
    fireEvent.click(backdrop);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
