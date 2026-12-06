/* ─────────────────────────────────────────────────────────────────────────────
 * BuiltinCommandPicker — 全端通用分组可搜索内置命令选择器
 *
 * 架构特性:
 *   - 100% 由 ui/src/config/builtinCommands.ts 单一事实源驱动；
 *   - 自动收编未来新增内置命令，永不漏显；
 *   - 内置分组胶囊 + 双语关键词实时模糊搜索 + 完整键盘导航 + Portal 防裁切浮层；
 *   - 支持 extraOptions 置顶扩展项（供屏幕触发角等场景无缝复用）。
 * ───────────────────────────────────────────────────────────────────────────── */

import {
  useState,
  useMemo,
  useRef,
  useEffect,
  useCallback,
  type FC,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  ChevronDown,
  Search,
  X,
  Check,
  AppWindow,
  LayoutGrid,
  Sparkles,
  Volume2,
  Monitor,
} from 'lucide-react';
import {
  BUILTIN_COMMAND_KEYS,
  BUILTIN_COMMAND_SEARCH_KEYWORDS,
  buildBuiltinCommandGroups,
  getBuiltinCommandCategory,
  parseBuiltinCommandIndex,
  type BuiltinCommandCategory,
} from '../../config/builtinCommands';
import './BuiltinCommandPicker.css';

export interface BuiltinCommandExtraOption {
  readonly value: string;
  readonly label: string;
  readonly keywords?: string;
}

export interface BuiltinCommandPickerProps {
  readonly id?: string;
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly disabled?: boolean;
  readonly placeholder?: string;
  /** 置顶扩展选项（如触发角中的「无动作」「自定义快捷键」） */
  readonly extraOptions?: readonly BuiltinCommandExtraOption[];
  /** 需要强制保留显示的历史旧下标（如老配置回显下标 6） */
  readonly includeLegacyIndices?: ReadonlySet<number>;
  readonly excludedIndices?: ReadonlySet<number>;
  readonly placement?: 'auto' | 'top' | 'bottom';
  readonly maxListHeight?: number;
}

interface FlatOptionItem {
  readonly value: string;
  readonly label: string;
  readonly groupKey: string;
}

function renderCategoryIcon(category: BuiltinCommandCategory, size = 14) {
  switch (category) {
    case 'window':
      return <AppWindow size={size} strokeWidth={2} aria-hidden="true" />;
    case 'windowKit':
      return <LayoutGrid size={size} strokeWidth={2} aria-hidden="true" />;
    case 'tools':
      return <Sparkles size={size} strokeWidth={2} aria-hidden="true" />;
    case 'media':
      return <Volume2 size={size} strokeWidth={2} aria-hidden="true" />;
    case 'system':
    default:
      return <Monitor size={size} strokeWidth={2} aria-hidden="true" />;
  }
}

