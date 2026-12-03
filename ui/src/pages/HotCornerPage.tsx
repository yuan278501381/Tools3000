/* ─────────────────────────────────────────────────────────────────────────────
 * HotCornerPage — 屏幕触发角可视化配置页
 *
 * 功能:
 *   - 中央屏幕示意图 (圆角矩形 + 渐变背景)
 *   - 四角各有一个 Corner Card（显示当前动作 / 允许选择新动作）
 *   - 触发延迟滑块 (100ms ~ 1000ms)
 *   - 全局启用 / 禁用 Toggle
 *   - IPC: hotcorner.getSettings / hotcorner.updateSettings
 * ───────────────────────────────────────────────────────────────────────────── */

import { useState, useEffect, useCallback, useRef, type FC } from 'react';
import { Card, Toggle, SettingRow, SettingGroup, DisabledCascade, Select, PageSkeleton } from '../components/UIKit';
import { HotkeyRecorder } from '../components/HotkeyRecorder';
import { bridgeRequest } from '../hooks/useBridge';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { Keyboard, MonitorUp, Power, Timer } from 'lucide-react';
import { BUILTIN_COMMAND_KEYS } from '../components/gestureModel';
import './HotCornerPage.css';

/* ── 类型定义 ─────────────────────────────────────────────────────────────── */

type CornerPosition = 'topLeft' | 'topRight' | 'bottomLeft' | 'bottomRight';
type CornerActionType = 'none' | 'builtin' | 'hotkey';

interface CornerAction {
  actionType?: CornerActionType;
  /** -1 = 未设置或自定义快捷键, 0..N = 内置命令索引 */
  commandIndex: number;
  /** 当 actionType === 'hotkey' 时的快捷键组合字符串，如 "Win" / "Win+Tab" / "Ctrl+Shift+Esc" */
  keyStroke?: string;
}

interface HotCornerSettings {
  enabled: boolean;
  autoBypassFullscreen?: boolean;
  delay: number;
  corners: Record<CornerPosition, CornerAction>;
}

interface OperationResult {
  success: boolean;
  error?: string;
}

const CUSTOM_HOTKEY_OPTION_VALUE = 'hotkey';

const CUSTOM_HOTKEY_PRESETS: readonly { shortcut: string; labelKey: string }[] = [
  { shortcut: 'Win', labelKey: 'gestureEditor.builtin.showStartMenu' },
  { shortcut: 'Win+Tab', labelKey: 'gestureEditor.builtin.taskView' },
  { shortcut: 'Win+E', labelKey: 'hotcorner.presetFileExplorer' },
  { shortcut: 'Ctrl+Shift+Escape', labelKey: 'hotcorner.presetTaskManager' },
  { shortcut: 'Win+D', labelKey: 'gestureEditor.builtin.showDesktop' },
];

const CORNER_POSITIONS: { key: CornerPosition; cssClass: string; labelKey: 'hotcorner.cornerTL' | 'hotcorner.cornerTR' | 'hotcorner.cornerBL' | 'hotcorner.cornerBR' }[] = [
  { key: 'topLeft',     cssClass: 'tl', labelKey: 'hotcorner.cornerTL' },
  { key: 'topRight',    cssClass: 'tr', labelKey: 'hotcorner.cornerTR' },
  { key: 'bottomLeft',  cssClass: 'bl', labelKey: 'hotcorner.cornerBL' },
  { key: 'bottomRight', cssClass: 'br', labelKey: 'hotcorner.cornerBR' },
];

const DEFAULT_SETTINGS: HotCornerSettings = {
  enabled: false,
  autoBypassFullscreen: true,
  delay: 300,
  corners: {
    topLeft:     { actionType: 'none', commandIndex: -1, keyStroke: '' },
    topRight:    { actionType: 'none', commandIndex: -1, keyStroke: '' },
    bottomLeft:  { actionType: 'none', commandIndex: -1, keyStroke: '' },
    bottomRight: { actionType: 'none', commandIndex: -1, keyStroke: '' },
  },
};

function normalizeCornerAction(raw?: Partial<CornerAction> | null): CornerAction {
  if (!raw) return { actionType: 'none', commandIndex: -1, keyStroke: '' };
  if (raw.actionType === 'hotkey') {
    return {
      actionType: 'hotkey',
      commandIndex: -1,
      keyStroke: typeof raw.keyStroke === 'string' ? raw.keyStroke : '',
    };
  }
  const idx = typeof raw.commandIndex === 'number' ? raw.commandIndex : -1;
  if (idx >= 0) {
    return { actionType: 'builtin', commandIndex: idx, keyStroke: '' };
  }
  return { actionType: 'none', commandIndex: -1, keyStroke: '' };
}

