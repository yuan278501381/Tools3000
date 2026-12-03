import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Calculator, Check, Copy } from 'lucide-react';
import type { CalculatorResult } from './calculatorEngine';

export interface SearchCalculatorBannerProps {
  result: CalculatorResult;
  /** 当下方无文件命中或用户显式 "=" 前缀时高亮为主操作（回车直接复制） */
  isPrimaryAction: boolean;
  onCopyResult: (value: string, equation?: boolean) => void;
}

export const SearchCalculatorBanner: React.FC<SearchCalculatorBannerProps> = ({
  result,
  isPrimaryAction,
  onCopyResult,
}) => {
  const { t } = useTranslation();
  const resultKey = `${result.expression}|${result.copyValue}`;
  const [copiedState, setCopiedState] = useState<{ key: string; target: string } | null>(null);
  const copiedTarget = copiedState?.key === resultKey ? copiedState.target : null;

  useEffect(() => {
    if (!copiedState) return undefined;
    const timer = window.setTimeout(() => setCopiedState(null), 1400);
    return () => window.clearTimeout(timer);
  }, [copiedState]);

  const triggerCopy = (targetId: string, value: string, equation = false) => {
    setCopiedState({ key: resultKey, target: targetId });
    onCopyResult(value, equation);
  };

  return (
    <div
      className={`search-calc-banner ${isPrimaryAction ? 'search-calc-banner--primary' : ''}`}
      role="region"
      aria-label={t('search.calculatorRegionAria', 'Instant calculator result')}
    >
      <div
        className="search-calc-main"
        role="button"
        tabIndex={0}
        onClick={() => triggerCopy('main', result.copyValue, false)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            triggerCopy('main', e.shiftKey ? result.equationText : result.copyValue, e.shiftKey);
          }
        }}
        title={t('search.calculatorCopyResultTip', 'Click to copy result (Shift+Click to copy equation)')}
      >
        <div className="search-calc-left">
          <span className="search-calc-icon-wrap" aria-hidden="true">
            <Calculator size={16} />
          </span>
          <div className="search-calc-meta">
            <span className="search-calc-expr">{result.expression}</span>
            <span className="search-calc-badge">
              {result.kind === 'radix'
                ? t('search.calculatorBadgeRadix', 'Base Conversion')
                : result.kind === 'unit'
                ? t('search.calculatorBadgeUnit', 'Unit Conversion')
                : t('search.calculatorBadgeMath', 'Calculator')}
            </span>
          </div>
        </div>
        <div className="search-calc-right">
          <span className="search-calc-value" data-testid="search-calc-value">
            = {result.displayValue}
          </span>
          <span className="search-calc-copy-chip">
            {copiedTarget === 'main' ? (
              <>
                <Check size={13} aria-hidden="true" />
                <span>{t('search.calculatorCopied', 'Copied')}</span>
              </>
            ) : (
              <>
                <Copy size={13} aria-hidden="true" />
                <span>
                  {isPrimaryAction
                    ? t('search.calculatorEnterCopy', 'Enter to Copy')
                    : t('search.calculatorClickCopy', 'Click to Copy')}
                </span>
              </>
            )}
          </span>
        </div>
      </div>

      {result.bases && (
        <div className="search-calc-bases">
          {([
            ['DEC', result.bases.dec],
            ['HEX', result.bases.hex],
            ['BIN', result.bases.bin],
          ] as const).map(([label, val]) => (
            <button
              key={label}
              type="button"
              className={`search-calc-base-pill ${copiedTarget === label ? 'search-calc-base-pill--copied' : ''}`}
              onClick={() => triggerCopy(label, val, false)}
              title={t('search.calculatorCopyBaseTip', 'Copy {{label}} value: {{val}}', { label, val })}
            >
              <span className="search-calc-base-label">{label}</span>
              <code className="search-calc-base-val">{val}</code>
            </button>
          ))}
        </div>
      )}
    </div>
  );
};
