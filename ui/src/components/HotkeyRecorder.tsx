/* ─────────────────────────────────────────────────────────────────────────────
 * HotkeyRecorder — 交互式快捷键录入器
 *
 * 功能:
 *   - 点击进入录入模式（边框高亮 + 提示文字 "按下快捷键..."）
 *   - 实时监听键盘事件，显示当前按下的键组合
 *   - 支持 Ctrl / Alt / Shift / Win + 任意键
 *   - 每个修饰键用独立的圆角胶囊渲染（macOS 偏好风格）
 *   - Esc 取消录入，Backspace 清除当前绑定
 *   - 录入完成（松开所有键）后自动确认
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useCallback, useRef, useEffect, type FC, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { X, AlertCircle } from 'lucide-react';
import { useControlA11y } from './ControlA11yContext';
import { useBridgeEvent } from '../hooks/useBridge';
import { acquireHotkeyPause, releaseHotkeyPause } from '../utils/hotkeyPauseCoordinator';
import {
  MODIFIER_KEYS,
  DOUBLE_TAP_MODIFIERS,
  parseDoubleTapModifier,
  normalizeKey,
  parseHotkeyTokens,
  isSafeKeyCombo,
} from '../utils/hotkeyFormat';
import './HotkeyRecorder.css';

const DOUBLE_TAP_MAX_HOLD_MS = 280;
const DOUBLE_TAP_MAX_GAP_MS = 400;

interface HotkeyRecorderProps {
  /** 当前快捷键值, 格式如 "Ctrl+Shift+A" */
  value: string;
  /** 快捷键变更回调 */
  onChange: (value: string) => void;
  /** 未绑定时的占位文字 */
  placeholder?: string;
  /** 唯一标识 */
  id: string;
  ariaLabel?: string;
  /** 是否禁用录入与清空 */
  disabled?: boolean;
  /**
   * 允许录入单个按键（如 Delete / Backspace / Enter / 方向键等），专用于手势发送按键等
   * 目标窗口动作场景；默认 false 保持全局热键防误触校验。
   */
  allowSingleKey?: boolean;
  /**
   * 允许录入双击同一修饰键（Double+Ctrl / Double+Alt / Double+Shift），
   * 全局快捷键模式默认开启，手势发送单键模式默认关闭。
   */
  allowDoubleTapModifier?: boolean;
  /**
   * 是否开启底层 WH_KEYBOARD_LL 原生录键通道；默认跟随 `!allowSingleKey`，
   * 传 `true` 可在发送单键模式下同步无弹窗录制 Win+Tab / Win+E / Ctrl+Shift+Esc 等系统键。
   */
  nativeCapture?: boolean;
  /**
   * 是否允许原生录键通道捕获单按 Win 键与 Ctrl+Shift+Esc / Alt+Tab 等系统动作组合键
   * （需配合 `nativeCapture` 使用，适用于触发角/手势发送快捷键）。
   */
  allowSystemCombos?: boolean;
  /**
   * 允许录入鼠标中键（MouseMiddle / Ctrl+MouseMiddle 等），专用于截图界面上下文快捷动作；
   * 默认 false，避免全局系统热键误录鼠标按键。
   */
  allowMouseMiddle?: boolean;
  /**
   * 显式占满父容器宽度（用于独立表单字段或需要拉满整行的场景）；默认按内容紧凑自适应，
   * 确保与同行操作按钮并排时绝不强制折行。
   */
  fullWidth?: boolean;
}

interface DoubleTapTrackState {
  mod: string | null;
  phase: 'idle' | 'first_down' | 'waiting_second';
  firstDownAt: number;
  firstUpAt: number;
}