function normalizeSettings(prev: HotCornerSettings, incoming?: Partial<HotCornerSettings> | null): HotCornerSettings {
  const mergedCorners: Record<CornerPosition, CornerAction> = {
    topLeft: normalizeCornerAction(incoming?.corners?.topLeft ?? prev.corners.topLeft),
    topRight: normalizeCornerAction(incoming?.corners?.topRight ?? prev.corners.topRight),
    bottomLeft: normalizeCornerAction(incoming?.corners?.bottomLeft ?? prev.corners.bottomLeft),
    bottomRight: normalizeCornerAction(incoming?.corners?.bottomRight ?? prev.corners.bottomRight),
  };
  return {
    ...prev,
    ...incoming,
    corners: mergedCorners,
  };
}

function formatKeyBadge(shortcut: string): string {
  return shortcut.replace(/\bEscape\b/gi, 'Esc');
}

/* ── 组件 ─────────────────────────────────────────────────────────────────── */

export const HotCornerPage: FC = () => {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<HotCornerSettings>(DEFAULT_SETTINGS);
  const [loading, setLoading] = useState(true);
  const [focusedHotkeyCorner, setFocusedHotkeyCorner] = useState<CornerPosition | null>(null);
  const committedDelayRef = useRef<number>(DEFAULT_SETTINGS.delay);
  const hotkeyRowRefs = useRef<Partial<Record<CornerPosition, HTMLDivElement | null>>>({});

  // ── 加载设置 ────────────────────────────────────────────────────────────
  const reload = useCallback(async () => {
    const data = await bridgeRequest<HotCornerSettings>('hotcorner.getSettings');
    setSettings(prev => {
      const merged = normalizeSettings(prev, data);
      committedDelayRef.current = merged.delay;
      return merged;
    });
  }, []);

  useEffect(() => {
    let active = true;
    bridgeRequest<HotCornerSettings>('hotcorner.getSettings')
      .then(data => {
        if (active) {
          setSettings(prev => {
            const merged = normalizeSettings(prev, data);
            committedDelayRef.current = merged.delay;
            return merged;
          });
        }
      })
      .catch(error => {
        console.error('Failed to load hot-corner settings:', error);
        if (active) toast.error(t('hotcorner.loadFailed'));
      })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const persistPatch = useCallback(async (patch: Record<string, unknown>, rollbackSnapshot: HotCornerSettings) => {
    try {
      const result = await bridgeRequest<OperationResult>('hotcorner.updateSettings', patch);
      if (!result || !result.success) throw new Error(result?.error || t('hotcorner.saveFailed'));
      if (typeof patch.delay === 'number') {
        committedDelayRef.current = patch.delay;
      }
    } catch (error) {
      setSettings(rollbackSnapshot);
      committedDelayRef.current = rollbackSnapshot.delay;
      toast.error(t('hotcorner.saveFailed'), { description: String(error) });
      try { await reload(); } catch { /* keep rolled-back local state usable */ }
    }
  }, [reload, t]);

  // ── 更新设置 ────────────────────────────────────────────────────────────
  const updateSetting = useCallback(<K extends keyof HotCornerSettings>(
    key: K, value: HotCornerSettings[K],
  ) => {
    const snapshot = settings;
    const next = { ...settings, [key]: value };
    setSettings(next);
    void persistPatch({ [key]: value }, snapshot);
  }, [persistPatch, settings]);

  const updateCornerAction = useCallback((position: CornerPosition, nextAction: CornerAction) => {
    const snapshot = settings;
    const nextCorners: Record<CornerPosition, CornerAction> = {
      ...settings.corners,
      [position]: nextAction,
    };
    setSettings({
      ...settings,
      corners: nextCorners,
    });
    void persistPatch({ corners: nextCorners }, snapshot);
  }, [persistPatch, settings]);

  const handleCornerSelectChange = useCallback((position: CornerPosition, value: string) => {
    if (value === CUSTOM_HOTKEY_OPTION_VALUE) {
      const current = settings.corners[position];
      const existingKey = current.actionType === 'hotkey' ? (current.keyStroke ?? '') : '';
      updateCornerAction(position, {
        actionType: 'hotkey',
        commandIndex: -1,
        keyStroke: existingKey,
      });
      setFocusedHotkeyCorner(position);
      window.setTimeout(() => {
        hotkeyRowRefs.current[position]?.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
      }, 40);
      return;
    }
    const idx = parseInt(value, 10);
    if (Number.isNaN(idx) || idx < 0) {
      updateCornerAction(position, { actionType: 'none', commandIndex: -1, keyStroke: '' });
      return;
    }
    updateCornerAction(position, { actionType: 'builtin', commandIndex: idx, keyStroke: '' });
  }, [settings.corners, updateCornerAction]);

  const handleCornerHotkeyChange = useCallback((position: CornerPosition, shortcut: string) => {
    updateCornerAction(position, {
      actionType: 'hotkey',
      commandIndex: -1,
      keyStroke: shortcut.trim(),
    });
  }, [updateCornerAction]);

  const focusCornerHotkeyEditor = useCallback((position: CornerPosition) => {
    setFocusedHotkeyCorner(position);
    hotkeyRowRefs.current[position]?.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
  }, []);

  if (loading) {
    return <PageSkeleton cards={2} rowsPerCard={3} />;
  }

  // ── 构建动作选项列表（置顶“无动作”与“发送自定义快捷键”，过滤已下线 17 与重复 6）──
  const actionOptions = [
    { value: '-1', label: t('hotcorner.noAction') },
    { value: CUSTOM_HOTKEY_OPTION_VALUE, label: t('hotcorner.customHotkey') },
    ...BUILTIN_COMMAND_KEYS
      .map((key, i) => ({ value: String(i), label: t(key) }))
      .filter((opt) => opt.value !== '17' && opt.value !== '6'),
  ];

  const customHotkeyCorners = CORNER_POSITIONS.filter(
    ({ key }) => settings.corners[key].actionType === 'hotkey',
  );

  return (
    <div className="hotcorner-page">
      {/* ── 全局开关 ──────────────────────────────────────────────────── */}
      <SettingGroup title={t('hotcorner.title')} icon={<Power size={18} strokeWidth={2.2} />}>
        <Card>
          <Toggle
            id="hotcorner-enabled"
            label={t('hotcorner.enabled')}
            description={t('hotcorner.enabledDesc')}
            checked={settings.enabled}
            onChange={(v) => updateSetting('enabled', v)}
          />
          <DisabledCascade disabled={!settings.enabled}>
            <Toggle
              id="hotcorner-auto-bypass"
              label={t('hotcorner.autoBypassFullscreen')}
              description={t('hotcorner.autoBypassFullscreenDesc')}
              checked={settings.autoBypassFullscreen ?? true}
              onChange={(v) => updateSetting('autoBypassFullscreen', v)}
            />
          </DisabledCascade>
        </Card>
      </SettingGroup>

      <DisabledCascade disabled={!settings.enabled}>
        {/* ── 屏幕示意图 ────────────────────────────────────────────────── */}
        <SettingGroup title={t('hotcorner.corners')} icon={<MonitorUp size={20} strokeWidth={2.5} />}>
          <Card>
            <div className="hotcorner-page__monitor-wrapper">
              <div className="hotcorner-page__monitor-assembly">
                <div className="hotcorner-page__monitor">
                  {/* 屏幕中央标签 */}
                  <div className="hotcorner-page__monitor-label">
                    <MonitorUp size={32} className="hotcorner-page__monitor-label-icon" />
                    <span className="hotcorner-page__monitor-label-text">
                      {t('hotcorner.screenHint')}
                    </span>
                  </div>

                  {/* 四角装饰连接线 */}
                  <div className="hotcorner-page__connector hotcorner-page__connector--tl" />
                  <div className="hotcorner-page__connector hotcorner-page__connector--tr" />
                  <div className="hotcorner-page__connector hotcorner-page__connector--bl" />
                  <div className="hotcorner-page__connector hotcorner-page__connector--br" />

                  {/* 四角卡片 */}
                  {CORNER_POSITIONS.map(({ key, cssClass, labelKey }) => {
                    const action = settings.corners[key];
                    const isCustomHotkey = action.actionType === 'hotkey';
                    const boundKey = (action.keyStroke ?? '').trim();
                    const hasAction = isCustomHotkey ? boundKey.length > 0 : action.commandIndex >= 0;
                    const selectValue = isCustomHotkey
                      ? CUSTOM_HOTKEY_OPTION_VALUE
                      : String(action.commandIndex);
                    const isBottom = key === 'bottomLeft' || key === 'bottomRight';

                    return (
                      <div
                        key={key}
                        className={`hotcorner-page__corner hotcorner-page__corner--${cssClass}`}
                      >
                        <div className="hotcorner-page__corner-header">
                          <div className="hotcorner-page__corner-label">
                            {t(labelKey)}
                          </div>
                          <span
                            className={`hotcorner-page__corner-indicator ${!hasAction ? 'hotcorner-page__corner-indicator--empty' : ''}`}
                          />
                        </div>
                        <div className="hotcorner-page__corner-select">
                          <Select
                            id={`corner-${key}`}
                            value={selectValue}
                            options={actionOptions}
                            onChange={(v) => handleCornerSelectChange(key, v)}
                            placement={isBottom ? 'top' : 'bottom'}
                            portal
                          />
                        </div>
                        {isCustomHotkey && (
                          <button
                            type="button"
                            className={`hotcorner-page__corner-keybadge ${boundKey ? '' : 'hotcorner-page__corner-keybadge--empty'}`}
                            onClick={() => focusCornerHotkeyEditor(key)}
                            title={t('hotcorner.customHotkeyHint')}
                          >
                            <Keyboard size={13} strokeWidth={2.2} aria-hidden="true" />
                            <span className="hotcorner-page__corner-keybadge-text">
                              {boundKey ? formatKeyBadge(boundKey) : t('hotcorner.customHotkeyUnbound')}
                            </span>
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
                <div className="hotcorner-page__monitor-stand" />
                <div className="hotcorner-page__monitor-base" />
              </div>
            </div>

            {customHotkeyCorners.length > 0 && (
              <div className="hotcorner-page__hotkey-section">
                <div className="hotcorner-page__hotkey-section-header">
                  <Keyboard size={16} strokeWidth={2.2} aria-hidden="true" />
                  <div className="hotcorner-page__hotkey-section-titles">
                    <div className="hotcorner-page__hotkey-section-title">
                      {t('hotcorner.customHotkeySectionTitle')}
                    </div>
                    <div className="hotcorner-page__hotkey-section-desc">
                      {t('hotcorner.customHotkeySectionDesc')}
                    </div>
                  </div>
                </div>
                <div className="hotcorner-page__hotkey-list">
                  {customHotkeyCorners.map(({ key, labelKey }) => {
                    const currentShortcut = settings.corners[key].keyStroke ?? '';
                    const isFocused = focusedHotkeyCorner === key;
                    return (
                      <div
                        key={key}
                        ref={(el) => { hotkeyRowRefs.current[key] = el; }}
                        className={`hotcorner-page__hotkey-row ${isFocused ? 'hotcorner-page__hotkey-row--focused' : ''}`}
                      >
                        <div className="hotcorner-page__hotkey-row-top">
                          <span className="hotcorner-page__hotkey-corner-tag">
                            {t(labelKey)}
                          </span>
                          <div className="hotcorner-page__hotkey-recorder-wrap">
                            <HotkeyRecorder
                              id={`hotcorner-hotkey-${key}`}
                              value={currentShortcut}
                              onChange={(v) => handleCornerHotkeyChange(key, v)}
                              placeholder={t('hotcorner.customHotkeyPlaceholder')}
                              ariaLabel={`${t(labelKey)} ${t('hotcorner.customHotkey')}`}
                              disabled={!settings.enabled}
                              allowSingleKey
                              nativeCapture
                              allowSystemCombos
                            />
                          </div>
                        </div>
                        <div className="hotcorner-page__hotkey-presets">
                          <span className="hotcorner-page__hotkey-presets-label">
                            {t('hotcorner.customHotkeyPresets')}
                          </span>
                          {CUSTOM_HOTKEY_PRESETS.map((preset) => {
                            const isActive = currentShortcut.toLowerCase() === preset.shortcut.toLowerCase();
                            return (
                              <button
                                key={preset.shortcut}
                                type="button"
                                className={`hotcorner-page__hotkey-preset-chip ${isActive ? 'hotcorner-page__hotkey-preset-chip--active' : ''}`}
                                onClick={() => handleCornerHotkeyChange(key, preset.shortcut)}
                              >
                                <span className="hotcorner-page__hotkey-preset-kbd">
                                  {formatKeyBadge(preset.shortcut)}
                                </span>
                                <span>{t(preset.labelKey as never)}</span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}
          </Card>
        </SettingGroup>
      </DisabledCascade>

      <DisabledCascade disabled={!settings.enabled}>
        {/* ── 触发延迟 ──────────────────────────────────────────────────── */}
        <SettingGroup title={t('hotcorner.advanced')} icon={<Timer size={18} strokeWidth={2.2} />}>
          <Card>
            <SettingRow
              label={t('hotcorner.delay')}
              description={t('hotcorner.delayDesc')}
            >
              <div className="hotcorner-page__slider-wrapper">
                <input
                  type="range"
                  className="hotcorner-page__slider"
                  min={100}
                  max={1000}
                  step={50}
                  value={settings.delay}
                  onChange={(e) => setSettings(prev => ({ ...prev, delay: parseInt(e.target.value, 10) }))}
                  onPointerUp={(e) => {
                    const committed = parseInt(e.currentTarget.value, 10);
                    void persistPatch({ delay: committed }, { ...settings, delay: committedDelayRef.current });
                  }}
                  onKeyUp={(e) => {
                    const committed = parseInt(e.currentTarget.value, 10);
                    void persistPatch({ delay: committed }, { ...settings, delay: committedDelayRef.current });
                  }}
                />
                <span className="hotcorner-page__slider-value">{settings.delay}ms</span>
              </div>
            </SettingRow>
          </Card>
        </SettingGroup>
      </DisabledCascade>
    </div>
  );
};
