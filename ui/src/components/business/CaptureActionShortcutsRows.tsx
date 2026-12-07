/* ─────────────────────────────────────────────────────────────────────────────
 * CaptureActionShortcutsRows — 截图界面内上下文快捷键复用配置行组件
 *
 * 同时服务于：
 *   1. CapturePage（「截图与标注」页签内「截图界面快捷操作」卡片）
 *   2. HotkeysPage（「快捷键总览」内独立「功能内快捷键 · 截图界面」分区）
 *
 * 严格遵循零 Emoji 矢量体系、@container 自适应布局与清晰作用域区分。
 * ───────────────────────────────────────────────────────────────────────────── */

import { useMemo, type FC } from 'react';
import { useTranslation } from 'react-i18next';
import { AlertTriangle, Layers, MinusCircle, RotateCcw } from 'lucide-react';
import { Button } from '../UIKit';
import { HotkeyRecorder } from '../HotkeyRecorder';
import {
  CAPTURE_ACTION_SHORTCUT_SPECS,
  detectCaptureContextConflicts,
  isCaptureShortcutsDefault,
  type CaptureActionShortcutKey,
  type CaptureActionShortcutSpec,
  type CaptureActionShortcutValues,
} from '../../config/captureShortcuts';
import './CaptureActionShortcutsRows.css';

interface CaptureActionShortcutsRowsProps {
  values: CaptureActionShortcutValues;
  onChange: (key: CaptureActionShortcutKey, value: string) => void;
  onResetDefaults: () => void;
  idPrefix: string;
  /** 可选过滤列表（供快捷键总览页搜索框实时过滤） */
  specs?: readonly CaptureActionShortcutSpec[];
  /** 是否在顶部显示作用域说明条与「恢复默认」按钮（默认 true） */
  showScopeBanner?: boolean;
}

export const CaptureActionShortcutsRows: FC<CaptureActionShortcutsRowsProps> = ({
  values,
  onChange,
  onResetDefaults,
  idPrefix,
  specs = CAPTURE_ACTION_SHORTCUT_SPECS,
  showScopeBanner = true,
}) => {
  const { t } = useTranslation();
  const conflicts = useMemo(() => detectCaptureContextConflicts(values), [values]);
  const isDefault = useMemo(() => isCaptureShortcutsDefault(values), [values]);

  return (
    <div className="capture-ctx-shortcuts">
      {showScopeBanner && (
        <div className="capture-ctx-shortcuts__banner">
          <div className="capture-ctx-shortcuts__banner-info">
            <span className="capture-ctx-shortcuts__scope-pill">
              <Layers size={12} aria-hidden="true" />
              <span>{t('capture.contextScopeBadge', 'In-Capture Only')}</span>
            </span>
            <span className="capture-ctx-shortcuts__banner-desc">
              {t(
                'capture.contextScopeHint',
                'Only active while a capture selection is open. Does not occupy system global hotkeys or conflict with other apps.',
              )}
            </span>
          </div>
          <Button
            variant="ghost"
            className="capture-ctx-shortcuts__reset-btn"
            disabled={isDefault}
            onClick={onResetDefaults}
          >
            <RotateCcw size={13} aria-hidden="true" />
            <span>{t('capture.resetActionShortcuts', 'Reset Defaults')}</span>
          </Button>
        </div>
      )}

      <div className="capture-ctx-shortcuts__list">
        {specs.map((spec) => {
          const val = values[spec.key];
          const conflict = conflicts[spec.key];
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const label = String(t(spec.labelKey as any, { defaultValue: spec.defaultLabel }));
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const desc = String(t(spec.descKey as any, { defaultValue: spec.defaultDesc }));

          const conflictText =
            conflict?.kind === 'duplicate'
              ? t('capture.actionShortcutConflictDuplicate', 'Duplicates: {{targets}}', {
                  targets: conflict.conflictWithKeys
                    .map((peerKey) => {
                      const peerSpec = CAPTURE_ACTION_SHORTCUT_SPECS.find((s) => s.key === peerKey);
                      return peerSpec
                        // eslint-disable-next-line @typescript-eslint/no-explicit-any
                        ? String(t(peerSpec.labelKey as any, { defaultValue: peerSpec.defaultLabel }))
                        : peerKey;
                    })
                    .join(', '),
                })
              : conflict?.kind === 'reserved'
                ? t(
                    'capture.actionShortcutConflictReserved',
                    'Overlaps with a built-in capture key (Ctrl+C / Ctrl+S / Ctrl+Z / Enter)',
                  )
                : '';

          return (
            <div
              key={spec.key}
              className={`capture-ctx-shortcuts__item ${conflict ? 'has-conflict' : ''}`}
            >
              <div className="capture-ctx-shortcuts__meta">
                <div className="capture-ctx-shortcuts__title-row">
                  <span className="capture-ctx-shortcuts__name">{label}</span>
                  {conflict ? (
                    <span className="capture-ctx-shortcuts__badge is-warning" title={conflictText}>
                      <AlertTriangle size={11} aria-hidden="true" />
                      <span>
                        {conflict.kind === 'duplicate'
                          ? t('capture.actionShortcutBadgeConflict', 'Context Conflict')
                          : t('capture.actionShortcutBadgeOverlap', 'Overrides Built-in')}
                      </span>
                    </span>
                  ) : val ? (
                    <span className="capture-ctx-shortcuts__badge is-scoped">
                      <Layers size={11} aria-hidden="true" />
                      <span>{t('capture.contextScopeBadge', 'In-Capture Only')}</span>
                    </span>
                  ) : (
                    <span className="capture-ctx-shortcuts__badge is-unbound">
                      <MinusCircle size={11} aria-hidden="true" />
                      <span>{t('general.shortcutDisabled', 'Unbound')}</span>
                    </span>
                  )}
                </div>
                <p className="capture-ctx-shortcuts__desc">{conflict ? conflictText : desc}</p>
              </div>
              <div className="capture-ctx-shortcuts__control">
                <HotkeyRecorder
                  id={`${idPrefix}-${spec.key}`}
                  value={val}
                  ariaLabel={label}
                  allowSingleKey
                  allowMouseMiddle
                  allowDoubleTapModifier={false}
                  nativeCapture={false}
                  placeholder={t('capture.actionShortcutUnboundPlaceholder', 'Unbound (click to set)')}
                  onChange={(next) => onChange(spec.key, next)}
                />
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