export const BuiltinCommandPicker: FC<BuiltinCommandPickerProps> = ({
  id,
  value,
  onChange,
  disabled = false,
  placeholder,
  extraOptions,
  includeLegacyIndices,
  excludedIndices,
  placement = 'auto',
  maxListHeight = 290,
}) => {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [activeCategory, setActiveCategory] = useState<'all' | BuiltinCommandCategory>('all');
  const [highlightedIndex, setHighlightedIndex] = useState(0);
  const [popoverStyle, setPopoverStyle] = useState<CSSProperties>({});

  const wrapperRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

  const allGroups = useMemo(
    () => buildBuiltinCommandGroups({ excludedIndices, includeLegacyIndices }),
    [excludedIndices, includeLegacyIndices],
  );

  const normalizedQuery = query.trim().toLowerCase();

  const filteredExtraOptions = useMemo(() => {
    if (!extraOptions || extraOptions.length === 0) return [];
    if (activeCategory !== 'all' && !normalizedQuery) return [];
    if (!normalizedQuery) return extraOptions;
    return extraOptions.filter((opt) => {
      const hay = `${opt.label} ${opt.keywords ?? ''} ${opt.value}`.toLowerCase();
      return hay.includes(normalizedQuery);
    });
  }, [activeCategory, extraOptions, normalizedQuery]);

  const filteredGroups = useMemo(() => {
    const enT = typeof i18n?.getFixedT === 'function' ? i18n.getFixedT('en') : null;
    return allGroups
      .filter((grp) => normalizedQuery !== '' || activeCategory === 'all' || grp.category === activeCategory)
      .map((grp) => {
        const groupLabel = String(
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          t(grp.labelKey as any, { defaultValue: grp.fallbackLabel }),
        );
        const items = grp.indices
          .map((idx) => {
            const key = BUILTIN_COMMAND_KEYS[idx];
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
            const label = key ? String(t(key as any, { defaultValue: key })) : `#${idx}`;
            // eslint-disable-next-line @typescript-eslint/no-explicit-any
            const enLabel = key && enT ? String(enT(key as any, { defaultValue: '' })) : '';
            const kw = BUILTIN_COMMAND_SEARCH_KEYWORDS[idx] ?? '';
            return { idx, value: String(idx), label, searchText: `${label} ${enLabel} ${kw} ${groupLabel} ${idx}`.toLowerCase() };
          })
          .filter((item) => !normalizedQuery || item.searchText.includes(normalizedQuery));
        return {
          ...grp,
          groupLabel,
          items,
        };
      })
      .filter((grp) => grp.items.length > 0);
  }, [activeCategory, allGroups, i18n, normalizedQuery, t]);

  const { flatItems, flatIndexByValue } = useMemo(() => {
    const list: FlatOptionItem[] = [];
    const indexMap = new Map<string, number>();
    for (const opt of filteredExtraOptions) {
      indexMap.set(opt.value, list.length);
      list.push({ value: opt.value, label: opt.label, groupKey: '__extra__' });
    }
    for (const grp of filteredGroups) {
      for (const item of grp.items) {
        indexMap.set(item.value, list.length);
        list.push({ value: item.value, label: item.label, groupKey: grp.category });
      }
    }
    return { flatItems: list, flatIndexByValue: indexMap };
  }, [filteredExtraOptions, filteredGroups]);

  const safeHighlightedIndex =
    flatItems.length === 0
      ? 0
      : Math.min(Math.max(0, highlightedIndex), flatItems.length - 1);

  const selectedLabel = useMemo(() => {
    if (extraOptions) {
      const matchedExtra = extraOptions.find((opt) => opt.value === value);
      if (matchedExtra) return matchedExtra.label;
    }
    const idx = parseBuiltinCommandIndex(value);
    if (idx !== null) {
      const key = BUILTIN_COMMAND_KEYS[idx];
      if (key) {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        return String(t(key as any, { defaultValue: key }));
      }
    }
    return placeholder ?? t('builtinCommandPicker.placeholder', 'Select a built-in command');
  }, [extraOptions, placeholder, t, value]);

  const selectedCategory = useMemo(() => getBuiltinCommandCategory(value), [value]);

  const updatePopoverPosition = useCallback(() => {
    const trigger = triggerRef.current;
    if (!trigger) return;
    const rect = trigger.getBoundingClientRect();
    const margin = 10;
    const estimatedHeight = Math.min(430, maxListHeight + 128);
    const spaceBelow = window.innerHeight - rect.bottom - margin;
    const spaceAbove = rect.top - margin;

    const openTop =
      placement === 'top' ||
      (placement === 'auto' && spaceBelow < Math.min(260, estimatedHeight) && spaceAbove > spaceBelow);

    const targetWidth = Math.max(rect.width, 320);
    const clampedWidth = Math.min(targetWidth, window.innerWidth - margin * 2);
    let left = rect.left;
    if (left + clampedWidth > window.innerWidth - margin) {
      left = Math.max(margin, window.innerWidth - margin - clampedWidth);
    }

    const availHeight = Math.max(200, (openTop ? spaceAbove : spaceBelow) - 6);
    const style: CSSProperties = {
      left: `${Math.round(left)}px`,
      width: `${Math.round(clampedWidth)}px`,
      maxHeight: `${Math.round(Math.min(460, availHeight))}px`,
    };
    if (openTop) {
      style.bottom = `${Math.round(window.innerHeight - rect.top + 6)}px`;
    } else {
      style.top = `${Math.round(rect.bottom + 6)}px`;
    }
    setPopoverStyle(style);
  }, [maxListHeight, placement]);

  useEffect(() => {
    if (!open) return;
    updatePopoverPosition();
    const timer = window.setTimeout(() => {
      searchInputRef.current?.focus();
    }, 10);

    const handleReposition = (ev?: Event) => {
      if (ev && ev.type === 'scroll' && popoverRef.current && ev.target instanceof Node) {
        if (popoverRef.current.contains(ev.target)) {
          return;
        }
      }
      updatePopoverPosition();
    };
    const handleOutsideClick = (ev: MouseEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        !wrapperRef.current?.contains(target) &&
        !popoverRef.current?.contains(target)
      ) {
        setOpen(false);
      }
    };
    // 捕获阶段优先拦截 Escape：确保在 Modal 内展开选择器时按 Esc 仅收起弹层而非关闭整个模态框
    const handleCaptureEscape = (ev: KeyboardEvent) => {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        ev.stopPropagation();
        ev.stopImmediatePropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };

    window.addEventListener('resize', handleReposition);
    window.addEventListener('scroll', handleReposition, true);
    window.addEventListener('keydown', handleCaptureEscape, true);
    document.addEventListener('mousedown', handleOutsideClick);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener('resize', handleReposition);
      window.removeEventListener('scroll', handleReposition, true);
      window.removeEventListener('keydown', handleCaptureEscape, true);
      document.removeEventListener('mousedown', handleOutsideClick);
    };
  }, [open, updatePopoverPosition]);

  const handleToggle = () => {
    if (disabled) return;
    setOpen((prev) => {
      if (!prev) {
        setQuery('');
        setActiveCategory('all');
        const selIdx = flatIndexByValue.get(value) ?? 0;
        setHighlightedIndex(selIdx);
      }
      return !prev;
    });
  };

  const handleSelectValue = useCallback(
    (nextVal: string) => {
      onChange(nextVal);
      setOpen(false);
      setQuery('');
      triggerRef.current?.focus();
    },
    [onChange],
  );

  const handleKeyDown = (e: ReactKeyboardEvent) => {
    if (!open) {
      if (e.key === 'ArrowDown' || e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        handleToggle();
      }
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
      triggerRef.current?.focus();
      return;
    }
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (flatItems.length > 0) {
        setHighlightedIndex((prev) => (prev + 1) % flatItems.length);
      }
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (flatItems.length > 0) {
        setHighlightedIndex((prev) => (prev - 1 + flatItems.length) % flatItems.length);
      }
      return;
    }
    if (e.key === 'Enter') {
      e.preventDefault();
      const target = flatItems[safeHighlightedIndex];
      if (target) {
        handleSelectValue(target.value);
      }
    }
  };

  return (
    <div
      ref={wrapperRef}
      className={`builtin-cmd-picker ${open ? 'builtin-cmd-picker--open' : ''}`}
    >
      <button
        ref={triggerRef}
        id={id}
        type="button"
        role="combobox"
        aria-expanded={open}
        aria-haspopup="listbox"
        disabled={disabled}
        className="builtin-cmd-picker__trigger"
        onClick={handleToggle}
        onKeyDown={handleKeyDown}
        title={selectedLabel}
      >
        <span className="builtin-cmd-picker__trigger-main">
          {selectedCategory && (
            <span className="builtin-cmd-picker__trigger-cat-icon">
              {renderCategoryIcon(selectedCategory, 14)}
            </span>
          )}
          <span className="builtin-cmd-picker__trigger-label">{selectedLabel}</span>
        </span>
        <ChevronDown
          size={15}
          strokeWidth={2.2}
          className="builtin-cmd-picker__trigger-chevron"
          aria-hidden="true"
        />
      </button>

      {open &&
        createPortal(
          <div
            ref={popoverRef}
            className="builtin-cmd-picker__popover"
            style={popoverStyle}
            onKeyDown={handleKeyDown}
          >
            <div className="builtin-cmd-picker__search-bar">
              <Search size={14} strokeWidth={2.2} className="builtin-cmd-picker__search-icon" aria-hidden="true" />
              <input
                ref={searchInputRef}
                type="text"
                className="builtin-cmd-picker__search-input"
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  setHighlightedIndex(0);
                }}
                placeholder={t('builtinCommandPicker.searchPlaceholder', 'Search commands (e.g. tray, screenshot, top)...')}
                aria-label={t('builtinCommandPicker.searchPlaceholder', 'Search commands')}
              />
              {query && (
                <button
                  type="button"
                  className="builtin-cmd-picker__search-clear"
                  onClick={() => {
                    setQuery('');
                    searchInputRef.current?.focus();
                  }}
                  aria-label={t('common.clear', 'Clear')}
                >
                  <X size={13} strokeWidth={2.4} aria-hidden="true" />
                </button>
              )}
            </div>

            {!normalizedQuery && (
              <div className="builtin-cmd-picker__tabs" role="tablist">
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeCategory === 'all'}
                  className={`builtin-cmd-picker__tab ${activeCategory === 'all' ? 'is-active' : ''}`}
                  onClick={() => {
                    setActiveCategory('all');
                    setHighlightedIndex(0);
                  }}
                >
                  {t('builtinCommandPicker.categoryAll', 'All')}
                </button>
                {allGroups.map((grp) => (
                  <button
                    key={grp.category}
                    type="button"
                    role="tab"
                    aria-selected={activeCategory === grp.category}
                    className={`builtin-cmd-picker__tab ${activeCategory === grp.category ? 'is-active' : ''}`}
                    onClick={() => {
                      setActiveCategory(grp.category);
                      setHighlightedIndex(0);
                    }}
                  >
                    {renderCategoryIcon(grp.category, 12)}
                    <span>
                      {String(
                        // eslint-disable-next-line @typescript-eslint/no-explicit-any
                        t(grp.labelKey as any, { defaultValue: grp.fallbackLabel }),
                      )}
                    </span>
                  </button>
                ))}
              </div>
            )}

            <div
              className="builtin-cmd-picker__list"
              role="listbox"
              style={{ maxHeight: `${maxListHeight}px` }}
            >
              {filteredExtraOptions.length > 0 && (
                <>
                  <div className="builtin-cmd-picker__group">
                    {filteredExtraOptions.map((opt) => {
                      const itemIdx = flatIndexByValue.get(opt.value) ?? 0;
                      const isSelected = opt.value === value;
                      const isHighlighted = itemIdx === safeHighlightedIndex;
                      return (
                        <button
                          key={opt.value}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={`builtin-cmd-picker__option ${isSelected ? 'is-selected' : ''} ${isHighlighted ? 'is-highlighted' : ''}`}
                          onMouseEnter={() => setHighlightedIndex(itemIdx)}
                          onClick={() => handleSelectValue(opt.value)}
                        >
                          <span className="builtin-cmd-picker__option-label">{opt.label}</span>
                          {isSelected && (
                            <Check size={14} strokeWidth={2.5} className="builtin-cmd-picker__option-check" aria-hidden="true" />
                          )}
                        </button>
                      );
                    })}
                  </div>
                  {filteredGroups.length > 0 && <div className="builtin-cmd-picker__divider" />}
                </>
              )}

              {filteredGroups.map((grp) => (
                <div key={grp.category} className="builtin-cmd-picker__group">
                  <div className="builtin-cmd-picker__group-header">
                    <span className="builtin-cmd-picker__group-title">
                      {renderCategoryIcon(grp.category, 13)}
                      <span>{grp.groupLabel}</span>
                    </span>
                    <span className="builtin-cmd-picker__group-count">{grp.items.length}</span>
                  </div>
                  {grp.items.map((item) => {
                    const itemIdx = flatIndexByValue.get(item.value) ?? 0;
                    const isSelected = item.value === value;
                    const isHighlighted = itemIdx === safeHighlightedIndex;
                    return (
                      <button
                        key={item.value}
                        type="button"
                        role="option"
                        aria-selected={isSelected}
                        className={`builtin-cmd-picker__option ${isSelected ? 'is-selected' : ''} ${isHighlighted ? 'is-highlighted' : ''}`}
                        onMouseEnter={() => setHighlightedIndex(itemIdx)}
                        onClick={() => handleSelectValue(item.value)}
                      >
                        <span className="builtin-cmd-picker__option-label">{item.label}</span>
                        {isSelected && (
                          <Check size={14} strokeWidth={2.5} className="builtin-cmd-picker__option-check" aria-hidden="true" />
                        )}
                      </button>
                    );
                  })}
                </div>
              ))}

              {flatItems.length === 0 && (
                <div className="builtin-cmd-picker__empty">
                  {t('builtinCommandPicker.empty', 'No matching built-in commands')}
                </div>
              )}
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
};
