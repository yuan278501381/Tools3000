/* @vitest-environment jsdom */

import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { OnboardingModal } from './OnboardingModal';
import * as bridge from '../hooks/useBridge';

// Mock i18next
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: string | Record<string, unknown>) => {
      if (options && typeof options === 'object' && options.current && options.total) {
        return `Step ${options.current} of ${options.total}`;
      }
      return key;
    },
  }),
}));

describe('OnboardingModal', () => {
  const onCompleteMock = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(bridge, 'bridgeRequest').mockResolvedValue(null);
  });

  afterEach(() => {
    cleanup();
  });

  it('renders Step 0 with 8 flagship capability cards (2x4) and clean title without boastful subtitle', () => {
    const { container } = render(<OnboardingModal onComplete={onCompleteMock} />);

    // Step 0 header — clean standalone title without welcomeSubtitle line
    expect(screen.getByText('onboarding.welcomeTitle')).toBeTruthy();
    expect(screen.queryByText('onboarding.welcomeSubtitle')).toBeNull();

    // 8 Flagship features inside .onboarding__features container
    const featuresContainer = container.querySelector('.onboarding__features');
    expect(featuresContainer).toBeTruthy();

    const cards = featuresContainer?.querySelectorAll('.onboarding__feature-card');
    expect(cards?.length).toBe(8);
    expect(cards?.[1]?.textContent).toContain('onboarding.featureCapture');
    expect(cards?.[2]?.textContent).toContain('onboarding.featureGesture');

    expect(screen.getByText('onboarding.featureSearch')).toBeTruthy();
    expect(screen.getByText('onboarding.featureClipboard')).toBeTruthy();
    expect(screen.getByText('onboarding.featureCapture')).toBeTruthy();
    expect(screen.getByText('onboarding.featureDialogEnhancer')).toBeTruthy();
    expect(screen.getByText('onboarding.featureStudio')).toBeTruthy();
    expect(screen.getAllByText('onboarding.featureGesture').length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText('onboarding.featureWindowManager')).toBeTruthy();
    expect(screen.getByText('onboarding.featureWindowManagerDesc')).toBeTruthy();
    expect(screen.getByText('onboarding.featurePresentRemote')).toBeTruthy();
    expect(screen.getByText('onboarding.featurePresentRemoteDesc')).toBeTruthy();
  });

  it('navigates through steps to shortcuts (including Paste Queue, SnapZones, Workspaces), 3 showcase tabs, and completion tips', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    // Step 0 -> Step 1 (Shortcuts & Omni Search Prefixes)
    const nextButton = screen.getByRole('button', { name: /onboarding\.next/i });
    await act(async () => {
      fireEvent.click(nextButton);
    });

    expect(screen.getByText('onboarding.shortcutsTitle')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutClipboard')).toBeTruthy();
    expect(screen.getByText('Alt + V')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutPasteQueueNext')).toBeTruthy();
    expect(screen.getByText('Alt + Q')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutPasteQueueRecord')).toBeTruthy();
    expect(screen.getByText('Alt + Shift + Q')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutSnapZones')).toBeTruthy();
    expect(screen.getByText('Win + Shift + ~')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutWorkspaceHub')).toBeTruthy();
    expect(screen.getByText('Win + Ctrl + ~')).toBeTruthy();
    expect(screen.getByText('onboarding.shortcutPin')).toBeTruthy();
    expect(screen.getByText('F3')).toBeTruthy();
    expect(screen.getByText('app:')).toBeTruthy();
    expect(screen.getByText('bm:')).toBeTruthy();
    expect(screen.getByText('cmd:')).toBeTruthy();
    expect(screen.getByText('content:')).toBeTruthy();
    expect(screen.getByText('Space')).toBeTruthy();
    expect(screen.getByText('onboarding.searchSyntaxQuickLook')).toBeTruthy();

    // Step 1 -> Step 2 (Gestures, Edge Wheel Tip & 3-Tab Practical Showcase)
    await act(async () => {
      fireEvent.click(nextButton);
    });

    expect(screen.getByText('onboarding.gestureTitle')).toBeTruthy();
    expect(screen.getByText('onboarding.edgeWheelTip')).toBeTruthy();
    expect(screen.getByText('onboarding.tabWindows')).toBeTruthy();
    expect(screen.getByText('onboarding.tabPasteQueue')).toBeTruthy();
    expect(screen.getByText('onboarding.tabPresentRemote')).toBeTruthy();

    // Initial showcase tab is SnapZones & Workspaces
    expect(screen.getByText('onboarding.windowsItem1')).toBeTruthy();
    expect(screen.getByText('onboarding.windowsItem2')).toBeTruthy();

    // Switch tab to Paste Queue
    const queueTab = screen.getByRole('tab', { name: /onboarding\.tabPasteQueue/i });
    await act(async () => {
      fireEvent.click(queueTab);
    });
    expect(screen.getByText('onboarding.queueItem1')).toBeTruthy();
    expect(screen.getByText('onboarding.queueItem4')).toBeTruthy();

    // Switch tab to Present & Remote
    const presentTab = screen.getByRole('tab', { name: /onboarding\.tabPresentRemote/i });
    await act(async () => {
      fireEvent.click(presentTab);
    });
    expect(screen.getByText('onboarding.presentItem1')).toBeTruthy();
    expect(screen.getByText('onboarding.presentItem4')).toBeTruthy();

    // Step 2 -> Step 3 (Complete + Quick Tips)
    await act(async () => {
      fireEvent.click(nextButton);
    });

    expect(screen.getByText('onboarding.completeTitle')).toBeTruthy();
    expect(screen.getByText('onboarding.completeTipPicasa')).toBeTruthy();
    expect(screen.getByText('onboarding.completeTipTextExpander')).toBeTruthy();
    expect(screen.getByText('onboarding.completeTipCloudSync')).toBeTruthy();
    expect(screen.getByText('onboarding.completeTipModules')).toBeTruthy();
    const startButton = screen.getByRole('button', { name: /onboarding\.startButton/i });
    await act(async () => {
      fireEvent.click(startButton);
    });

    expect(onCompleteMock).toHaveBeenCalledTimes(1);
  });

  it('hydrates live clipboard, paste queue, workspace hub, and pin hotkeys from hotkey.getAll bridge response', async () => {
    vi.spyOn(bridge, 'bridgeRequest').mockImplementation(async (method: string) => {
      if (method === 'hotkey.getAll') {
        return [
          { name: 'Toggle Clipboard', shortcut: 'Ctrl+Shift+V' },
          { name: 'Paste Queue Next', shortcut: 'Ctrl+Alt+Q' },
          { name: 'WindowKit: Open Workspace Hub', shortcut: 'Ctrl+Alt+W' },
          { name: 'Pin Paste', shortcut: 'Ctrl+F3' },
        ];
      }
      return null;
    });

    await act(async () => {
      render(<OnboardingModal onComplete={onCompleteMock} />);
    });

    const nextButton = screen.getByRole('button', { name: /onboarding\.next/i });
    await act(async () => {
      fireEvent.click(nextButton);
    });

    expect(screen.getByText('Ctrl + Shift + V')).toBeTruthy();
    expect(screen.getByText('Ctrl + Alt + Q')).toBeTruthy();
    expect(screen.getByText('Ctrl + Alt + W')).toBeTruthy();
    expect(screen.getByText('Ctrl + F3')).toBeTruthy();
  });

  it('supports backwards navigation via the previous button', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    const nextButton = screen.getByRole('button', { name: /onboarding\.next/i });
    await act(async () => {
      fireEvent.click(nextButton);
    });
    expect(screen.getByText('onboarding.shortcutsTitle')).toBeTruthy();

    const prevButton = screen.getByRole('button', { name: /onboarding\.prev/i });
    await act(async () => {
      fireEvent.click(prevButton);
    });
    expect(screen.getByText('onboarding.welcomeTitle')).toBeTruthy();
  });

  it('navigates via dot indicator buttons', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    const step3Dot = screen.getByRole('button', { name: 'Step 3 of 4' });
    await act(async () => {
      fireEvent.click(step3Dot);
    });
    expect(screen.getByText('onboarding.gestureTitle')).toBeTruthy();
  });

  it('navigates forward and backward with arrow keys, and closes with Escape', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    // ArrowRight advances to Step 1
    await act(async () => {
      fireEvent.keyDown(window, { key: 'ArrowRight' });
    });
    expect(screen.getByText('onboarding.shortcutsTitle')).toBeTruthy();

    // ArrowLeft retreats to Step 0
    await act(async () => {
      fireEvent.keyDown(window, { key: 'ArrowLeft' });
    });
    expect(screen.getByText('onboarding.welcomeTitle')).toBeTruthy();

    // Escape triggers onComplete
    await act(async () => {
      fireEvent.keyDown(window, { key: 'Escape' });
    });
    expect(onCompleteMock).toHaveBeenCalledTimes(1);
  });

  it('switches showcase tabs using arrow keys across all 3 practical tabs when a tab is focused', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    // Navigate to Step 2
    const step2Dot = screen.getByRole('button', { name: 'Step 3 of 4' });
    await act(async () => {
      fireEvent.click(step2Dot);
    });

    const windowsTab = screen.getByRole('tab', { name: /onboarding\.tabWindows/i });
    windowsTab.focus();

    // ArrowRight -> Paste Queue tab
    await act(async () => {
      fireEvent.keyDown(window, { key: 'ArrowRight' });
    });
    expect(screen.getByText('onboarding.queueItem1')).toBeTruthy();

    // ArrowRight -> Present & Remote tab
    const queueTab = screen.getByRole('tab', { name: /onboarding\.tabPasteQueue/i });
    queueTab.focus();
    await act(async () => {
      fireEvent.keyDown(window, { key: 'ArrowRight' });
    });
    expect(screen.getByText('onboarding.presentItem1')).toBeTruthy();

    // ArrowLeft -> back to Paste Queue tab
    const presentTab = screen.getByRole('tab', { name: /onboarding\.tabPresentRemote/i });
    presentTab.focus();
    await act(async () => {
      fireEvent.keyDown(window, { key: 'ArrowLeft' });
    });
    expect(screen.getByText('onboarding.queueItem1')).toBeTruthy();
  });

  it('triggers onComplete when clicking the skip button', async () => {
    render(<OnboardingModal onComplete={onCompleteMock} />);

    const skipButton = screen.getByRole('button', { name: /onboarding\.skip/i });
    await act(async () => {
      fireEvent.click(skipButton);
    });

    expect(onCompleteMock).toHaveBeenCalledTimes(1);
  });

  it('triggers onComplete when clicking the backdrop, but not when clicking inside the card', async () => {
    const { container } = render(<OnboardingModal onComplete={onCompleteMock} />);

    const card = container.querySelector('.onboarding__card');
    expect(card).toBeTruthy();
    if (card) {
      await act(async () => {
        fireEvent.click(card);
      });
      expect(onCompleteMock).not.toHaveBeenCalled();
    }

    const backdrop = container.querySelector('.onboarding');
    expect(backdrop).toBeTruthy();
    if (backdrop) {
      await act(async () => {
        fireEvent.click(backdrop);
      });
      expect(onCompleteMock).toHaveBeenCalledTimes(1);
    }
  });

  it('does NOT close when mousedown starts inside onboarding card and mouseup/click lands on backdrop (#101)', async () => {
    const { container } = render(<OnboardingModal onComplete={onCompleteMock} />);

    const card = container.querySelector('.onboarding__card') as HTMLElement;
    const backdrop = container.querySelector('.onboarding') as HTMLElement;
    expect(card).toBeTruthy();
    expect(backdrop).toBeTruthy();

    await act(async () => {
      fireEvent.mouseDown(card);
      fireEvent.mouseUp(backdrop);
      fireEvent.click(backdrop);
    });
    expect(onCompleteMock).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.mouseDown(backdrop);
      fireEvent.mouseUp(backdrop);
      fireEvent.click(backdrop);
    });
    expect(onCompleteMock).toHaveBeenCalledTimes(1);
  });

  it('stops propagation of mouse wheel events on the backdrop', () => {
    const { container } = render(<OnboardingModal onComplete={onCompleteMock} />);
    const backdrop = container.querySelector('.onboarding');
    expect(backdrop).toBeTruthy();
    if (backdrop) {
      const event = new Event('wheel', { bubbles: true, cancelable: true });
      const stopSpy = vi.spyOn(event, 'stopPropagation');
      fireEvent(backdrop, event);
      expect(stopSpy).toHaveBeenCalled();
    }
  });
});
