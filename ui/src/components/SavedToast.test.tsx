// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, act, cleanup } from '@testing-library/react';
import { SavedToast } from './SavedToast';
import { showSavedToast, showSaveFailedToast } from './savedToastModel';

let currentLang: 'zh' | 'en' | 'ar' = 'zh';

const TRANSLATIONS: Record<'zh' | 'en' | 'ar', Record<string, string>> = {
  zh: {
    'common.saved': '已保存',
    'common.saveFailed': '保存失败',
  },
  en: {
    'common.saved': 'Saved',
    'common.saveFailed': 'Save failed',
  },
  ar: {
    'common.saved': 'تم الحفظ',
    'common.saveFailed': 'فشل الحفظ',
  },
};

vi.mock('react-i18next', () => ({
  useTranslation: () => {
    // 每次切换语言返回全新 t 函数引用，模拟真实 react-i18next 行为
    const lang = currentLang;
    const t = (key: string) => TRANSLATIONS[lang][key] ?? key;
    return { t };
  },
}));

describe('SavedToast live i18n refresh & auto-dismiss timer safety', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    currentLang = 'zh';
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('updates displayed text immediately on language switch without cancelling the 1800ms auto-dismiss timer', () => {
    const { rerender } = render(<SavedToast />);

    act(() => {
      showSavedToast();
    });
    expect(screen.getByRole('status').textContent).toContain('已保存');

    // 500ms 后切换语言到英文，再 300ms 后切到阿拉伯语
    act(() => {
      vi.advanceTimersByTime(500);
    });
    currentLang = 'en';
    rerender(<SavedToast />);
    expect(screen.getByRole('status').textContent).toContain('Saved');

    act(() => {
      vi.advanceTimersByTime(300);
    });
    currentLang = 'ar';
    rerender(<SavedToast />);
    expect(screen.getByRole('status').textContent).toContain('تم الحفظ');

    // 再过 999ms (总计 1799ms) 仍可见
    act(() => {
      vi.advanceTimersByTime(999);
    });
    expect(screen.queryByRole('status')).not.toBeNull();

    // 到达 1800ms 进入退场态，再过 180ms 彻底消失（证明切换语言绝不误杀定时器）
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(document.querySelector('.saved-toast--exiting')).not.toBeNull();

    act(() => {
      vi.advanceTimersByTime(180);
    });
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('refreshes save-failed toast live across language switches and dismisses after 3500ms', () => {
    const { rerender } = render(<SavedToast />);

    act(() => {
      showSaveFailedToast();
    });
    expect(screen.getByRole('status').textContent).toContain('保存失败');

    act(() => {
      vi.advanceTimersByTime(1000);
    });
    currentLang = 'en';
    rerender(<SavedToast />);
    expect(screen.getByRole('status').textContent).toContain('Save failed');

    act(() => {
      vi.advanceTimersByTime(500);
    });
    currentLang = 'ar';
    rerender(<SavedToast />);
    expect(screen.getByRole('status').textContent).toContain('فشل الحفظ');

    act(() => {
      vi.advanceTimersByTime(2000 + 180);
    });
    expect(screen.queryByRole('status')).toBeNull();
  });
});
