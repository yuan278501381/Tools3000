/* ─────────────────────────────────────────────────────────────────────────────
 * SearchPinnedBar.tsx — 文件搜索首页「固定常用搜索」卡片区与编辑弹窗 (#105)
 *
 * 特性:
 *   1. 空搜索框首页常驻展示（无论有无搜索历史），一键还原关键词/目录/分类/模式并瞬发检索；
 *   2. 支持卡片直接拖拽重排 + 键盘无障碍上移/下移按钮；
 *   3. 轻量编辑弹窗严格遵循 mouseDownOnBackdropRef 三态双点防误关标准 (#101)。
 * ───────────────────────────────────────────────────────────────────────────── */

import React, { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ArrowDown,
  ArrowUp,
  Bookmark,
  FileText,
  FolderOpen,
  GripVertical,
  Pencil,
  Plus,
  Search,
  Tag,
  Trash2,
  X,
} from 'lucide-react';
import { bridgeRequest } from '../hooks/useBridge';
import { PINNED_SEARCHES_MAX_ITEMS } from './pinnedSearchUtils';
import type { CategoryFilter, PinnedSearchItem } from './searchTypes';
import { extractFolderScopeLabel } from './searchUtils';

export interface SearchPinnedBarProps {
  visible: boolean;
  items: readonly PinnedSearchItem[];
  categories: readonly CategoryFilter[];
  onApply: (item: PinnedSearchItem) => void;
  onAddNew: () => void;
  onEdit: (item: PinnedSearchItem) => void;
  onRemove: (id: string) => void;
  onReorder: (fromIndex: number, toIndex: number) => void;
}