export const HotkeyRecorder: FC<HotkeyRecorderProps> = ({
  value,
  onChange,
  placeholder,
  id,
  ariaLabel,
  disabled = false,
  allowSingleKey = false,
  allowDoubleTapModifier,
  nativeCapture,
  allowSystemCombos = false,
  allowMouseMiddle = false,
  fullWidth = false,
}) => {
  const doubleTapAllowed = allowDoubleTapModifier ?? !allowSingleKey;
  const nativeCaptureEnabled = nativeCapture ?? !allowSingleKey;
  const systemCombosEnabled = nativeCaptureEnabled && allowSystemCombos;
  const { t } = useTranslation();
  const a11y = useControlA11y();
  const [recording, setRecording] = useState(false);
  const [activeKeys, setActiveKeys] = useState<string[]>([]);
  const [waitingSecondTapMod, setWaitingSecondTapMod] = useState<string | null>(null);
  const [warningTip, setWarningTip] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const recordingRef = useRef(false);
  const holdsPauseLockRef = useRef(false);
  const holdsNativeCaptureRef = useRef(false);
  const holdsSystemCombosRef = useRef(false);
  const pendingRef = useRef<string | null>(null);
  const doubleTapRef = useRef<DoubleTapTrackState>({ mod: null, phase: 'idle', firstDownAt: 0, firstUpAt: 0 });
  const doubleTapTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const warningTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const lockHotkeyPause = useCallback(() => {
    if (!holdsPauseLockRef.current) {
      holdsPauseLockRef.current = true;
      holdsNativeCaptureRef.current = nativeCaptureEnabled;
      holdsSystemCombosRef.current = systemCombosEnabled;
      acquireHotkeyPause(
        nativeCaptureEnabled
          ? systemCombosEnabled
            ? { nativeCapture: true, allowSystemCombos: true }
            : { nativeCapture: true }
          : undefined,
      );
    }
  }, [nativeCaptureEnabled, systemCombosEnabled]);

  const unlockHotkeyPause = useCallback(() => {
    if (holdsPauseLockRef.current) {
      const hadNativeCapture = holdsNativeCaptureRef.current;
      const hadSystemCombos = holdsSystemCombosRef.current;
      holdsPauseLockRef.current = false;
      holdsNativeCaptureRef.current = false;
      holdsSystemCombosRef.current = false;
      releaseHotkeyPause(
        hadNativeCapture
          ? hadSystemCombos
            ? { nativeCapture: true, allowSystemCombos: true }
            : { nativeCapture: true }
          : undefined,
      );
    }
  }, []);

  const clearWarning = useCallback(() => {
    if (warningTimerRef.current) {
      clearTimeout(warningTimerRef.current);
      warningTimerRef.current = null;
    }
    setWarningTip(false);
  }, []);

  const clearDoubleTapState = useCallback(() => {
    if (doubleTapTimerRef.current) {
      clearTimeout(doubleTapTimerRef.current);
      doubleTapTimerRef.current = null;
    }
    doubleTapRef.current = { mod: null, phase: 'idle', firstDownAt: 0, firstUpAt: 0 };
    setWaitingSecondTapMod(null);
  }, []);

  // ── 进入录入模式 ──────────────────────────────────────────────────────────
  const startRecording = useCallback(() => {
    if (disabled) return;
    recordingRef.current = true;
    setRecording(true);
    setActiveKeys([]);
    pendingRef.current = null;
    clearDoubleTapState();
    clearWarning();
    lockHotkeyPause();
  }, [clearDoubleTapState, clearWarning, disabled, lockHotkeyPause]);

  // ── 退出录入模式 (不保存) ─────────────────────────────────────────────────
  const cancelRecording = useCallback(() => {
    recordingRef.current = false;
    setRecording(false);
    setActiveKeys([]);
    pendingRef.current = null;
    clearDoubleTapState();
    clearWarning();
    unlockHotkeyPause();
  }, [clearDoubleTapState, clearWarning, unlockHotkeyPause]);

  // ── 确认录入结果 ──────────────────────────────────────────────────────────
  const confirmRecording = useCallback((hotkeyStr: string) => {
    recordingRef.current = false;
    setRecording(false);
    setActiveKeys([]);
    clearDoubleTapState();
    clearWarning();
    if (hotkeyStr && hotkeyStr !== value) {
      onChange(hotkeyStr);
    }
    pendingRef.current = null;
    unlockHotkeyPause();
  }, [clearDoubleTapState, clearWarning, onChange, unlockHotkeyPause, value]);

  // 组件卸载时若仍处于录入状态则确保恢复全局热键引用计数
  useEffect(() => {
    return () => {
      clearDoubleTapState();
      clearWarning();
      recordingRef.current = false;
      unlockHotkeyPause();
    };
  }, [clearDoubleTapState, clearWarning, unlockHotkeyPause]);

  // 父级级联禁用时自动退出录制态并归还全局热键暂停锁
  useEffect(() => {
    if (disabled && recordingRef.current) {
      cancelRecording();
    }
  }, [disabled, cancelRecording]);

  // ── 接收 C++ WH_KEYBOARD_LL 原生录键通道直推的系统保留键（如 Win / Win+Tab / Win+E / Ctrl+Shift+Esc）──
  useBridgeEvent('hotkey:nativeKeyCaptured', (rawData) => {
    if (!recordingRef.current || !nativeCaptureEnabled) return;
    const payload = rawData && typeof rawData === 'object' ? (rawData as { hotkey?: unknown }) : null;
    const captured = typeof payload?.hotkey === 'string' ? payload.hotkey.trim() : '';
    if (!captured) return;
    confirmRecording(captured);
  });

  // ── 键盘事件监听 ──────────────────────────────────────────────────────────
  useEffect(() => {
    if (!recording) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      const key = e.key;

      // Esc 取消 (仅在未按下任何修饰键时生效，避免与 Ctrl+Esc 等快捷键冲突)
      if (key === 'Escape' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        cancelRecording();
        return;
      }

      // 全局热键模式下 Backspace 清除绑定；手势发送单键模式下 Backspace 作为合法可录入按键
      if (!allowSingleKey && key === 'Backspace' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        onChange('');
        recordingRef.current = false;
        setRecording(false);
        setActiveKeys([]);
        pendingRef.current = null;
        clearWarning();
        unlockHotkeyPause();
        return;
      }

      // 收集当前修饰键
      const mods: string[] = [];
      if (e.ctrlKey) mods.push('Ctrl');
      if (e.altKey) mods.push('Alt');
      if (e.shiftKey) mods.push('Shift');
      if (e.metaKey) mods.push('Win');

      const isSpace = e.code === 'Space' || key === ' ' || key === 'Spacebar' || e.keyCode === 32;

      if (MODIFIER_KEYS.has(key) && !isSpace) {
        // 仅按下了修饰键：若开启修饰键双击录制且为单一白名单修饰键，跟踪 Down -> Up -> Down 闭环
        clearWarning();
        if (doubleTapAllowed && mods.length === 1 && DOUBLE_TAP_MODIFIERS.has(mods[0])) {
          const mod = mods[0];
          const now = Date.now();
          if (e.repeat) {
            if (
              doubleTapRef.current.phase === 'first_down' &&
              now - doubleTapRef.current.firstDownAt > DOUBLE_TAP_MAX_HOLD_MS
            ) {
              clearDoubleTapState();
            }
            setActiveKeys([...mods]);
            return;
          }
          if (
            doubleTapRef.current.phase === 'waiting_second' &&
            doubleTapRef.current.mod === mod &&
            now - doubleTapRef.current.firstUpAt <= DOUBLE_TAP_MAX_GAP_MS
          ) {
            const comboStr = `Double+${mod}`;
            clearDoubleTapState();
            setActiveKeys(['Double', mod]);
            pendingRef.current = comboStr;
            return;
          }
          if (doubleTapTimerRef.current) {
            clearTimeout(doubleTapTimerRef.current);
            doubleTapTimerRef.current = null;
          }
          setWaitingSecondTapMod(null);
          doubleTapRef.current = { mod, phase: 'first_down', firstDownAt: now, firstUpAt: 0 };
          setActiveKeys([...mods]);
          pendingRef.current = null;
        } else {
          clearDoubleTapState();
          setActiveKeys([...mods]);
          pendingRef.current = null;
        }
      } else {
        // 修饰键 + 主键 → 完成组合（立即中止修饰键双击候选）
        clearDoubleTapState();
        const mainKey = normalizeKey(e);
        if (!mainKey) {
          // 忽略无法映射的 IME 占位事件（如无物理 code 的 Process / Dead），保持当前修饰键显示
          setActiveKeys([...mods]);
          return;
        }
        const filteredMods = mods.filter(m => m !== mainKey);
        const combo = [...filteredMods, mainKey];
        setActiveKeys(combo);

        if (allowSingleKey || isSafeKeyCombo(filteredMods, mainKey)) {
          clearWarning();
          pendingRef.current = combo.join('+');
        } else {
          // 不安全的单键（如单字母、单数字、单符号），提示用户配合修饰键
          pendingRef.current = null;
          setWarningTip(true);
          if (warningTimerRef.current) clearTimeout(warningTimerRef.current);
          warningTimerRef.current = setTimeout(() => {
            setWarningTip(false);
          }, 3000);
        }
      }
    };

    const handleKeyUp = (e: KeyboardEvent) => {
      // 当有挂起的合法组合键或双击修饰键时，在松开任意键后确认
      if (pendingRef.current) {
        confirmRecording(pendingRef.current);
        return;
      }
      // 检测首次修饰键轻触释放：若按住 <= 280ms 则进入等待第二次轻击窗口 (400ms)
      if (
        doubleTapAllowed &&
        doubleTapRef.current.phase === 'first_down' &&
        doubleTapRef.current.mod &&
        !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey
      ) {
        const now = Date.now();
        const mod = doubleTapRef.current.mod;
        if (now - doubleTapRef.current.firstDownAt <= DOUBLE_TAP_MAX_HOLD_MS) {
          doubleTapRef.current = { mod, phase: 'waiting_second', firstDownAt: doubleTapRef.current.firstDownAt, firstUpAt: now };
          setWaitingSecondTapMod(mod);
          setActiveKeys([]);
          if (doubleTapTimerRef.current) clearTimeout(doubleTapTimerRef.current);
          doubleTapTimerRef.current = setTimeout(() => {
            doubleTapRef.current = { mod: null, phase: 'idle', firstDownAt: 0, firstUpAt: 0 };
            setWaitingSecondTapMod(null);
          }, DOUBLE_TAP_MAX_GAP_MS);
          return;
        }
        clearDoubleTapState();
      }
      // 如果未构成合法组合且所有修饰键均已松开，重置活跃按键显示
      if (!e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        setActiveKeys([]);
      }
    };

    const handleMouseDown = (e: MouseEvent) => {
      if (!allowMouseMiddle || e.button !== 1) return;
      e.preventDefault();
      e.stopPropagation();
      const mods: string[] = [];
      if (e.ctrlKey) mods.push('Ctrl');
      if (e.altKey) mods.push('Alt');
      if (e.shiftKey) mods.push('Shift');
      if (e.metaKey) mods.push('Win');
      const combo = [...mods, 'MouseMiddle'];
      clearDoubleTapState();
      clearWarning();
      setActiveKeys(combo);
      confirmRecording(combo.join('+'));
    };

    const handleAuxClick = (e: MouseEvent) => {
      if (!allowMouseMiddle || e.button !== 1) return;
      e.preventDefault();
      e.stopPropagation();
    };

    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('keyup', handleKeyUp, true);
    if (allowMouseMiddle) {
      window.addEventListener('mousedown', handleMouseDown, true);
      window.addEventListener('auxclick', handleAuxClick, true);
    }

    return () => {
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('keyup', handleKeyUp, true);
      if (allowMouseMiddle) {
        window.removeEventListener('mousedown', handleMouseDown, true);
        window.removeEventListener('auxclick', handleAuxClick, true);
      }
    };
  }, [recording, allowSingleKey, allowMouseMiddle, doubleTapAllowed, cancelRecording, clearDoubleTapState, confirmRecording, onChange, clearWarning, unlockHotkeyPause]);

  // ── 点击外部退出录入 ──────────────────────────────────────────────────────
  useEffect(() => {
    if (!recording) return;

    const handleClickOutside = (e: MouseEvent) => {
      if (allowMouseMiddle && e.button === 1) return;
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        cancelRecording();
      }
    };

    const timer = setTimeout(() => {
      document.addEventListener('mousedown', handleClickOutside);
    }, 0);

    return () => {
      clearTimeout(timer);
      document.removeEventListener('mousedown', handleClickOutside);
    };
  }, [recording, allowMouseMiddle, cancelRecording]);

  // ── 解析已绑定的快捷键字符串为 token 列表 ─────────────────────────────────
  const parsedDoubleMod = parseDoubleTapModifier(value || '');
  const parsedKeys = parseHotkeyTokens(value || '');

  const formatDisplayToken = (token: string): string => {
    if (token === 'MouseMiddle') {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return String(t('hotkey.mouseMiddle' as any, 'Middle Click'));
    }
    return token;
  };

  // ── 渲染物理键帽簇 ────────────────────────────────────────────────────────
  const renderKeys = (keys: string[]) => {
    if (keys.length === 0) return null;

    if (keys.length === 2 && keys[0] === 'Double' && DOUBLE_TAP_MODIFIERS.has(keys[1])) {
      return (
        <span className="hotkey-recorder__keys">
          <kbd className="hotkey-recorder__key">
            {t('hotkey.doubleTapDisplay', 'Double {{key}}', { key: keys[1] })}
          </kbd>
        </span>
      );
    }

    return (
      <span className="hotkey-recorder__keys">
        {keys.map((key, idx) => (
          <span key={`${key}-${idx}`} style={{ display: 'inline-flex', alignItems: 'center' }}>
            {idx > 0 && <span className="hotkey-recorder__separator">+</span>}
            <kbd className="hotkey-recorder__key">{formatDisplayToken(key)}</kbd>
          </span>
        ))}
      </span>
    );
  };

  const defaultPlaceholder = placeholder ?? t('capture.pressToBind', 'Press any key combination...');
  const recordingPlaceholder = doubleTapAllowed
    ? t('hotkey.pressKeysOrDoubleTap', 'Press combo or double-tap Ctrl/Alt/Shift...')
    : allowMouseMiddle
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      ? String(t('hotkey.pressKeysOrMiddleClick' as any, 'Press a key, combo, or middle-click...'))
      : t('hotkey.pressKeys', 'Press a key or combination...');
  const formattedAccessibleValue = parsedDoubleMod
    ? t('hotkey.doubleTapDisplay', 'Double {{key}}', { key: parsedDoubleMod })
    : (parsedKeys.length > 0 ? parsedKeys.map(formatDisplayToken).join('+') : defaultPlaceholder);

  return (
    <div ref={containerRef} className={`hotkey-recorder-wrap${fullWidth ? ' hotkey-recorder-wrap--full' : ''}`}>
      <button
        id={id}
        type="button"
        disabled={disabled}
        className={`hotkey-recorder ${recording ? 'hotkey-recorder--recording' : ''}`}
        onClick={() => !disabled && !recording && startRecording()}
        onKeyDown={(e: ReactKeyboardEvent) => {
          if (!disabled && !recording && (e.key === 'Enter' || e.key === ' ')) {
            e.preventDefault();
            startRecording();
            return;
          }
          if (recording && e.key === 'Tab') e.preventDefault();
        }}
        aria-pressed={recording}
        aria-labelledby={!ariaLabel && a11y.labelledBy ? `${a11y.labelledBy} ${id}-value` : undefined}
        aria-describedby={a11y.describedBy}
        aria-label={ariaLabel
          ? `${ariaLabel}: ${recording ? recordingPlaceholder : formattedAccessibleValue}`
          : a11y.labelledBy ? undefined : formattedAccessibleValue}
      >
        <span id={`${id}-value`} className="sr-only">
          {recording ? recordingPlaceholder : formattedAccessibleValue}
        </span>
        <span className="hotkey-recorder__content" aria-hidden="true">
          {recording ? (
            activeKeys.length > 0 ? renderKeys(activeKeys) : waitingSecondTapMod ? (
              <span className="hotkey-recorder__placeholder">
                {t('hotkey.tapAgainToDouble', 'Tap {{key}} again...', { key: waitingSecondTapMod })}
              </span>
            ) : (
              <span className="hotkey-recorder__placeholder">{recordingPlaceholder}</span>
            )
          ) : (
            parsedKeys.length > 0 ? renderKeys(parsedKeys) : (
              <span className="hotkey-recorder__placeholder">{defaultPlaceholder}</span>
            )
          )}
        </span>
      </button>
      {value && !recording && !disabled && (
        <button
          type="button"
          className="hotkey-recorder__clear"
          onClick={() => onChange('')}
          aria-label={t('hotkey.clearBinding', 'Clear hotkey binding')}
          title={t('hotkey.clearBinding', 'Clear hotkey binding')}
        >
          <X size={12} strokeWidth={2.5} />
        </button>
      )}
      {recording && warningTip && (
        <div className="hotkey-recorder__tip" role="alert">
          <AlertCircle size={13} className="hotkey-recorder__tip-icon" />
          <span>{t('hotkey.needModifier', 'Letters and symbols must be used with Ctrl, Alt, or Win')}</span>
        </div>
      )}
    </div>
  );
};