export const SearchPinnedBar: React.FC<SearchPinnedBarProps> = ({
  visible,
  items,
  categories,
  onApply,
  onAddNew,
  onEdit,
  onRemove,
  onReorder,
}) => {
  const { t } = useTranslation();
  const [draggingIdx, setDraggingIdx] = useState<number | null>(null);
  const [dropTargetIdx, setDropTargetIdx] = useState<number | null>(null);

  if (!visible) {
    return null;
  }

  const resolveCategoryLabel = (catId?: string): string | null => {
    if (!catId || catId === 'all') return null;
    const found = categories.find((c) => c.id === catId);
    return found ? found.label : catId;
  };

  const reachedMax = items.length >= PINNED_SEARCHES_MAX_ITEMS;

  return (
    <section
      className="search-pinned-container"
      aria-label={t('search.pinnedSearchesTitle', 'Pinned Searches')}
    >
      <div className="search-pinned-header">
        <div className="search-pinned-title">
          <Bookmark size={13} className="search-pinned-title-icon" aria-hidden="true" />
          <span>{t('search.pinnedSearchesTitle', 'Pinned Searches')}</span>
          {items.length > 0 && (
            <span className="search-pinned-count">{items.length}</span>
          )}
        </div>
        <button
          type="button"
          className="search-pinned-add-btn"
          onClick={onAddNew}
          disabled={reachedMax}
          title={
            reachedMax
              ? t('search.pinnedLimitReached', 'Up to {{max}} pinned searches supported', {
                  max: PINNED_SEARCHES_MAX_ITEMS,
                })
              : t('search.pinnedAddNewTip', 'Pin a frequently used search query, folder scope, or filter')
          }
        >
          <Plus size={12} aria-hidden="true" />
          <span>{t('search.pinnedAddNew', 'Pin Search')}</span>
        </button>
      </div>

      {items.length === 0 ? (
        <div className="search-pinned-empty">
          <span className="search-pinned-empty-text">
            {t(
              'search.pinnedEmptyHint',
              'Pin frequent queries, syntax filters, or folders here for one-click launch.',
            )}
          </span>
        </div>
      ) : (
        <div className="search-pinned-grid" role="list">
          {items.map((item, idx) => {
            const catLabel = resolveCategoryLabel(item.category);
            const folderLabel = item.folderScope ? extractFolderScopeLabel(item.folderScope) || item.folderScope : '';
            const isContent = item.searchMode === 'content' || item.category === 'content';
            const isDragging = draggingIdx === idx;
            const isDropTarget = dropTargetIdx === idx && draggingIdx !== null && draggingIdx !== idx;

            return (
              <div
                key={item.id}
                role="listitem"
                draggable
                onDragStart={(e) => {
                  setDraggingIdx(idx);
                  e.dataTransfer.effectAllowed = 'move';
                  try {
                    e.dataTransfer.setData('text/plain', item.id);
                  } catch {
                    // jsdom or restricted drag environment
                  }
                }}
                onDragOver={(e) => {
                  if (draggingIdx === null) return;
                  e.preventDefault();
                  e.dataTransfer.dropEffect = 'move';
                  if (dropTargetIdx !== idx) {
                    setDropTargetIdx(idx);
                  }
                }}
                onDragLeave={() => {
                  if (dropTargetIdx === idx) {
                    setDropTargetIdx(null);
                  }
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (draggingIdx !== null && draggingIdx !== idx) {
                    onReorder(draggingIdx, idx);
                  }
                  setDraggingIdx(null);
                  setDropTargetIdx(null);
                }}
                onDragEnd={() => {
                  setDraggingIdx(null);
                  setDropTargetIdx(null);
                }}
                className={`search-pinned-card ${isDragging ? 'search-pinned-card--dragging' : ''} ${isDropTarget ? 'search-pinned-card--drop-target' : ''}`}
              >
                <span
                  className="search-pinned-card-grip"
                  title={t('search.pinnedDragHint', 'Drag to reorder')}
                  aria-hidden="true"
                >
                  <GripVertical size={13} />
                </span>

                <button
                  type="button"
                  className="search-pinned-card-main"
                  onClick={() => onApply(item)}
                  title={
                    item.folderScope
                      ? `${item.name} — ${item.query || '*'} (${item.folderScope})`
                      : `${item.name}${item.query ? ` — ${item.query}` : ''}`
                  }
                >
                  <div className="search-pinned-card-top">
                    <span className="search-pinned-card-name">{item.name}</span>
                  </div>
                  <div className="search-pinned-card-meta">
                    {item.query && (
                      <code className="search-pinned-card-query">{item.query}</code>
                    )}
                    {folderLabel && (
                      <span className="search-pinned-card-badge search-pinned-card-badge--folder" title={item.folderScope}>
                        <FolderOpen size={11} aria-hidden="true" />
                        <span>{folderLabel}</span>
                      </span>
                    )}
                    {catLabel && item.category !== 'content' && (
                      <span className="search-pinned-card-badge">
                        <Tag size={11} aria-hidden="true" />
                        <span>{catLabel}</span>
                      </span>
                    )}
                    {isContent && (
                      <span className="search-pinned-card-badge search-pinned-card-badge--content">
                        <FileText size={11} aria-hidden="true" />
                        <span>{t('search.pinnedModeContent', 'Full-Text')}</span>
                      </span>
                    )}
                  </div>
                </button>

                <div className="search-pinned-card-actions">
                  <button
                    type="button"
                    className="search-pinned-icon-btn"
                    disabled={idx === 0}
                    onClick={(e) => {
                      e.stopPropagation();
                      onReorder(idx, idx - 1);
                    }}
                    title={t('search.pinnedMoveUp', 'Move up')}
                    aria-label={t('search.pinnedMoveUp', 'Move up')}
                  >
                    <ArrowUp size={12} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="search-pinned-icon-btn"
                    disabled={idx === items.length - 1}
                    onClick={(e) => {
                      e.stopPropagation();
                      onReorder(idx, idx + 1);
                    }}
                    title={t('search.pinnedMoveDown', 'Move down')}
                    aria-label={t('search.pinnedMoveDown', 'Move down')}
                  >
                    <ArrowDown size={12} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="search-pinned-icon-btn"
                    onClick={(e) => {
                      e.stopPropagation();
                      onEdit(item);
                    }}
                    title={t('search.pinnedEdit', 'Edit pinned search')}
                    aria-label={t('search.pinnedEdit', 'Edit pinned search')}
                  >
                    <Pencil size={12} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="search-pinned-icon-btn search-pinned-icon-btn--danger"
                    onClick={(e) => {
                      e.stopPropagation();
                      onRemove(item.id);
                    }}
                    title={t('search.pinnedUnpin', 'Unpin')}
                    aria-label={t('search.pinnedUnpin', 'Unpin')}
                  >
                    <Trash2 size={12} aria-hidden="true" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
};

export interface PinnedSearchDraft {
  id?: string;
  name: string;
  query: string;
  folderScope?: string;
  category?: string;
  searchMode?: 'name' | 'content';
}

export interface SearchPinnedEditorModalProps {
  open: boolean;
  initialDraft: PinnedSearchDraft | null;
  categories: readonly CategoryFilter[];
  onClose: () => void;
  onSave: (draft: PinnedSearchDraft) => void;
}

export const SearchPinnedEditorModal: React.FC<SearchPinnedEditorModalProps> = ({
  open,
  initialDraft,
  categories,
  onClose,
  onSave,
}) => {
  if (!open) {
    return null;
  }
  const sessionKey = `${initialDraft?.id ?? 'new'}::${initialDraft?.name ?? ''}::${initialDraft?.query ?? ''}::${initialDraft?.folderScope ?? ''}::${initialDraft?.category ?? ''}::${initialDraft?.searchMode ?? ''}`;
  return (
    <SearchPinnedEditorDialog
      key={sessionKey}
      initialDraft={initialDraft}
      categories={categories}
      onClose={onClose}
      onSave={onSave}
    />
  );
};

interface SearchPinnedEditorDialogProps {
  initialDraft: PinnedSearchDraft | null;
  categories: readonly CategoryFilter[];
  onClose: () => void;
  onSave: (draft: PinnedSearchDraft) => void;
}

const SearchPinnedEditorDialog: React.FC<SearchPinnedEditorDialogProps> = ({
  initialDraft,
  categories,
  onClose,
  onSave,
}) => {
  const { t } = useTranslation();
  const [name, setName] = useState(() => initialDraft?.name ?? '');
  const [query, setQuery] = useState(() => initialDraft?.query ?? '');
  const [folderScope, setFolderScope] = useState(() => initialDraft?.folderScope ?? '');
  const [category, setCategory] = useState(() => initialDraft?.category || 'all');
  const [searchMode, setSearchMode] = useState<'name' | 'content'>(() =>
    initialDraft?.searchMode === 'content' || initialDraft?.category === 'content'
      ? 'content'
      : 'name',
  );
  const [browsing, setBrowsing] = useState(false);

  const nameInputRef = useRef<HTMLInputElement | null>(null);
  const mouseDownOnBackdropRef = useRef<boolean | null>(null);
  const onCloseRef = useRef(onClose);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    mouseDownOnBackdropRef.current = null;
    const timer = window.setTimeout(() => {
      nameInputRef.current?.focus();
      nameInputRef.current?.select();
    }, 20);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229 || e.key === 'Process') return;
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        onCloseRef.current();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, []);

  const isEditing = Boolean(initialDraft?.id);
  const cleanName = name.trim();
  const cleanQuery = query.trim();
  const cleanFolder = folderScope.trim();
  const effectiveCategory = category && category !== 'all' ? category : undefined;
  const canSave = Boolean(cleanName && (cleanQuery || cleanFolder || effectiveCategory));

  const handleBrowseFolder = async () => {
    if (browsing) return;
    setBrowsing(true);
    try {
      const res = await bridgeRequest<{ accepted?: boolean; path?: string; projectPath?: string }>(
        'search.browseFolder',
        undefined,
        { silent: true },
      );
      const chosen = (typeof res?.path === 'string' && res.path.trim())
        ? res.path.trim()
        : (typeof res?.projectPath === 'string' ? res.projectPath.trim() : '');
      if (res?.accepted && chosen) {
        setFolderScope(chosen);
      }
    } catch {
      // 静默忽略用户取消或受限环境异常
    } finally {
      setBrowsing(false);
    }
  };

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSave) return;
    onSave({
      ...(initialDraft?.id ? { id: initialDraft.id } : {}),
      name: cleanName,
      query: cleanQuery,
      ...(cleanFolder ? { folderScope: cleanFolder } : {}),
      ...(effectiveCategory ? { category: effectiveCategory } : {}),
      searchMode: effectiveCategory === 'content' ? 'content' : searchMode,
    });
  };

  return (
    <div
      className="search-modal-overlay"
      onMouseDown={(e) => {
        mouseDownOnBackdropRef.current = e.target === e.currentTarget;
      }}
      onClick={(e) => {
        const shouldClose =
          e.target === e.currentTarget && mouseDownOnBackdropRef.current !== false;
        mouseDownOnBackdropRef.current = null;
        if (shouldClose) {
          onClose();
        }
      }}
    >
      <form
        className="search-pinned-modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="search-pinned-modal-title"
        onClick={(e) => e.stopPropagation()}
        onSubmit={handleSubmit}
      >
        <div className="search-rename-header">
          <div className="search-rename-title" id="search-pinned-modal-title">
            <Bookmark size={15} className="search-rename-icon" aria-hidden="true" />
            <span>
              {isEditing
                ? t('search.pinnedModalEditTitle', 'Edit Pinned Search')
                : t('search.pinnedModalCreateTitle', 'Pin Frequent Search')}
            </span>
          </div>
          <button
            type="button"
            className="search-rename-close"
            onClick={onClose}
            aria-label={t('common.close', 'Close')}
          >
            <X size={14} aria-hidden="true" />
          </button>
        </div>

        <div className="search-pinned-modal-body">
          <label className="search-pinned-field">
            <span className="search-pinned-field-label">
              {t('search.pinnedNameLabel', 'Display Name')}
            </span>
            <input
              ref={nameInputRef}
              type="text"
              className="search-pinned-input"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={t('search.pinnedNamePlaceholder', 'e.g. Monthly Reports, Project Docs...')}
              maxLength={64}
              spellCheck={false}
            />
          </label>

          <label className="search-pinned-field">
            <span className="search-pinned-field-label">
              {t('search.pinnedQueryLabel', 'Keywords or Search Syntax')}
            </span>
            <input
              type="text"
              className="search-pinned-input search-pinned-input--mono"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t('search.pinnedQueryPlaceholder', 'e.g. ext:pdf report, dm:thisweek, set:wifi')}
              maxLength={512}
              spellCheck={false}
            />
          </label>

          <div className="search-pinned-field">
            <label className="search-pinned-field-label" htmlFor="search-pinned-folder-input">
              {t('search.pinnedFolderLabel', 'Folder Scope (Optional)')}
            </label>
            <div className="search-pinned-folder-row">
              <input
                id="search-pinned-folder-input"
                type="text"
                className="search-pinned-input search-pinned-input--mono"
                value={folderScope}
                onChange={(e) => setFolderScope(e.target.value)}
                placeholder={t('search.pinnedFolderPlaceholder', 'e.g. D:\\Work\\Projects (leave blank for all disks)')}
                maxLength={512}
                spellCheck={false}
              />
              <button
                type="button"
                className="search-pinned-browse-btn"
                onClick={() => void handleBrowseFolder()}
                disabled={browsing}
                title={t('search.pinnedBrowseFolder', 'Browse')}
              >
                <FolderOpen size={14} aria-hidden="true" />
                <span>{t('search.pinnedBrowseFolder', 'Browse')}</span>
              </button>
              {folderScope && (
                <button
                  type="button"
                  className="search-pinned-clear-folder-btn"
                  onClick={() => setFolderScope('')}
                  title={t('search.clearFolderScopeChip', 'Clear folder scope')}
                  aria-label={t('search.clearFolderScopeChip', 'Clear folder scope')}
                >
                  <X size={13} aria-hidden="true" />
                </button>
              )}
            </div>
          </div>

          <div className="search-pinned-field-row">
            <label className="search-pinned-field search-pinned-field--half">
              <span className="search-pinned-field-label">
                {t('search.pinnedCategoryLabel', 'Category Filter')}
              </span>
              <select
                className="search-pinned-select"
                value={category}
                onChange={(e) => {
                  const nextCat = e.target.value;
                  setCategory(nextCat);
                  if (nextCat === 'content') {
                    setSearchMode('content');
                  }
                }}
              >
                {categories.map((cat) => (
                  <option key={cat.id} value={cat.id}>
                    {cat.label}
                  </option>
                ))}
              </select>
            </label>

            <div className="search-pinned-field search-pinned-field--half">
              <span className="search-pinned-field-label">
                {t('search.pinnedModeLabel', 'Search Mode')}
              </span>
              <div className="search-pinned-mode-group" role="radiogroup" aria-label={t('search.pinnedModeLabel', 'Search Mode')}>
                <button
                  type="button"
                  role="radio"
                  aria-checked={searchMode === 'name'}
                  className={`search-pinned-mode-btn ${searchMode === 'name' ? 'is-active' : ''}`}
                  onClick={() => {
                    setSearchMode('name');
                    if (category === 'content') {
                      setCategory('all');
                    }
                  }}
                >
                  <Search size={12} aria-hidden="true" />
                  <span>{t('search.pinnedModeName', 'Filename')}</span>
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={searchMode === 'content'}
                  className={`search-pinned-mode-btn ${searchMode === 'content' ? 'is-active' : ''}`}
                  onClick={() => setSearchMode('content')}
                >
                  <FileText size={12} aria-hidden="true" />
                  <span>{t('search.pinnedModeContent', 'Full-Text')}</span>
                </button>
              </div>
            </div>
          </div>
        </div>

        <div className="search-rename-footer">
          <button
            type="button"
            className="search-rename-btn search-rename-btn--cancel"
            onClick={onClose}
          >
            {t('common.cancel', 'Cancel')}
          </button>
          <button
            type="submit"
            className="search-rename-btn search-rename-btn--confirm"
            disabled={!canSave}
          >
            {isEditing
              ? t('search.pinnedSaveChanges', 'Save Changes')
              : t('search.pinnedSaveConfirm', 'Pin to Home')}
          </button>
        </div>
      </form>
    </div>
  );
};
