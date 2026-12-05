/* ─────────────────────────────────────────────────────────────────────────────
 * ClipboardApp — 极速呼出剪贴板历史无边框悬浮面板 (Alt+V)
 *
 * 世界级核心能力:
 *   1. 全键盘极速流：Alt+1..9 秒贴前 9 条（Alt+Shift+1..9 纯文本秒贴）、上下导航、
 *      Enter 贴入、Shift+Enter 纯文本剥离、Ctrl+P 置顶、Delete 删除、Esc 秒关；
 *   2. 批量多选合并粘贴 & 批量删除 & 批量归组：Ctrl 多选 / Shift 范围连选 / 多选开关，
 *      严格按勾选顺序合并粘贴（支持换行/空行/空格分隔符）；
 *   3. 富文本 HTML/RTF 样式原样保留（惰性按需加载，列表 0 大载荷），随时 Shift+Enter 剥离纯文本；
 *   4. 自定义收藏分组 / 文件夹 CRUD 与筛选 + 纯文本详情区一键内联编辑；
 *   5. 100% 零 Emoji + 8 语言国际化 + 实时同步系统主题 + 原生拖动/置顶/8向缩放/最大化。
 * ───────────────────────────────────────────────────────────────────────────── */

import {
  useState,
  useEffect,
  useRef,
  useCallback,
  useMemo,
  type FC,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import {
  ClipboardList,
  Search,
  X,
  Pin,
  PinOff,
  Maximize2,
  Minimize2,
  Trash2,
  Copy,
  FileText,
  Image as ImageIcon,
  FolderOpen,
  FolderPlus,
  Folder,
  Palette,
  Languages,
  ScanText,
  StickyNote,
  CornerDownLeft,
  CheckSquare,
  Square,
  ListChecks,
  Layers,
  Pencil,
  Check,
  Sparkles,
  GripVertical,
  AppWindow,
  LocateFixed,
  ListOrdered,
  Play,
  SkipForward,
  Repeat,
  CircleDot,
  Square as StopSquare,
  Plus,
  Split,
  ArrowRightToLine,
} from 'lucide-react';
import { CodeBadge } from './components/UIKit';
import {
  applyClipboardItemClick,
  applyClipboardSelectAll,
  applyClipboardShiftArrow,
  applyClipboardToggleAtFocus,
  createInitialClipboardSelectionState,
  pruneClipboardSelection,
  type ClipboardSelectionState,
} from './clipboardSelection';
import { bridgeRequest, useBridgeEvent } from './hooks/useBridge';
import { useAppearance } from './hooks/useAppearance';
import './ClipboardApp.css';

export interface ClipboardItemSummary {
  id: number;
  kind: 'text' | 'image' | 'files' | 'color';
  preview: string;
  text?: string;
  hasRichText?: boolean;
  groupId?: string;
  charCount: number;
  lineCount: number;
  imageFile: string;
  imageWidth: number;
  imageHeight: number;
  sourceApp: string;
  colorHex: string;
  byteSize: number;
  createdAt: number;
  updatedAt: number;
  pinned: boolean;
  copyCount: number;
}

export interface ClipboardGroupInfo {
  id: string;
  name: string;
  count: number;
  createdAt: number;
}

export interface ClipboardSourceAppMeta {
  name: string;
  icon: string;
}

interface ClipboardQueryResponse {
  total: number;
  matched: number;
  pinnedCount?: number;
  hiddenPinnedCount?: number;
  items: ClipboardItemSummary[];
  appMeta?: Record<string, ClipboardSourceAppMeta>;
}

interface ClipboardSettingsSnippet {
  autoPaste?: boolean;
  plainTextByDefault?: boolean;
  hidePinnedInOtherCategories?: boolean;
  hideOnBlur?: boolean;
  hideOnPaste?: boolean;
  keepOpenAfterDrag?: boolean;
  singleClickPaste?: boolean;
  windowPositionMode?: 'follow_mouse' | 'remember_last' | 'fixed';
  lockWindowBounds?: boolean;
  pasteQueuePasteHotkey?: string;
  pasteQueueRecordHotkey?: string;
  pasteQueueHijackCtrlV?: boolean;
  pasteQueueShowOverlay?: boolean;
  pasteQueueTabDelayMs?: number;
  pinPasteHotkey?: string;
}

interface PasteQueueItemView {
  queueItemId: number;
  historyId: number;
  kind: 'text' | 'image' | 'files' | 'color';
  preview: string;
  colorHex?: string;
  imageWidth?: number;
  imageHeight?: number;
  isInlineText?: boolean;
  index: number;
  isCurrent: boolean;
  isDone: boolean;
}

interface PasteQueueState {
  active: boolean;
  recording: boolean;
  loopMode: boolean;
  autoFilling: boolean;
  currentIndex: number;
  consumedCount: number;
  totalCount: number;
  remainingCount: number;
  hasPending: boolean;
  nextItem: PasteQueueItemView | null;
  items: PasteQueueItemView[];
}

const EMPTY_PASTE_QUEUE_STATE: PasteQueueState = {
  active: false,
  recording: false,
  loopMode: false,
  autoFilling: false,
  currentIndex: 0,
  consumedCount: 0,
  totalCount: 0,
  remainingCount: 0,
  hasPending: false,
  nextItem: null,
  items: [],
};

interface ClipboardGroupsResponse {
  groups: ClipboardGroupInfo[];
}

type FilterKind = 'all' | 'pinned' | 'text' | 'image' | 'files' | 'color';
type MergeSeparator = '\n' | '\n\n' | ' ';

const BLOBS_BASE_URL = 'https://clipboard-blobs.tools3000.local/';
const THUMB_DIMENSION_THRESHOLD = 360;

function buildClipboardBlobUrl(imageFile: string): string {
  return `${BLOBS_BASE_URL}${encodeURIComponent(imageFile)}`;
}

function buildClipboardThumbUrl(imageFile: string, width: number, height: number): string {
  if ((width > THUMB_DIMENSION_THRESHOLD || height > THUMB_DIMENSION_THRESHOLD) && /\.png$/i.test(imageFile)) {
    const thumbFile = `${imageFile.slice(0, -4)}_thumb.jpg`;
    return `${BLOBS_BASE_URL}${encodeURIComponent(thumbFile)}`;
  }
  return buildClipboardBlobUrl(imageFile);
}

function formatBytesCompact(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function stripExeSuffix(sourceApp: string): string {
  const trimmed = sourceApp.trim();
  if (trimmed.length > 4 && trimmed.toLowerCase().endsWith('.exe')) {
    return trimmed.slice(0, -4);
  }
  return trimmed;
}

function formatRelativeTime(epochMs: number): string {
  if (!epochMs) return '';
  const diffSec = Math.max(0, Math.floor((Date.now() - epochMs) / 1000));
  if (diffSec < 60) return `${diffSec}s`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h`;
  return `${Math.floor(diffHr / 24)}d`;
}

export const ClipboardApp: FC = () => {
  const { t } = useTranslation();
  useAppearance();
  const [query, setQuery] = useState('');
  const [filterKind, setFilterKind] = useState<FilterKind>('all');
  const [activeGroupId, setActiveGroupId] = useState('');
  const [groups, setGroups] = useState<ClipboardGroupInfo[]>([]);
  const [items, setItems] = useState<ClipboardItemSummary[]>([]);
  const [appMetaMap, setAppMetaMap] = useState<Record<string, ClipboardSourceAppMeta>>({});
  const [totalCount, setTotalCount] = useState(0);
  const [detailCache, setDetailCache] = useState<{ id: number; text: string } | null>(null);
  const [loading, setLoading] = useState(false);
  const [windowPinned, setWindowPinned] = useState(false);
  const [windowMaximized, setWindowMaximized] = useState(false);
  const [fixedPlacementLocked, setFixedPlacementLocked] = useState(false);
  const [boundsLocked, setBoundsLocked] = useState(false);
  const [hidePinnedInOtherCategories, setHidePinnedInOtherCategories] = useState(false);
  const [autoPasteEnabled, setAutoPasteEnabled] = useState(true);
  const [plainTextByDefault, setPlainTextByDefault] = useState(false);
  const [hideOnPaste, setHideOnPaste] = useState(true);
  const [singleClickPaste, setSingleClickPaste] = useState(false);
  const [pasteQueuePasteHotkey, setPasteQueuePasteHotkey] = useState('Alt+Q');
  const [pasteQueueRecordHotkey, setPasteQueueRecordHotkey] = useState('Alt+Shift+Q');
  const [pinPasteHotkey, setPinPasteHotkey] = useState('F3');
  const [pasteQueueHijackCtrlV, setPasteQueueHijackCtrlV] = useState(false);
  const [queueState, setQueueState] = useState<PasteQueueState>(EMPTY_PASTE_QUEUE_STATE);
  const [pinnedCount, setPinnedCount] = useState(0);
  const [draggingItemId, setDraggingItemId] = useState<number | null>(null);

  // 批量多选状态（固定锚点模型 + 严格保序数组，用于按勾选先后顺序合并粘贴）
  const [multiSelectMode, setMultiSelectMode] = useState(false);
  const [selection, setSelection] = useState<ClipboardSelectionState>(createInitialClipboardSelectionState);
  const [mergeSeparator, setMergeSeparator] = useState<MergeSeparator>('\n');

  // 自定义收藏分组内联创建 / 重命名状态
  const [creatingGroup, setCreatingGroup] = useState(false);
  const [newGroupName, setNewGroupName] = useState('');
  const [renamingGroupId, setRenamingGroupId] = useState<string | null>(null);
  const [renameGroupDraft, setRenameGroupDraft] = useState('');

  // 纯文本详情内联编辑状态
  const [editingItemId, setEditingItemId] = useState<number | null>(null);
  const [editDraft, setEditDraft] = useState('');
  const [savingEdit, setSavingEdit] = useState(false);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const editTextareaRef = useRef<HTMLTextAreaElement>(null);
  const newGroupInputRef = useRef<HTMLInputElement>(null);
  const itemBtnRefs = useRef<Map<number, HTMLButtonElement>>(new Map());
  const handledInMouseDownRef = useRef<number | null>(null);
  const suppressClickItemIdRef = useRef<number | null>(null);
  const hidePinnedRef = useRef(false);
  const lastReportedPinImageIdRef = useRef<number>(-1);
  const [panelShownSeq, setPanelShownSeq] = useState(0);

  const selectedIndex = selection.focusIndex;
  const selectedIds = selection.selectedIds;
  const itemIds = useMemo(() => items.map((it) => it.id), [items]);

  const setFocusIndexOnly = useCallback((nextIdx: number) => {
    setSelection((prev) => ({
      ...prev,
      focusIndex: nextIdx,
      anchorIndex: nextIdx,
      shiftBaseIds: null,
    }));
  }, []);

  const clearMultiSelection = useCallback(() => {
    setSelection((prev) => ({
      ...prev,
      selectedIds: [],
      shiftBaseIds: null,
    }));
    setMultiSelectMode(false);
  }, []);

  const renderSourceAppBadge = useCallback(
    (sourceApp: string) => {
      if (!sourceApp) return null;
      const key = sourceApp.trim().toLowerCase();
      const meta = appMetaMap[key];
      const displayLabel = meta?.name?.trim() || stripExeSuffix(sourceApp);
      const tooltipText =
        displayLabel.toLowerCase() === sourceApp.trim().toLowerCase()
          ? sourceApp
          : `${displayLabel} (${sourceApp})`;
      return (
        <span className="clip-popup__source-badge" title={tooltipText}>
          {meta?.icon ? (
            <img
              className="clip-popup__source-icon"
              src={meta.icon}
              alt=""
              aria-hidden="true"
              draggable={false}
            />
          ) : (
            <AppWindow
              size={13}
              strokeWidth={2}
              className="clip-popup__source-fallback-icon"
              aria-hidden="true"
            />
          )}
          <span className="clip-popup__source-label">{displayLabel}</span>
        </span>
      );
    },
    [appMetaMap],
  );

  const selectedItem = items[selectedIndex] ?? null;
  const activeContextualPinImageId =
    editingItemId === null && !creatingGroup && !renamingGroupId && selectedItem?.kind === 'image'
      ? selectedItem.id
      : 0;

  useEffect(() => {
    if (lastReportedPinImageIdRef.current === activeContextualPinImageId) {
      return;
    }
    lastReportedPinImageIdRef.current = activeContextualPinImageId;
    void bridgeRequest(
      'clipboard.setActivePreviewTarget',
      { imageItemId: activeContextualPinImageId },
      { silent: true },
    ).catch(() => {});
  }, [activeContextualPinImageId, panelShownSeq]);
  const selectedIdSet = useMemo(() => new Set(selectedIds), [selectedIds]);
  const selectedTextableCount = useMemo(() => {
    const byId = new Map(items.map((it) => [it.id, it]));
    let n = 0;
    for (const id of selectedIds) {
      const it = byId.get(id);
      if (it && it.kind !== 'image') n += 1;
    }
    return n;
  }, [items, selectedIds]);

  const detailText =
    selectedItem && selectedItem.kind !== 'image'
      ? detailCache && detailCache.id === selectedItem.id
        ? detailCache.text
        : selectedItem.preview
      : '';

  const splitLineCount = useMemo(() => {
    if (!selectedItem || (selectedItem.kind !== 'text' && selectedItem.kind !== 'color')) return 0;
    const raw = detailText || selectedItem.preview;
    if (!raw) return 0;
    let count = 0;
    for (const line of raw.split(/\r?\n/)) {
      if (line.trim().length > 0) count += 1;
    }
    return count;
  }, [selectedItem, detailText]);

  const queuedPositionByHistoryId = useMemo(() => {
    const map = new Map<number, number>();
    if (!queueState.active || !Array.isArray(queueState.items)) return map;
    for (let i = queueState.currentIndex; i < queueState.items.length; i += 1) {
      const qi = queueState.items[i];
      if (qi.historyId > 0 && !map.has(qi.historyId)) {
        map.set(qi.historyId, i - queueState.currentIndex + 1);
      }
    }
    return map;
  }, [queueState]);

  const applyQueueStatePayload = useCallback((raw: unknown) => {
    if (!raw || typeof raw !== 'object') return;
    const obj = raw as Partial<PasteQueueState>;
    setQueueState({
      active: Boolean(obj.active),
      recording: Boolean(obj.recording),
      loopMode: Boolean(obj.loopMode),
      autoFilling: Boolean(obj.autoFilling),
      currentIndex: typeof obj.currentIndex === 'number' ? obj.currentIndex : 0,
      consumedCount: typeof obj.consumedCount === 'number' ? obj.consumedCount : 0,
      totalCount: typeof obj.totalCount === 'number' ? obj.totalCount : Array.isArray(obj.items) ? obj.items.length : 0,
      remainingCount: typeof obj.remainingCount === 'number' ? obj.remainingCount : 0,
      hasPending: Boolean(obj.hasPending),
      nextItem: (obj.nextItem && typeof obj.nextItem === 'object') ? (obj.nextItem as PasteQueueItemView) : null,
      items: Array.isArray(obj.items) ? (obj.items as PasteQueueItemView[]) : [],
    });
  }, []);

  const fetchQueueState = useCallback(async () => {
    try {
      const res = await bridgeRequest<PasteQueueState>('clipboard.queueGetState', undefined, { silent: true });
      applyQueueStatePayload(res);
    } catch {
      // 静默兜底
    }
  }, [applyQueueStatePayload]);

  const isEditingCurrent = Boolean(selectedItem && editingItemId === selectedItem.id);

  const fetchGroups = useCallback(async () => {
    try {
      const res = await bridgeRequest<ClipboardGroupsResponse>('clipboard.listGroups', undefined, { silent: true });
      if (res && Array.isArray(res.groups)) {
        setGroups(res.groups);
      }
    } catch {
      // 静默兜底
    }
  }, []);

  const fetchItems = useCallback(
    async (q: string, kind: FilterKind, groupId: string, hidePinnedOverride?: boolean) => {
      const effectiveHidePinned = hidePinnedOverride ?? hidePinnedRef.current;
      const excludePinned = kind !== 'pinned' && effectiveHidePinned;
      setLoading(true);
      try {
        const res = await bridgeRequest<ClipboardQueryResponse>(
          'clipboard.query',
          { query: q, kind, groupId, limit: 120, offset: 0, excludePinned },
          { silent: true },
        );
        if (res && Array.isArray(res.items)) {
          setItems(res.items);
          if (res.appMeta && typeof res.appMeta === 'object') {
            const incoming = res.appMeta;
            setAppMetaMap((prev) => ({ ...prev, ...incoming }));
          }
          setTotalCount(typeof res.total === 'number' ? res.total : res.items.length);
          if (typeof res.pinnedCount === 'number') {
            setPinnedCount(res.pinnedCount);
          } else if (!excludePinned) {
            setPinnedCount(res.items.filter((it) => it.pinned).length);
          }
          const aliveList = res.items.map((it) => it.id);
          setSelection((prev) => pruneClipboardSelection(prev, aliveList));
        }
      } catch {
        // 静默兜底
      } finally {
        setLoading(false);
      }
    },
    [],
  );

  const lastInitialHydrateAtRef = useRef<number>(0);

  const signalFrameReady = useCallback(() => {
    let sent = false;
    const send = () => {
      if (sent) return;
      sent = true;
      void bridgeRequest('clipboard.frameReady', undefined, { silent: true }).catch(() => {});
    };
    const fallbackTimer = window.setTimeout(send, 64);
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        window.clearTimeout(fallbackTimer);
        send();
      });
    });
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const assumedHidePinned = hidePinnedRef.current;
      let resolvedHidePinned = assumedHidePinned;
      try {
        // 第一毫秒四路全并行：消除串行等待 getSettings 带来的额外往返延迟
        const [groupsRes, settingsRes, queueRes] = await Promise.all([
          bridgeRequest<ClipboardGroupsResponse>('clipboard.listGroups', undefined, { silent: true }).catch(() => null),
          bridgeRequest<ClipboardSettingsSnippet>('clipboard.getSettings', undefined, { silent: true }).catch(() => null),
          bridgeRequest<PasteQueueState>('clipboard.queueGetState', undefined, { silent: true }).catch(() => null),
          fetchItems('', 'all', '', assumedHidePinned),
        ]);
        if (!cancelled && groupsRes && Array.isArray(groupsRes.groups)) {
          setGroups(groupsRes.groups);
        }
        if (!cancelled && queueRes) {
          applyQueueStatePayload(queueRes);
        }
        if (!cancelled && settingsRes) {
          if (typeof settingsRes.hidePinnedInOtherCategories === 'boolean') {
            resolvedHidePinned = settingsRes.hidePinnedInOtherCategories;
            hidePinnedRef.current = resolvedHidePinned;
            setHidePinnedInOtherCategories(resolvedHidePinned);
          }
          if (typeof settingsRes.autoPaste === 'boolean') {
            setAutoPasteEnabled(settingsRes.autoPaste);
          }
          if (typeof settingsRes.plainTextByDefault === 'boolean') {
            setPlainTextByDefault(settingsRes.plainTextByDefault);
          }
          if (typeof settingsRes.hideOnPaste === 'boolean') {
            setHideOnPaste(settingsRes.hideOnPaste);
          }
          if (typeof settingsRes.singleClickPaste === 'boolean') {
            setSingleClickPaste(settingsRes.singleClickPaste);
          }
          if (typeof settingsRes.pasteQueuePasteHotkey === 'string') {
            setPasteQueuePasteHotkey(settingsRes.pasteQueuePasteHotkey);
          }
          if (typeof settingsRes.pasteQueueRecordHotkey === 'string') {
            setPasteQueueRecordHotkey(settingsRes.pasteQueueRecordHotkey);
          }
          if (typeof settingsRes.pasteQueueHijackCtrlV === 'boolean') {
            setPasteQueueHijackCtrlV(settingsRes.pasteQueueHijackCtrlV);
          }
          if (typeof settingsRes.pinPasteHotkey === 'string') {
            setPinPasteHotkey(settingsRes.pinPasteHotkey);
          }
        }
      } catch {
        // 静默兜底
      }
      if (!cancelled && resolvedHidePinned !== assumedHidePinned) {
        await fetchItems('', 'all', '', resolvedHidePinned);
      }
      if (!cancelled) {
        lastInitialHydrateAtRef.current = Date.now();
        signalFrameReady();
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [fetchItems, signalFrameReady, applyQueueStatePayload]);

  const initialQueryEffectRef = useRef(true);
  useEffect(() => {
    if (initialQueryEffectRef.current) {
      initialQueryEffectRef.current = false;
      return;
    }
    const timer = window.setTimeout(() => {
      void fetchItems(query, filterKind, activeGroupId, hidePinnedInOtherCategories);
    }, query ? 40 : 0);
    return () => window.clearTimeout(timer);
  }, [query, filterKind, activeGroupId, hidePinnedInOtherCategories, fetchItems]);

  useEffect(() => {
    const onVisibility = () => {
      if (document.hidden) {
        setDetailCache(null);
      }
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  }, []);

  useEffect(() => {
    if (!selectedItem || selectedItem.kind === 'image') {
      return;
    }
    let cancelled = false;
    bridgeRequest<{ success?: boolean; item?: ClipboardItemSummary }>(
      'clipboard.getItem',
      { id: selectedItem.id },
      { silent: true },
    )
      .then((res) => {
        if (!cancelled && res?.item?.text !== undefined) {
          setDetailCache({ id: selectedItem.id, text: res.item.text });
        }
      })
      .catch(() => {
        if (!cancelled) setDetailCache({ id: selectedItem.id, text: selectedItem.preview });
      });
    return () => {
      cancelled = true;
    };
  }, [selectedItem]);

  const requestInteractiveFocus = useCallback(() => {
    void bridgeRequest('clipboard.requestFocus', undefined, { silent: true }).catch(() => {});
  }, []);

  useBridgeEvent('clipboard:shown', (rawData) => {
    const payload = rawData && typeof rawData === 'object' ? (rawData as { preserveFocus?: boolean }) : null;
    const preserveFocus = Boolean(payload?.preserveFocus);
    lastReportedPinImageIdRef.current = -1;
    setPanelShownSeq((seq) => seq + 1);
    setFocusIndexOnly(0);
    setEditingItemId(null);
    clearMultiSelection();
    suppressClickItemIdRef.current = null;
    handledInMouseDownRef.current = null;
    void (async () => {
      const assumedHidePinned = hidePinnedRef.current;
      let latestHidePinned = assumedHidePinned;
      const recentlyHydrated =
        lastInitialHydrateAtRef.current > 0 &&
        Date.now() - lastInitialHydrateAtRef.current < 150;
      if (!recentlyHydrated) {
        try {
          // 四路全并行刷新，减少 TrySuspend 唤醒首帧等待
          const [settingsRes] = await Promise.all([
            bridgeRequest<ClipboardSettingsSnippet>('clipboard.getSettings', undefined, { silent: true }).catch(() => null),
            fetchGroups(),
            fetchItems(query, filterKind, activeGroupId, assumedHidePinned),
            fetchQueueState(),
          ]);
          if (settingsRes) {
            if (typeof settingsRes.hidePinnedInOtherCategories === 'boolean') {
              latestHidePinned = settingsRes.hidePinnedInOtherCategories;
              hidePinnedRef.current = latestHidePinned;
              setHidePinnedInOtherCategories(latestHidePinned);
            }
            if (typeof settingsRes.autoPaste === 'boolean') {
              setAutoPasteEnabled(settingsRes.autoPaste);
            }
            if (typeof settingsRes.plainTextByDefault === 'boolean') {
              setPlainTextByDefault(settingsRes.plainTextByDefault);
            }
            if (typeof settingsRes.hideOnPaste === 'boolean') {
              setHideOnPaste(settingsRes.hideOnPaste);
            }
            if (typeof settingsRes.singleClickPaste === 'boolean') {
              setSingleClickPaste(settingsRes.singleClickPaste);
            }
            if (typeof settingsRes.pasteQueuePasteHotkey === 'string') {
              setPasteQueuePasteHotkey(settingsRes.pasteQueuePasteHotkey);
            }
            if (typeof settingsRes.pasteQueueRecordHotkey === 'string') {
              setPasteQueueRecordHotkey(settingsRes.pasteQueueRecordHotkey);
            }
            if (typeof settingsRes.pasteQueueHijackCtrlV === 'boolean') {
              setPasteQueueHijackCtrlV(settingsRes.pasteQueueHijackCtrlV);
            }
            if (typeof settingsRes.pinPasteHotkey === 'string') {
              setPinPasteHotkey(settingsRes.pinPasteHotkey);
            }
          }
          if (latestHidePinned !== assumedHidePinned) {
            await fetchItems(query, filterKind, activeGroupId, latestHidePinned);
          }
        } catch {
          // 静默兜底
        }
      }
      signalFrameReady();
      // 无焦点悬浮态 (preserveFocus=true) 下绝不抢夺搜索框焦点，保持资源管理器/IDE 重命名输入框零失焦
      if (!preserveFocus) {
        requestAnimationFrame(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        });
      }
    })();
  });

  useBridgeEvent('clipboard:updated', () => {
    void fetchGroups();
    void fetchItems(query, filterKind, activeGroupId);
  });

  useBridgeEvent('clipboard:queueChanged', (rawData) => {
    applyQueueStatePayload(rawData);
  });

  useBridgeEvent('hotkeys:changed', (rawData) => {
    if (!rawData || typeof rawData !== 'object') return;
    const payload = rawData as { name?: string; shortcut?: string };
    if (payload.name === 'Pin Paste' && typeof payload.shortcut === 'string') {
      setPinPasteHotkey(payload.shortcut);
    }
  });

  useBridgeEvent('clipboard:settingsChanged', (rawData) => {
    const data = rawData as ClipboardSettingsSnippet | undefined;
    if (!data || typeof data !== 'object') return;
    if (typeof data.hidePinnedInOtherCategories === 'boolean') {
      hidePinnedRef.current = data.hidePinnedInOtherCategories;
      setHidePinnedInOtherCategories(data.hidePinnedInOtherCategories);
    }
    if (typeof data.autoPaste === 'boolean') {
      setAutoPasteEnabled(data.autoPaste);
    }
    if (typeof data.plainTextByDefault === 'boolean') {
      setPlainTextByDefault(data.plainTextByDefault);
    }
    if (typeof data.hideOnPaste === 'boolean') {
      setHideOnPaste(data.hideOnPaste);
    }
    if (typeof data.singleClickPaste === 'boolean') {
      setSingleClickPaste(data.singleClickPaste);
    }
    if (typeof data.pasteQueuePasteHotkey === 'string') {
      setPasteQueuePasteHotkey(data.pasteQueuePasteHotkey);
    }
    if (typeof data.pasteQueueRecordHotkey === 'string') {
      setPasteQueueRecordHotkey(data.pasteQueueRecordHotkey);
    }
    if (typeof data.pasteQueueHijackCtrlV === 'boolean') {
      setPasteQueueHijackCtrlV(data.pasteQueueHijackCtrlV);
    }
    if (typeof data.windowPositionMode === 'string') {
      const isFixed = data.windowPositionMode === 'fixed';
      setFixedPlacementLocked(isFixed);
      if (typeof data.lockWindowBounds === 'boolean') {
        setBoundsLocked(isFixed && data.lockWindowBounds);
      } else if (!isFixed) {
        setBoundsLocked(false);
      }
    } else if (typeof data.lockWindowBounds === 'boolean') {
      setBoundsLocked(fixedPlacementLocked && data.lockWindowBounds);
    }
  });

  useBridgeEvent('clipboard:windowState', (rawState) => {
    const state = rawState as {
      pinned?: boolean;
      maximized?: boolean;
      fixedLocked?: boolean;
      lockBounds?: boolean;
      positionMode?: string;
    } | undefined;
    if (typeof state?.pinned === 'boolean') setWindowPinned(state.pinned);
    if (typeof state?.maximized === 'boolean') setWindowMaximized(state.maximized);
    if (typeof state?.fixedLocked === 'boolean') {
      setFixedPlacementLocked(state.fixedLocked);
    } else if (typeof state?.positionMode === 'string') {
      setFixedPlacementLocked(state.positionMode === 'fixed');
    }
    if (typeof state?.lockBounds === 'boolean') setBoundsLocked(state.lockBounds);
  });

  useEffect(() => {
    bridgeRequest<{
      pinned?: boolean;
      maximized?: boolean;
      fixedLocked?: boolean;
      lockBounds?: boolean;
      positionMode?: string;
    }>('clipboard.getWindowState', undefined, { silent: true })
      .then((res) => {
        if (typeof res?.pinned === 'boolean') setWindowPinned(res.pinned);
        if (typeof res?.maximized === 'boolean') setWindowMaximized(res.maximized);
        if (typeof res?.fixedLocked === 'boolean') {
          setFixedPlacementLocked(res.fixedLocked);
        } else if (typeof res?.positionMode === 'string') {
          setFixedPlacementLocked(res.positionMode === 'fixed');
        }
        if (typeof res?.lockBounds === 'boolean') setBoundsLocked(res.lockBounds);
      })
      .catch(() => {});
  }, []);

  const handleToggleFixedPlacement = useCallback(async () => {
    try {
      const res = await bridgeRequest<{
        fixedLocked?: boolean;
        lockBounds?: boolean;
        positionMode?: string;
      }>('clipboard.toggleFixedPlacement', undefined, { silent: true });
      if (typeof res?.fixedLocked === 'boolean') {
        setFixedPlacementLocked(res.fixedLocked);
      } else if (typeof res?.positionMode === 'string') {
        setFixedPlacementLocked(res.positionMode === 'fixed');
      } else {
        setFixedPlacementLocked((prev) => !prev);
      }
      if (typeof res?.lockBounds === 'boolean') {
        setBoundsLocked(res.lockBounds);
      }
    } catch {
      setFixedPlacementLocked((prev) => !prev);
    }
  }, []);

  const handleToggleWindowPin = useCallback(async () => {
    try {
      const res = await bridgeRequest<{ pinned?: boolean; maximized?: boolean }>(
        'clipboard.setWindowPinned',
        { pinned: !windowPinned },
        { silent: true },
      );
      if (typeof res?.pinned === 'boolean') setWindowPinned(res.pinned);
    } catch {
      setWindowPinned((prev) => !prev);
    }
  }, [windowPinned]);

  const handleToggleHidePinned = useCallback(async () => {
    const next = !hidePinnedRef.current;
    hidePinnedRef.current = next;
    setHidePinnedInOtherCategories(next);
    setFocusIndexOnly(0);
    try {
      await bridgeRequest(
        'clipboard.updateSettings',
        { hidePinnedInOtherCategories: next },
        { silent: true },
      );
    } catch {
      // 静默兜底
    }
  }, [setFocusIndexOnly]);

  const handleToggleWindowMaximize = useCallback(async () => {
    try {
      const res = await bridgeRequest<{ pinned?: boolean; maximized?: boolean }>(
        'clipboard.toggleMaximize',
        undefined,
        { silent: true },
      );
      if (typeof res?.maximized === 'boolean') setWindowMaximized(res.maximized);
    } catch {
      // 静默兜底
    }
  }, []);

  const handleHeaderMouseDown = useCallback((e: ReactMouseEvent<HTMLElement>) => {
    if (boundsLocked || e.button !== 0 || e.detail >= 2) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('input, button, a, textarea, select, [data-no-drag="true"]')) return;
    // 4px 拖动启动阈值：避免首次按下立刻进入 Win32 SC_MOVE 模态循环而吞掉双击最大化事件
    const startX = e.screenX;
    const startY = e.screenY;
    const cleanup = () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', cleanup);
      window.removeEventListener('blur', cleanup);
    };
    const onMove = (moveEvt: MouseEvent) => {
      if ((moveEvt.buttons & 1) === 0) {
        cleanup();
        return;
      }
      if (Math.hypot(moveEvt.screenX - startX, moveEvt.screenY - startY) >= 4) {
        cleanup();
        void bridgeRequest('clipboard.startDrag', undefined, { silent: true });
      }
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', cleanup);
    window.addEventListener('blur', cleanup);
  }, [boundsLocked]);

  const handleHeaderDoubleClick = useCallback(
    (e: ReactMouseEvent<HTMLElement>) => {
      if (boundsLocked) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest('input, button, a, textarea, select, [data-no-drag="true"]')) return;
      void handleToggleWindowMaximize();
    },
    [boundsLocked, handleToggleWindowMaximize],
  );

  const handleStartResize = useCallback(
    (edge: 'n' | 's' | 'e' | 'w' | 'ne' | 'nw' | 'se' | 'sw') => (e: ReactMouseEvent<HTMLDivElement>) => {
      if (boundsLocked || e.button !== 0 || windowMaximized) return;
      e.preventDefault();
      e.stopPropagation();
      void bridgeRequest('clipboard.startResize', { edge }, { silent: true });
    },
    [boundsLocked, windowMaximized],
  );

  const handleActivate = useCallback(
    async (item: ClipboardItemSummary, plainTextOnly: boolean, autoPaste: boolean) => {
      await bridgeRequest('clipboard.pasteItem', {
        id: item.id,
        plainTextOnly,
        autoPaste,
        hideAfter: hideOnPaste && !windowPinned,
      });
    },
    [hideOnPaste, windowPinned],
  );

  const handleBatchMergePaste = useCallback(async () => {
    if (selectedIds.length === 0) return;
    await bridgeRequest('clipboard.pasteItemsBatch', {
      ids: selectedIds,
      separator: mergeSeparator,
      autoPaste: autoPasteEnabled,
      hideAfter: hideOnPaste && !windowPinned,
    });
    clearMultiSelection();
  }, [selectedIds, mergeSeparator, autoPasteEnabled, hideOnPaste, windowPinned, clearMultiSelection]);

  const handleBatchEnqueueQueue = useCallback(
    async (append = false) => {
      if (selectedIds.length === 0) return;
      const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
        'clipboard.queueEnqueueIds',
        {
          ids: selectedIds,
          append,
          hideAfter: !append && !windowPinned,
        },
        { silent: true },
      );
      if (res?.state) applyQueueStatePayload(res.state);
      clearMultiSelection();
    },
    [selectedIds, windowPinned, clearMultiSelection, applyQueueStatePayload],
  );

  const handleAppendSingleToQueue = useCallback(
    async (item: ClipboardItemSummary) => {
      const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
        'clipboard.queueEnqueueIds',
        {
          ids: [item.id],
          append: true,
          hideAfter: false,
        },
        { silent: true },
      );
      if (res?.state) applyQueueStatePayload(res.state);
    },
    [applyQueueStatePayload],
  );

  const handleSplitLinesToQueue = useCallback(
    async (item: ClipboardItemSummary, rawText: string) => {
      const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
        'clipboard.queueEnqueueSplitLines',
        {
          id: item.id,
          text: rawText,
          append: false,
          hideAfter: !windowPinned,
        },
        { silent: true },
      );
      if (res?.state) applyQueueStatePayload(res.state);
    },
    [windowPinned, applyQueueStatePayload],
  );

  const handleToggleQueueRecord = useCallback(async () => {
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      'clipboard.queueToggleRecord',
      { hideAfter: false },
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [applyQueueStatePayload]);

  const handleQueuePasteNext = useCallback(async () => {
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      'clipboard.queuePasteNext',
      { hideAfter: !windowPinned },
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [windowPinned, applyQueueStatePayload]);

  const handleQueueAutoFillTab = useCallback(async () => {
    const method = queueState.autoFilling ? 'clipboard.queueStopAutoFill' : 'clipboard.queueAutoFillTab';
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      method,
      undefined,
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [queueState.autoFilling, applyQueueStatePayload]);

  const handleQueueSkipNext = useCallback(async () => {
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      'clipboard.queueSkipNext',
      undefined,
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [applyQueueStatePayload]);

  const handleQueueToggleLoop = useCallback(async () => {
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      'clipboard.queueSetLoopMode',
      { loopMode: !queueState.loopMode },
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [queueState.loopMode, applyQueueStatePayload]);

  const handleQueueJumpTo = useCallback(
    async (index: number) => {
      const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
        'clipboard.queueJumpTo',
        { index },
        { silent: true },
      );
      if (res?.state) applyQueueStatePayload(res.state);
    },
    [applyQueueStatePayload],
  );

  const handleQueueRemoveItem = useCallback(
    async (queueItemId: number) => {
      const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
        'clipboard.queueRemoveItem',
        { queueItemId },
        { silent: true },
      );
      if (res?.state) applyQueueStatePayload(res.state);
    },
    [applyQueueStatePayload],
  );

  const handleQueueClear = useCallback(async () => {
    const res = await bridgeRequest<{ success?: boolean; state?: PasteQueueState }>(
      'clipboard.queueClear',
      undefined,
      { silent: true },
    );
    if (res?.state) applyQueueStatePayload(res.state);
  }, [applyQueueStatePayload]);

  const deletingBatchRef = useRef(false);
  const handleBatchDelete = useCallback(async () => {
    if (deletingBatchRef.current || selectedIds.length === 0) return;
    deletingBatchRef.current = true;
    const idsToDelete = [...selectedIds];
    try {
      await bridgeRequest('clipboard.deleteItems', {
        ids: idsToDelete,
        skipPinned: false,
      });
      clearMultiSelection();
      void fetchGroups();
      void fetchItems(query, filterKind, activeGroupId);
    } finally {
      deletingBatchRef.current = false;
    }
  }, [selectedIds, clearMultiSelection, fetchGroups, fetchItems, query, filterKind, activeGroupId]);

  const handleAssignGroup = useCallback(
    async (ids: number[], groupId: string) => {
      if (ids.length === 0) return;
      await bridgeRequest('clipboard.setItemsGroup', { ids, groupId });
      void fetchGroups();
      void fetchItems(query, filterKind, activeGroupId);
    },
    [fetchGroups, fetchItems, query, filterKind, activeGroupId],
  );

  const handleCreateGroupSubmit = useCallback(async () => {
    const trimmed = newGroupName.trim();
    if (!trimmed) {
      setCreatingGroup(false);
      return;
    }
    const res = await bridgeRequest<{ success?: boolean; group?: ClipboardGroupInfo }>(
      'clipboard.createGroup',
      { name: trimmed },
      { silent: true },
    );
    setNewGroupName('');
    setCreatingGroup(false);
    await fetchGroups();
    if (res?.group?.id) {
      setActiveGroupId(res.group.id);
      setFocusIndexOnly(0);
    }
  }, [newGroupName, fetchGroups, setFocusIndexOnly]);

  const handleRenameGroupSubmit = useCallback(async () => {
    if (!renamingGroupId) return;
    const trimmed = renameGroupDraft.trim();
    const targetId = renamingGroupId;
    setRenamingGroupId(null);
    setRenameGroupDraft('');
    if (!trimmed) return;
    await bridgeRequest('clipboard.renameGroup', { id: targetId, name: trimmed }, { silent: true });
    void fetchGroups();
  }, [renamingGroupId, renameGroupDraft, fetchGroups]);

  const handleDeleteGroup = useCallback(
    async (groupId: string) => {
      await bridgeRequest('clipboard.deleteGroup', { id: groupId }, { silent: true });
      if (activeGroupId === groupId) {
        setActiveGroupId('');
      }
      void fetchGroups();
      void fetchItems(query, filterKind, activeGroupId === groupId ? '' : activeGroupId);
    },
    [activeGroupId, fetchGroups, fetchItems, query, filterKind],
  );

  const handleStartEditItem = useCallback(() => {
    if (!selectedItem || selectedItem.kind === 'image' || selectedItem.kind === 'files') return;
    requestInteractiveFocus();
    setEditingItemId(selectedItem.id);
    setEditDraft(detailText || selectedItem.preview);
    requestAnimationFrame(() => {
      editTextareaRef.current?.focus();
    });
  }, [selectedItem, detailText, requestInteractiveFocus]);

  const handleSaveEditItem = useCallback(async () => {
    if (editingItemId === null || savingEdit) return;
    const trimmed = editDraft.trim();
    if (!trimmed) return;
    setSavingEdit(true);
    try {
      const res = await bridgeRequest<{ success?: boolean }>(
        'clipboard.updateItemText',
        { id: editingItemId, text: editDraft },
      );
      if (res?.success) {
        setDetailCache({ id: editingItemId, text: editDraft });
        setEditingItemId(null);
        void fetchItems(query, filterKind, activeGroupId);
      }
    } finally {
      setSavingEdit(false);
    }
  }, [editingItemId, savingEdit, editDraft, fetchItems, query, filterKind, activeGroupId]);

  const handleTogglePin = useCallback(
    async (item: ClipboardItemSummary) => {
      await bridgeRequest('clipboard.togglePin', { id: item.id });
      void fetchItems(query, filterKind, activeGroupId);
    },
    [fetchItems, query, filterKind, activeGroupId],
  );

  const handleDelete = useCallback(
    async (item: ClipboardItemSummary) => {
      await bridgeRequest('clipboard.deleteItem', { id: item.id });
      void fetchGroups();
      void fetchItems(query, filterKind, activeGroupId);
    },
    [fetchGroups, fetchItems, query, filterKind, activeGroupId],
  );

  const handlePinImageAction = useCallback(
    async (item: ClipboardItemSummary, opts: { autoOcr?: boolean; autoTranslate?: boolean }) => {
      await bridgeRequest('clipboard.pinImage', {
        id: item.id,
        autoOcr: Boolean(opts.autoOcr),
        autoTranslate: Boolean(opts.autoTranslate),
      });
    },
    [],
  );

  const scrollItemIntoView = useCallback((idx: number) => {
    const targetItem = items[idx];
    if (!targetItem) return;
    const el = itemBtnRefs.current.get(targetItem.id);
    el?.scrollIntoView?.({ block: 'nearest' });
  }, [items]);

  const applyItemSelection = useCallback(
    (
      item: ClipboardItemSummary,
      idx: number,
      modifiers: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean },
    ) => {
      if (editingItemId !== null && editingItemId !== item.id) {
        setEditingItemId(null);
      }
      setSelection((prev) =>
        applyClipboardItemClick(prev, itemIds, idx, {
          shiftKey: modifiers.shiftKey,
          ctrlKey: modifiers.ctrlKey,
          metaKey: modifiers.metaKey,
          multiSelectMode,
        }),
      );
    },
    [editingItemId, itemIds, multiSelectMode],
  );

  const handleItemMouseDown = useCallback(
    (item: ClipboardItemSummary, idx: number, e: ReactMouseEvent<HTMLButtonElement>) => {
      if (e.button !== 0) return;
      const target = e.target as HTMLElement | null;
      const isCheckboxHit = Boolean(target?.closest('[data-clip-checkbox="true"]'));
      const isMultiGesture = e.shiftKey || e.ctrlKey || e.metaKey || multiSelectMode || isCheckboxHit;
      if (isMultiGesture) {
        // 在 mousedown 当拍拦截 Shift/Ctrl 原生文字蓝底选区并即时完成勾选/连选（对齐 Windows 原生 ListView 手感，0 吞点击）
        // 直接点击复选框区域时独立切换勾选，绝不清空既有选区
        e.preventDefault();
        try {
          window.getSelection()?.removeAllRanges();
        } catch {
          // 忽略不可用环境
        }
        e.currentTarget.focus({ preventScroll: true });
        handledInMouseDownRef.current = item.id;
        suppressClickItemIdRef.current = null;
        applyItemSelection(item, idx, {
          shiftKey: e.shiftKey,
          ctrlKey: e.ctrlKey || (isCheckboxHit && !e.shiftKey),
          metaKey: e.metaKey,
        });
        return;
      }

      handledInMouseDownRef.current = null;
      if (e.detail >= 2) return;
      if (editingItemId !== null) return;
      if (target?.closest('input, textarea, select, a, [data-no-item-drag="true"]')) return;

      // 左键拖动移动距离 >= 5px 时触发 Win32 原生 OLE DoDragDrop（拖入任意输入框直接粘贴且保持面板不关闭）
      const useClientCoords =
        e.screenX === 0 && e.screenY === 0 && (e.clientX !== 0 || e.clientY !== 0);
      const startX = useClientCoords ? e.clientX : e.screenX;
      const startY = useClientCoords ? e.clientY : e.screenY;
      const sawButtonsDown = e.buttons > 0;
      const hostEl = e.currentTarget;

      const releaseCapturedPointers = () => {
        const pidAttr = hostEl?.getAttribute('data-drag-pointer-id');
        if (pidAttr && typeof hostEl.releasePointerCapture === 'function') {
          const pid = Number(pidAttr);
          if (!Number.isNaN(pid)) {
            try {
              if (hostEl.hasPointerCapture?.(pid)) {
                hostEl.releasePointerCapture(pid);
              }
            } catch {
              // ignore pointer release race
            }
          }
          hostEl.removeAttribute('data-drag-pointer-id');
        }
      };

      const cleanup = () => {
        releaseCapturedPointers();
        window.removeEventListener('mousemove', onMove);
        window.removeEventListener('pointermove', onMove);
        window.removeEventListener('mouseup', cleanup);
        window.removeEventListener('pointerup', cleanup);
        window.removeEventListener('pointercancel', cleanup);
        window.removeEventListener('blur', cleanup);
      };
      const onMove = (moveEvt: MouseEvent) => {
        if (sawButtonsDown && (moveEvt.buttons & 1) === 0) {
          cleanup();
          return;
        }
        const curX = useClientCoords ? moveEvt.clientX : moveEvt.screenX;
        const curY = useClientCoords ? moveEvt.clientY : moveEvt.screenY;
        if (Math.hypot(curX - startX, curY - startY) >= 5) {
          cleanup();
          suppressClickItemIdRef.current = item.id;
          setDraggingItemId(item.id);
          void bridgeRequest('clipboard.startNativeDrag', { id: item.id }, { silent: true })
            .catch(() => {})
            .finally(() => {
              setDraggingItemId((cur) => (cur === item.id ? null : cur));
              window.setTimeout(() => {
                if (suppressClickItemIdRef.current === item.id) {
                  suppressClickItemIdRef.current = null;
                }
              }, 80);
            });
        }
      };

      window.addEventListener('mousemove', onMove);
      window.addEventListener('pointermove', onMove);
      window.addEventListener('mouseup', cleanup);
      window.addEventListener('pointerup', cleanup);
      window.addEventListener('pointercancel', cleanup);
      window.addEventListener('blur', cleanup);
    },
    [applyItemSelection, editingItemId, multiSelectMode],
  );

  const handleItemClick = useCallback(
    (item: ClipboardItemSummary, idx: number, e: ReactMouseEvent<HTMLButtonElement>) => {
      if (suppressClickItemIdRef.current === item.id) {
        suppressClickItemIdRef.current = null;
        e.preventDefault();
        return;
      }
      if (handledInMouseDownRef.current === item.id && e.detail > 0) {
        handledInMouseDownRef.current = null;
        return;
      }
      handledInMouseDownRef.current = null;
      const target = e.target as HTMLElement | null;
      const isCheckboxHit = Boolean(target?.closest('[data-clip-checkbox="true"]'));
      if (e.shiftKey || e.ctrlKey || e.metaKey || isCheckboxHit) {
        e.preventDefault();
      }
      applyItemSelection(item, idx, {
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey || (isCheckboxHit && !e.shiftKey),
        metaKey: e.metaKey,
      });
      if (
        singleClickPaste &&
        e.detail === 1 &&
        !multiSelectMode &&
        selectedIds.length === 0 &&
        !e.shiftKey &&
        !e.ctrlKey &&
        !e.metaKey &&
        !isCheckboxHit &&
        editingItemId === null
      ) {
        void handleActivate(item, plainTextByDefault, autoPasteEnabled);
      }
    },
    [
      applyItemSelection,
      autoPasteEnabled,
      editingItemId,
      handleActivate,
      multiSelectMode,
      plainTextByDefault,
      selectedIds.length,
      singleClickPaste,
    ],
  );

  const handleKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const activeEl = document.activeElement as HTMLElement | null;
    const activeTag = activeEl?.tagName;
    const isInSearchInput = activeEl === searchInputRef.current;
    const isTypingInEditor = activeTag === 'TEXTAREA' || (activeTag === 'INPUT' && !isInSearchInput);

    if (e.key === 'Escape') {
      e.preventDefault();
      if (editingItemId !== null) {
        setEditingItemId(null);
        return;
      }
      if (creatingGroup) {
        setCreatingGroup(false);
        return;
      }
      if (renamingGroupId) {
        setRenamingGroupId(null);
        return;
      }
      if (selectedIds.length > 0 || multiSelectMode) {
        clearMultiSelection();
        return;
      }
      void bridgeRequest('clipboard.hideWindow', undefined, { silent: true });
      return;
    }

    if (isTypingInEditor) {
      return;
    }

    // Ctrl+A：焦点不在非空搜索框时一键全选当前列表（搜索框有输入词时保留原生全选文本）
    if (
      (e.ctrlKey || e.metaKey) &&
      !e.altKey &&
      !e.shiftKey &&
      e.key.toLowerCase() === 'a' &&
      (!isInSearchInput || query.length === 0)
    ) {
      if (itemIds.length > 0) {
        e.preventDefault();
        setSelection((prev) => applyClipboardSelectAll(prev, itemIds));
      }
      return;
    }

    // Space：焦点不在输入框时快速勾选 / 取消当前焦点行
    if (e.key === ' ' && !isInSearchInput && !e.ctrlKey && !e.metaKey && !e.altKey) {
      if (itemIds.length > 0) {
        e.preventDefault();
        setSelection((prev) => applyClipboardToggleAtFocus(prev, itemIds));
      }
      return;
    }

    // Alt+1..9 随时秒贴前 9 条（Alt+Shift+1..9 纯文本秒贴），绝不与搜索输入数字冲突
    if (e.altKey && !e.ctrlKey && !e.metaKey && e.key >= '1' && e.key <= '9') {
      const slot = Number(e.key) - 1;
      const target = items[slot];
      if (target) {
        e.preventDefault();
        void handleActivate(target, e.shiftKey ? true : plainTextByDefault, autoPasteEnabled);
      }
      return;
    }

    // 非搜索输入态下直接按 1..9 快速选中对应行
    if (
      !e.altKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !isInSearchInput &&
      e.key >= '1' &&
      e.key <= '9'
    ) {
      const slot = Number(e.key) - 1;
      if (items[slot]) {
        e.preventDefault();
        setFocusIndexOnly(slot);
        scrollItemIntoView(slot);
      }
      return;
    }

    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (items.length === 0) return;
      const delta: -1 | 1 = e.key === 'ArrowDown' ? 1 : -1;
      if (e.shiftKey) {
        const nextIdx = Math.max(0, Math.min(items.length - 1, selectedIndex + delta));
        setSelection((prev) => applyClipboardShiftArrow(prev, itemIds, delta, multiSelectMode));
        scrollItemIntoView(nextIdx);
        return;
      }
      const nextIdx = (selectedIndex + delta + items.length) % items.length;
      setFocusIndexOnly(nextIdx);
      scrollItemIntoView(nextIdx);
      return;
    }
    if (e.key === 'Enter') {
      e.preventDefault();
      if (selectedIds.length >= 2) {
        void handleBatchMergePaste();
        return;
      }
      if (selectedItem) {
        void handleActivate(selectedItem, e.shiftKey ? true : plainTextByDefault, autoPasteEnabled);
      }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'p' && selectedItem) {
      e.preventDefault();
      void handleTogglePin(selectedItem);
      return;
    }
    if (!isInSearchInput && !e.ctrlKey && !e.metaKey && !e.altKey && e.key.toLowerCase() === 'q' && selectedIds.length > 0) {
      e.preventDefault();
      void handleBatchEnqueueQueue(false);
      return;
    }
    if (e.key === 'Delete' && (!isInSearchInput || (query.length === 0 && selectedIds.length > 0))) {
      e.preventDefault();
      if (selectedIds.length > 0) {
        void handleBatchDelete();
      } else if (selectedItem) {
        void handleDelete(selectedItem);
      }
    }
  };

  // 无焦点悬浮态下接收底层 KeyboardHook 转发的键盘导航（↑/↓/PageUp/PageDown/Enter/Esc/Ctrl+F/Alt+1..9），
  // 全程无需激活剪贴板宿主窗即可零失焦浏览并粘贴到资源管理器/IDE 重命名输入框中。
  useBridgeEvent('clipboard:navKey', (rawData) => {
    const data =
      rawData && typeof rawData === 'object'
        ? (rawData as { key?: string; shift?: boolean; digit?: number })
        : null;
    const navKey = data?.key;
    if (!navKey) return;
    const shift = Boolean(data?.shift);

    if (navKey === 'FocusSearch') {
      requestAnimationFrame(() => {
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      });
      return;
    }

    if (navKey === 'Escape') {
      if (editingItemId !== null) {
        setEditingItemId(null);
        return;
      }
      if (creatingGroup) {
        setCreatingGroup(false);
        return;
      }
      if (renamingGroupId) {
        setRenamingGroupId(null);
        return;
      }
      if (selectedIds.length > 0 || multiSelectMode) {
        clearMultiSelection();
        return;
      }
      void bridgeRequest('clipboard.hideWindow', undefined, { silent: true });
      return;
    }

    if (navKey === 'ArrowDown' || navKey === 'ArrowUp') {
      if (items.length === 0) return;
      const delta: -1 | 1 = navKey === 'ArrowDown' ? 1 : -1;
      if (shift) {
        const nextIdx = Math.max(0, Math.min(items.length - 1, selectedIndex + delta));
        setSelection((prev) => applyClipboardShiftArrow(prev, itemIds, delta, multiSelectMode));
        scrollItemIntoView(nextIdx);
        return;
      }
      const nextIdx = (selectedIndex + delta + items.length) % items.length;
      setFocusIndexOnly(nextIdx);
      scrollItemIntoView(nextIdx);
      return;
    }

    if (navKey === 'PageDown' || navKey === 'PageUp') {
      if (items.length === 0) return;
      const delta = navKey === 'PageDown' ? 6 : -6;
      const nextIdx = Math.max(0, Math.min(items.length - 1, selectedIndex + delta));
      setFocusIndexOnly(nextIdx);
      scrollItemIntoView(nextIdx);
      return;
    }

    if (navKey === 'Enter') {
      if (selectedIds.length >= 2) {
        void handleBatchMergePaste();
        return;
      }
      if (selectedItem) {
        void handleActivate(selectedItem, shift ? true : plainTextByDefault, autoPasteEnabled);
      }
      return;
    }

    if (navKey === 'AltDigit' && typeof data?.digit === 'number' && data.digit >= 1 && data.digit <= 9) {
      const target = items[data.digit - 1];
      if (target) {
        void handleActivate(target, shift ? true : plainTextByDefault, autoPasteEnabled);
      }
    }
  });

  const filters: ReadonlyArray<{ id: FilterKind; label: string }> = [
    { id: 'all', label: t('clipboard.filterAll', 'All') },
    { id: 'pinned', label: t('clipboard.filterPinned', 'Pinned') },
    { id: 'text', label: t('clipboard.filterText', 'Text') },
    { id: 'image', label: t('clipboard.filterImage', 'Images') },
    { id: 'files', label: t('clipboard.filterFiles', 'Files') },
    { id: 'color', label: t('clipboard.filterColor', 'Colors') },
  ];

  const groupNameById = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of groups) map.set(g.id, g.name);
    return map;
  }, [groups]);

  const renderKindIcon = (kind: ClipboardItemSummary['kind']) => {
    switch (kind) {
      case 'image':
        return <ImageIcon size={14} strokeWidth={2.2} aria-hidden="true" />;
      case 'files':
        return <FolderOpen size={14} strokeWidth={2.2} aria-hidden="true" />;
      case 'color':
        return <Palette size={14} strokeWidth={2.2} aria-hidden="true" />;
      default:
        return <FileText size={14} strokeWidth={2.2} aria-hidden="true" />;
    }
  };

  const showCheckboxes = multiSelectMode || selectedIds.length > 0;
  const hasAnyPinned = pinnedCount > 0 || items.some((it) => it.pinned);
  const showHidePinnedToggle = filterKind !== 'pinned' && (hidePinnedInOtherCategories || hasAnyPinned);

  return (
    <div
      className={`clip-popup${windowMaximized ? ' clip-popup--maximized' : ''}${boundsLocked ? ' clip-popup--locked' : ''}`}
      onKeyDown={handleKeyDown}
    >
      {!windowMaximized && !boundsLocked && (
        <>
          <div className="clip-popup__resize-edge clip-popup__resize-edge--n" onMouseDown={handleStartResize('n')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--s" onMouseDown={handleStartResize('s')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--e" onMouseDown={handleStartResize('e')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--w" onMouseDown={handleStartResize('w')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--nw" onMouseDown={handleStartResize('nw')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--ne" onMouseDown={handleStartResize('ne')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--sw" onMouseDown={handleStartResize('sw')} aria-hidden="true" />
          <div className="clip-popup__resize-edge clip-popup__resize-edge--se" onMouseDown={handleStartResize('se')} aria-hidden="true" />
        </>
      )}

      <header
        className="clip-popup__header"
        onMouseDown={handleHeaderMouseDown}
        onDoubleClick={handleHeaderDoubleClick}
      >
        <div className="clip-popup__drag-handle">
          <ClipboardList size={18} strokeWidth={2.2} aria-hidden="true" />
          <span>{t('clipboard.popupTitle', 'Clipboard')}</span>
        </div>

        <div className="clip-popup__search-wrap">
          <Search size={15} strokeWidth={2.2} className="clip-popup__search-icon" aria-hidden="true" />
          <input
            ref={searchInputRef}
            type="text"
            className="clip-popup__search-input"
            value={query}
            onMouseDown={requestInteractiveFocus}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('clipboard.searchPlaceholder', 'Search history, color, path or source app...')}
            aria-label={t('clipboard.searchPlaceholder', 'Search history, color, path or source app...')}
          />
          {query.length > 0 && (
            <button
              type="button"
              className="clip-popup__search-clear"
              onClick={() => setQuery('')}
              aria-label={t('clipboard.clearSearch', 'Clear search')}
            >
              <X size={14} aria-hidden="true" />
            </button>
          )}
        </div>

        <div className="clip-popup__win-controls">
          <button
            type="button"
            className={`clip-popup__win-btn${fixedPlacementLocked ? ' clip-popup__win-btn--pinned' : ''}`}
            onClick={() => void handleToggleFixedPlacement()}
            aria-pressed={fixedPlacementLocked}
            title={
              fixedPlacementLocked
                ? t('clipboard.unfixPlacement', 'Unfix panel position (follow active monitor)')
                : t('clipboard.fixPlacement', 'Fix current position and size')
            }
            aria-label={
              fixedPlacementLocked
                ? t('clipboard.unfixPlacement', 'Unfix panel position (follow active monitor)')
                : t('clipboard.fixPlacement', 'Fix current position and size')
            }
          >
            <LocateFixed size={15} strokeWidth={fixedPlacementLocked ? 2.3 : 2} aria-hidden="true" />
          </button>

          <button
            type="button"
            className={`clip-popup__win-btn${windowPinned ? ' clip-popup__win-btn--pinned' : ''}`}
            onClick={() => void handleToggleWindowPin()}
            aria-pressed={windowPinned}
            title={
              windowPinned
                ? t('clipboard.unpinWindow', 'Unpin window (auto-hide on blur)')
                : t('clipboard.pinWindow', 'Keep window on top')
            }
            aria-label={
              windowPinned
                ? t('clipboard.unpinWindow', 'Unpin window (auto-hide on blur)')
                : t('clipboard.pinWindow', 'Keep window on top')
            }
          >
            <Pin size={15} strokeWidth={windowPinned ? 2.3 : 2} aria-hidden="true" />
          </button>

          <button
            type="button"
            className="clip-popup__win-btn"
            onClick={() => void handleToggleWindowMaximize()}
            title={
              windowMaximized
                ? t('clipboard.restoreWindow', 'Restore window size')
                : t('clipboard.maximizeWindow', 'Maximize window')
            }
            aria-label={
              windowMaximized
                ? t('clipboard.restoreWindow', 'Restore window size')
                : t('clipboard.maximizeWindow', 'Maximize window')
            }
          >
            {windowMaximized ? <Minimize2 size={15} strokeWidth={2} aria-hidden="true" /> : <Maximize2 size={15} strokeWidth={2} aria-hidden="true" />}
          </button>

          <button
            type="button"
            className="clip-popup__win-btn clip-popup__win-btn--close"
            onClick={() => void bridgeRequest('clipboard.hideWindow', undefined, { silent: true })}
            title={t('clipboard.closeWindow', 'Close')}
            aria-label={t('clipboard.closeWindow', 'Close')}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className="clip-popup__filters" onMouseDown={handleHeaderMouseDown}>
        <div className="clip-popup__filter-pills" role="tablist" aria-label={t('clipboard.filterBarAria', 'Clipboard categories')}>
          {filters.map((f) => (
            <button
              key={f.id}
              type="button"
              role="tab"
              aria-selected={filterKind === f.id}
              className={`clip-popup__pill${filterKind === f.id ? ' clip-popup__pill--active' : ''}`}
              onClick={() => {
                setFilterKind(f.id);
                setFocusIndexOnly(0);
              }}
            >
              <span>{f.label}</span>
            </button>
          ))}
        </div>

        <div className="clip-popup__filter-right">
          {showHidePinnedToggle && (
            <button
              type="button"
              className={`clip-popup__pill${hidePinnedInOtherCategories ? ' clip-popup__pill--active' : ''}`}
              aria-pressed={hidePinnedInOtherCategories}
              onClick={() => void handleToggleHidePinned()}
              title={
                hidePinnedInOtherCategories
                  ? t('clipboard.showPinnedTip', 'Show pinned items in this category again')
                  : t('clipboard.hidePinnedTip', 'Hide pinned items from other categories (view them in Pinned tab)')
              }
            >
              {hidePinnedInOtherCategories ? (
                <Pin size={14} aria-hidden="true" />
              ) : (
                <PinOff size={14} aria-hidden="true" />
              )}
              <span>
                {hidePinnedInOtherCategories
                  ? t('clipboard.showPinnedBtn', 'Show Pinned')
                  : t('clipboard.hidePinnedBtn', 'Hide Pinned')}
              </span>
            </button>
          )}
          <button
            type="button"
            data-testid="clip-queue-record-btn"
            className={`clip-popup__pill${queueState.recording ? ' clip-popup__pill--recording' : queueState.active ? ' clip-popup__pill--active' : ''}`}
            aria-pressed={queueState.recording}
            onClick={() => void handleToggleQueueRecord()}
            title={
              queueState.recording
                ? t('clipboard.queueStopRecordTip', {
                    hotkey: pasteQueueRecordHotkey || 'Alt+Shift+Q',
                    defaultValue: `Stop recording copies into paste queue (${pasteQueueRecordHotkey || 'Alt+Shift+Q'})`,
                  })
                : t('clipboard.queueStartRecordTip', {
                    hotkey: pasteQueueRecordHotkey || 'Alt+Shift+Q',
                    defaultValue: `Start recording consecutive Ctrl+C into paste queue (${pasteQueueRecordHotkey || 'Alt+Shift+Q'})`,
                  })
            }
          >
            <CircleDot size={14} aria-hidden="true" />
            <span>
              {queueState.recording
                ? t('clipboard.queueRecordingBtn', {
                    count: queueState.totalCount,
                    defaultValue: `Recording (${queueState.totalCount})`,
                  })
                : t('clipboard.queueBtn', 'Queue')}
            </span>
          </button>
          <button
            type="button"
            className={`clip-popup__pill${showCheckboxes ? ' clip-popup__pill--active' : ''}`}
            aria-pressed={showCheckboxes}
            onClick={() => {
              if (showCheckboxes) {
                clearMultiSelection();
              } else {
                setMultiSelectMode(true);
              }
            }}
            title={t('clipboard.multiSelectTip', 'Toggle multi-select mode (or Ctrl/Shift+Click)')}
          >
            <ListChecks size={14} aria-hidden="true" />
            <span>{t('clipboard.multiSelectBtn', 'Select')}</span>
          </button>
          <span className="clip-popup__count-badge">
            {t('clipboard.totalCountBadge', { count: totalCount, defaultValue: `${totalCount} items` })}
          </span>
        </div>
      </div>

      {/* 自定义收藏分组栏 */}
      <div className="clip-popup__groups-bar" onMouseDown={handleHeaderMouseDown}>
        <button
          type="button"
          className={`clip-popup__group-chip${activeGroupId === '' ? ' clip-popup__group-chip--active' : ''}`}
          onClick={() => {
            setActiveGroupId('');
            setFocusIndexOnly(0);
          }}
        >
          <Folder size={13} aria-hidden="true" />
          <span>{t('clipboard.groupAll', 'All Groups')}</span>
        </button>

        {groups.map((grp) => (
          <div
            key={grp.id}
            className={`clip-popup__group-chip-wrap${activeGroupId === grp.id ? ' clip-popup__group-chip-wrap--active' : ''}`}
          >
            {renamingGroupId === grp.id ? (
              <input
                type="text"
                className="clip-popup__group-inline-input"
                value={renameGroupDraft}
                onMouseDown={requestInteractiveFocus}
                onChange={(e) => setRenameGroupDraft(e.target.value)}
                onBlur={() => void handleRenameGroupSubmit()}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleRenameGroupSubmit();
                  } else if (e.key === 'Escape') {
                    e.preventDefault();
                    setRenamingGroupId(null);
                  }
                }}
                autoFocus
                aria-label={t('clipboard.renameGroupAria', 'Rename collection group')}
              />
            ) : (
              <>
                <button
                  type="button"
                  className={`clip-popup__group-chip${activeGroupId === grp.id ? ' clip-popup__group-chip--active' : ''}`}
                  onClick={() => {
                    setActiveGroupId(grp.id);
                    setFocusIndexOnly(0);
                  }}
                >
                  <Folder size={13} aria-hidden="true" />
                  <span>{grp.name}</span>
                  <span className="clip-popup__group-count">{grp.count}</span>
                </button>
                {activeGroupId === grp.id && (
                  <span className="clip-popup__group-mini-actions">
                    <button
                      type="button"
                      className="clip-popup__group-mini-btn"
                      onClick={() => {
                        requestInteractiveFocus();
                        setRenamingGroupId(grp.id);
                        setRenameGroupDraft(grp.name);
                      }}
                      title={t('clipboard.renameGroup', 'Rename group')}
                      aria-label={t('clipboard.renameGroup', 'Rename group')}
                    >
                      <Pencil size={12} aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      className="clip-popup__group-mini-btn clip-popup__group-mini-btn--danger"
                      onClick={() => void handleDeleteGroup(grp.id)}
                      title={t('clipboard.deleteGroup', 'Delete group (items are kept)')}
                      aria-label={t('clipboard.deleteGroup', 'Delete group (items are kept)')}
                    >
                      <X size={12} aria-hidden="true" />
                    </button>
                  </span>
                )}
              </>
            )}
          </div>
        ))}

        {creatingGroup ? (
          <div className="clip-popup__group-create-box">
            <input
              ref={newGroupInputRef}
              type="text"
              className="clip-popup__group-inline-input"
              value={newGroupName}
              onMouseDown={requestInteractiveFocus}
              onChange={(e) => setNewGroupName(e.target.value)}
              placeholder={t('clipboard.newGroupPlaceholder', 'Group name...')}
              aria-label={t('clipboard.newGroupPlaceholder', 'Group name...')}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  void handleCreateGroupSubmit();
                } else if (e.key === 'Escape') {
                  e.preventDefault();
                  setCreatingGroup(false);
                  setNewGroupName('');
                }
              }}
              autoFocus
            />
            <button
              type="button"
              className="clip-popup__group-mini-btn"
              onClick={() => void handleCreateGroupSubmit()}
              aria-label={t('clipboard.confirmCreateGroup', 'Create group')}
            >
              <Check size={13} aria-hidden="true" />
            </button>
          </div>
        ) : (
          <button
            type="button"
            className="clip-popup__group-add-btn"
            onClick={() => {
              requestInteractiveFocus();
              setCreatingGroup(true);
              setNewGroupName('');
              requestAnimationFrame(() => newGroupInputRef.current?.focus());
            }}
          >
            <FolderPlus size={13} aria-hidden="true" />
            <span>{t('clipboard.newGroupBtn', 'New Group')}</span>
          </button>
        )}
      </div>

      {/* 粘贴队列实时控制条（录制中或队列非空时展示） */}
      {queueState.active && (
        <div
          className="clip-popup__queue-bar"
          data-testid="clip-paste-queue-bar"
          role="region"
          aria-label={t('clipboard.queueBarAria', 'Paste queue controls')}
        >
          <div className="clip-popup__queue-top">
            <div className="clip-popup__queue-summary">
              <span
                className={`clip-popup__queue-status-pill${queueState.recording ? ' clip-popup__queue-status-pill--rec' : ''}`}
              >
                <ListOrdered size={13} aria-hidden="true" />
                <span>
                  {queueState.recording
                    ? t('clipboard.queueStatusRecording', {
                        count: queueState.totalCount,
                        defaultValue: `REC · ${queueState.totalCount}`,
                      })
                    : t('clipboard.queueStatusProgress', {
                        current: queueState.totalCount > 0 ? Math.min(queueState.currentIndex + 1, queueState.totalCount) : 0,
                        total: queueState.totalCount,
                        defaultValue: `Queue ${queueState.totalCount > 0 ? Math.min(queueState.currentIndex + 1, queueState.totalCount) : 0}/${queueState.totalCount}`,
                      })}
                </span>
              </span>
              <span className="clip-popup__queue-hint-text">
                {pasteQueueHijackCtrlV
                  ? t('clipboard.queueModeHijackHint', {
                      hotkey: pasteQueuePasteHotkey || 'Alt+Q',
                      defaultValue: `Ctrl+V / ${pasteQueuePasteHotkey || 'Alt+Q'} next · Esc restores normal Ctrl+V`,
                    })
                  : t('clipboard.queueModeSafeHint', {
                      hotkey: pasteQueuePasteHotkey || 'Alt+Q',
                      defaultValue: `${pasteQueuePasteHotkey || 'Alt+Q'} paste next · Ctrl+V stays normal`,
                    })}
              </span>
            </div>

            <div className="clip-popup__queue-actions">
              <button
                type="button"
                data-testid="queue-paste-next-btn"
                className="clip-popup__action-btn clip-popup__action-btn--primary"
                disabled={!queueState.hasPending}
                onClick={() => void handleQueuePasteNext()}
                title={t('clipboard.queuePasteNextTip', {
                  hotkey: pasteQueuePasteHotkey || 'Alt+Q',
                  defaultValue: `Paste next item (${pasteQueuePasteHotkey || 'Alt+Q'})`,
                })}
              >
                <Play size={13} aria-hidden="true" />
                <span>{t('clipboard.queuePasteNextBtn', 'Paste Next')}</span>
              </button>
              <button
                type="button"
                data-testid="queue-autofill-btn"
                className={`clip-popup__action-btn${queueState.autoFilling ? ' clip-popup__action-btn--danger' : ''}`}
                disabled={!queueState.hasPending && !queueState.autoFilling}
                onClick={() => void handleQueueAutoFillTab()}
                title={t('clipboard.queueAutoFillTip', 'Paste remaining items sequentially separated by Tab (Esc to stop)')}
              >
                {queueState.autoFilling ? (
                  <StopSquare size={13} aria-hidden="true" />
                ) : (
                  <ArrowRightToLine size={13} aria-hidden="true" />
                )}
                <span>
                  {queueState.autoFilling
                    ? t('clipboard.queueStopAutoFillBtn', 'Stop')
                    : t('clipboard.queueAutoFillBtn', 'Tab Fill')}
                </span>
              </button>
              <button
                type="button"
                data-testid="queue-skip-btn"
                className="clip-popup__action-btn"
                disabled={!queueState.hasPending}
                onClick={() => void handleQueueSkipNext()}
                title={t('clipboard.queueSkipTip', 'Skip current item')}
              >
                <SkipForward size={13} aria-hidden="true" />
                <span>{t('clipboard.queueSkipBtn', 'Skip')}</span>
              </button>
              <button
                type="button"
                data-testid="queue-loop-btn"
                className={`clip-popup__action-btn${queueState.loopMode ? ' clip-popup__action-btn--primary' : ''}`}
                aria-pressed={queueState.loopMode}
                onClick={() => void handleQueueToggleLoop()}
                title={t('clipboard.queueLoopTip', 'Loop back to first item after finishing')}
              >
                <Repeat size={13} aria-hidden="true" />
                <span>{t('clipboard.queueLoopBtn', 'Loop')}</span>
              </button>
              <button
                type="button"
                data-testid="queue-clear-btn"
                className="clip-popup__action-btn clip-popup__action-btn--danger"
                onClick={() => void handleQueueClear()}
                title={t('clipboard.queueClearTip', 'Clear and exit paste queue')}
              >
                <X size={13} aria-hidden="true" />
                <span>{t('clipboard.queueClearBtn', 'Clear')}</span>
              </button>
            </div>
          </div>

          {queueState.items.length > 0 && (
            <div className="clip-popup__queue-chips" role="list" aria-label={t('clipboard.queueItemsAria', 'Queued items')}>
              {queueState.items.map((qi) => (
                <div
                  key={qi.queueItemId}
                  role="listitem"
                  className={`clip-popup__queue-chip${qi.isCurrent ? ' clip-popup__queue-chip--current' : ''}${qi.isDone ? ' clip-popup__queue-chip--done' : ''}`}
                >
                  <button
                    type="button"
                    className="clip-popup__queue-chip-main"
                    onClick={() => void handleQueueJumpTo(qi.index)}
                    title={qi.preview}
                  >
                    <span className="clip-popup__queue-chip-idx">{qi.index + 1}</span>
                    <span className="clip-popup__queue-chip-text">{qi.preview}</span>
                  </button>
                  <button
                    type="button"
                    className="clip-popup__queue-chip-del"
                    onClick={() => void handleQueueRemoveItem(qi.queueItemId)}
                    aria-label={t('clipboard.queueRemoveItemAria', 'Remove item from queue')}
                  >
                    <X size={11} aria-hidden="true" />
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {/* 批量操作工具条（勾选 >= 1 条时展开） */}
      {selectedIds.length > 0 && (
        <div className="clip-popup__batch-bar" role="region" aria-label={t('clipboard.batchBarAria', 'Batch actions')}>
          <div className="clip-popup__batch-info">
            <span className="clip-popup__batch-count">
              {t('clipboard.selectedCount', { count: selectedIds.length, defaultValue: `${selectedIds.length} selected` })}
            </span>
            <button
              type="button"
              className="clip-popup__batch-link"
              onClick={() => setSelection((prev) => applyClipboardSelectAll(prev, itemIds))}
            >
              {t('clipboard.selectAll', 'Select All')}
            </button>
            <button
              type="button"
              className="clip-popup__batch-link"
              onClick={clearMultiSelection}
            >
              {t('clipboard.clearSelection', 'Clear')}
            </button>
          </div>

          <div className="clip-popup__batch-actions">
            <button
              type="button"
              data-testid="batch-enqueue-queue-btn"
              className="clip-popup__action-btn clip-popup__action-btn--primary"
              onClick={() => void handleBatchEnqueueQueue(false)}
              title={t('clipboard.batchQueueTip', {
                hotkey: pasteQueuePasteHotkey || 'Alt+Q',
                defaultValue: `Load selected items in order into Paste Queue (then press ${pasteQueuePasteHotkey || 'Alt+Q'} to paste one by one)`,
              })}
            >
              <ListOrdered size={14} aria-hidden="true" />
              <span>{t('clipboard.batchPasteQueue', 'Paste Queue (Q)')}</span>
            </button>

            {selectedTextableCount >= 1 && (
              <div className="clip-popup__merge-control">
                <select
                  className="clip-popup__compact-select"
                  value={mergeSeparator}
                  onMouseDown={requestInteractiveFocus}
                  onChange={(e) => setMergeSeparator(e.target.value as MergeSeparator)}
                  aria-label={t('clipboard.mergeSeparatorAria', 'Merge separator')}
                >
                  <option value={'\n'}>{t('clipboard.sepNewline', 'Newline')}</option>
                  <option value={'\n\n'}>{t('clipboard.sepBlankLine', 'Blank Line')}</option>
                  <option value={' '}>{t('clipboard.sepSpace', 'Space')}</option>
                </select>
                <button
                  type="button"
                  className="clip-popup__action-btn clip-popup__action-btn--primary"
                  onClick={() => void handleBatchMergePaste()}
                >
                  <Layers size={14} aria-hidden="true" />
                  <span>{t('clipboard.batchMergePaste', 'Merge Paste')}</span>
                </button>
              </div>
            )}

            {groups.length > 0 && (
              <select
                className="clip-popup__compact-select"
                value=""
                onMouseDown={requestInteractiveFocus}
                onChange={(e) => {
                  const val = e.target.value;
                  if (val === '__ungroup__') {
                    void handleAssignGroup(selectedIds, '');
                  } else if (val) {
                    void handleAssignGroup(selectedIds, val);
                  }
                }}
                aria-label={t('clipboard.batchMoveGroupAria', 'Move selected items to group')}
              >
                <option value="" disabled>
                  {t('clipboard.batchMoveToGroup', 'Move to Group...')}
                </option>
                <option value="__ungroup__">{t('clipboard.groupNone', 'No Group')}</option>
                {groups.map((g) => (
                  <option key={g.id} value={g.id}>
                    {g.name}
                  </option>
                ))}
              </select>
            )}

            <button
              type="button"
              className="clip-popup__action-btn clip-popup__action-btn--danger"
              onClick={() => void handleBatchDelete()}
            >
              <Trash2 size={14} aria-hidden="true" />
              <span>{t('clipboard.batchDelete', { count: selectedIds.length, defaultValue: `Delete (${selectedIds.length})` })}</span>
            </button>
          </div>
        </div>
      )}

      <main className="clip-popup__body">
        <section className="clip-popup__list" role="listbox" aria-label={t('clipboard.listAria', 'Clipboard history list')}>
          {items.length === 0 ? (
            <div className="clip-popup__empty">
              <ClipboardList size={28} strokeWidth={1.8} aria-hidden="true" />
              <span>
                {loading
                  ? t('clipboard.loading', 'Loading...')
                  : t('clipboard.emptyHint', 'No matching clipboard entries yet. Copy text, images, or files to record automatically.')}
              </span>
            </div>
          ) : (
            items.map((item, idx) => {
              const isChecked = selectedIdSet.has(item.id);
              const orderBadge = isChecked ? selectedIds.indexOf(item.id) + 1 : 0;
              const queuedPos = queuedPositionByHistoryId.get(item.id) ?? 0;
              const groupLabel = item.groupId ? groupNameById.get(item.groupId) : undefined;
              return (
                <button
                  key={item.id}
                  ref={(node) => {
                    if (node) {
                      itemBtnRefs.current.set(item.id, node);
                    } else {
                      itemBtnRefs.current.delete(item.id);
                    }
                  }}
                  type="button"
                  role="option"
                  draggable={false}
                  aria-selected={idx === selectedIndex || isChecked}
                  data-clip-id={item.id}
                  title={t('clipboard.dragItemTip', 'Drag to any input field or app to paste')}
                  className={`clip-popup__item${idx === selectedIndex ? ' clip-popup__item--selected' : ''}${isChecked ? ' clip-popup__item--checked' : ''}${draggingItemId === item.id ? ' clip-popup__item--dragging' : ''}`}
                  onPointerDown={(e) => {
                    if (
                      e.button === 0 &&
                      !multiSelectMode &&
                      !e.ctrlKey &&
                      !e.metaKey &&
                      !e.shiftKey &&
                      editingItemId === null &&
                      !(e.target as HTMLElement | null)?.closest('input, textarea, select, a, [data-no-item-drag="true"]')
                    ) {
                      try {
                        e.currentTarget.setPointerCapture?.(e.pointerId);
                        e.currentTarget.setAttribute('data-drag-pointer-id', String(e.pointerId));
                      } catch {
                        // ignore unsupported synthetic pointer events in tests
                      }
                    }
                  }}
                  onMouseDown={(e) => handleItemMouseDown(item, idx, e)}
                  onClick={(e) => handleItemClick(item, idx, e)}
                  onDoubleClick={() => {
                    if (
                      !singleClickPaste &&
                      !multiSelectMode &&
                      selectedIds.length === 0 &&
                      suppressClickItemIdRef.current !== item.id
                    ) {
                      void handleActivate(item, plainTextByDefault, autoPasteEnabled);
                    }
                  }}
                >
                  <div className="clip-popup__item-top">
                    <span className="clip-popup__item-kind">
                      {showCheckboxes ? (
                        <span
                          className="clip-popup__check-indicator"
                          data-clip-checkbox="true"
                          data-no-item-drag="true"
                          aria-hidden="true"
                        >
                          {isChecked ? <CheckSquare size={15} strokeWidth={2.2} /> : <Square size={15} strokeWidth={2} />}
                          {orderBadge > 0 && <span className="clip-popup__order-num">{orderBadge}</span>}
                        </span>
                      ) : idx < 9 ? (
                        <span
                          className="clip-popup__slot-badge"
                          title={t('clipboard.quickSlotTip', { slot: idx + 1, defaultValue: `Alt+${idx + 1} to paste directly` })}
                        >
                          {idx + 1}
                        </span>
                      ) : null}
                      {renderKindIcon(item.kind)}
                      {renderSourceAppBadge(item.sourceApp)}
                      {item.hasRichText && (
                        <span className="clip-popup__rich-pill" title={t('clipboard.richTextTooltip', 'Preserves rich HTML/RTF formatting')}>
                          <Sparkles size={11} aria-hidden="true" />
                          <span>{t('clipboard.richTextBadge', 'Rich')}</span>
                        </span>
                      )}
                      {groupLabel && <span className="clip-popup__group-tag">{groupLabel}</span>}
                    </span>
                    <span className="clip-popup__item-badges">
                      {queuedPos > 0 && (
                        <span
                          className="clip-popup__queued-pill"
                          title={t('clipboard.queuedPosTip', { pos: queuedPos, defaultValue: `Next #${queuedPos} in Paste Queue` })}
                        >
                          {`Q${queuedPos}`}
                        </span>
                      )}
                      {item.copyCount > 1 && <CodeBadge>{`x${item.copyCount}`}</CodeBadge>}
                      {item.pinned && <Pin size={13} strokeWidth={2.4} className="clip-popup__pin-dot" aria-hidden="true" />}
                      <GripVertical size={13} strokeWidth={2} className="clip-popup__item-drag-grip" aria-hidden="true" />
                    </span>
                  </div>

                  <div className="clip-popup__item-preview">
                    {item.kind === 'color' && item.colorHex && (
                      <span
                        className="clip-popup__color-swatch"
                        style={{ backgroundColor: item.colorHex }}
                        aria-hidden="true"
                      />
                    )}
                    {item.kind === 'image' && item.imageFile && (
                      <img
                        className="clip-popup__thumb"
                        src={buildClipboardThumbUrl(item.imageFile, item.imageWidth, item.imageHeight)}
                        alt={item.preview}
                        loading="lazy"
                        decoding="async"
                        draggable={false}
                        onError={(e) => {
                          const img = e.currentTarget;
                          if (img.dataset.fallbackApplied === '1') return;
                          img.dataset.fallbackApplied = '1';
                          const fullUrl = buildClipboardBlobUrl(item.imageFile);
                          if (img.src !== fullUrl) {
                            img.src = fullUrl;
                          }
                        }}
                      />
                    )}
                    <span className="clip-popup__text-snippet">
                      {item.kind === 'color' ? `${item.colorHex}  ${item.preview}` : item.preview}
                    </span>
                  </div>

                  <div className="clip-popup__item-meta">
                    <span>
                      {item.kind === 'image'
                        ? `${item.imageWidth}x${item.imageHeight} · ${formatBytesCompact(item.byteSize)}`
                        : `${item.charCount} ${t('clipboard.charsUnit', 'chars')}`}
                    </span>
                    <span>{formatRelativeTime(item.updatedAt)}</span>
                  </div>
                </button>
              );
            })
          )}
        </section>

        <aside className="clip-popup__detail">
          {selectedItem ? (
            <>
              <div className="clip-popup__detail-meta-bar">
                <div className="clip-popup__detail-meta-left">
                  {renderSourceAppBadge(selectedItem.sourceApp)}
                  {selectedItem.hasRichText && (
                    <span className="clip-popup__rich-pill">
                      <Sparkles size={11} aria-hidden="true" />
                      <span>{t('clipboard.richTextPreserved', 'Rich Format')}</span>
                    </span>
                  )}
                </div>
                {groups.length > 0 && (
                  <select
                    className="clip-popup__compact-select"
                    value={selectedItem.groupId || ''}
                    onMouseDown={requestInteractiveFocus}
                    onChange={(e) => void handleAssignGroup([selectedItem.id], e.target.value)}
                    aria-label={t('clipboard.assignGroupAria', 'Assign entry to collection group')}
                  >
                    <option value="">{t('clipboard.groupNone', 'No Group')}</option>
                    {groups.map((g) => (
                      <option key={g.id} value={g.id}>
                        {g.name}
                      </option>
                    ))}
                  </select>
                )}
              </div>

              <div className="clip-popup__detail-body">
                {selectedItem.kind === 'image' && selectedItem.imageFile ? (
                  <div className="clip-popup__detail-image-wrap">
                    <img
                      className="clip-popup__detail-image"
                      src={buildClipboardBlobUrl(selectedItem.imageFile)}
                      alt={selectedItem.preview}
                      decoding="async"
                    />
                    <CodeBadge>
                      {`${selectedItem.imageWidth} x ${selectedItem.imageHeight} · ${formatBytesCompact(selectedItem.byteSize)}`}
                    </CodeBadge>
                  </div>
                ) : isEditingCurrent ? (
                  <textarea
                    ref={editTextareaRef}
                    className="clip-popup__detail-editor"
                    value={editDraft}
                    onMouseDown={requestInteractiveFocus}
                    onChange={(e) => setEditDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
                        e.preventDefault();
                        void handleSaveEditItem();
                      } else if (e.key === 'Escape') {
                        e.preventDefault();
                        setEditingItemId(null);
                      }
                    }}
                    aria-label={t('clipboard.editTextAria', 'Edit clipboard text')}
                  />
                ) : selectedItem.kind === 'color' && selectedItem.colorHex ? (
                  <div className="clip-popup__detail-color">
                    <div
                      className="clip-popup__detail-color-block"
                      style={{ backgroundColor: selectedItem.colorHex }}
                    />
                    <CodeBadge>{selectedItem.colorHex}</CodeBadge>
                  </div>
                ) : (
                  <pre className="clip-popup__detail-text">{detailText || selectedItem.preview}</pre>
                )}
              </div>

              <div className="clip-popup__detail-actions">
                {isEditingCurrent ? (
                  <>
                    <button
                      type="button"
                      className="clip-popup__action-btn clip-popup__action-btn--primary"
                      disabled={savingEdit || !editDraft.trim()}
                      onClick={() => void handleSaveEditItem()}
                    >
                      <Check size={14} aria-hidden="true" />
                      <span>{t('clipboard.actionSaveEdit', 'Save (Ctrl+Enter)')}</span>
                    </button>
                    <button
                      type="button"
                      className="clip-popup__action-btn"
                      onClick={() => setEditingItemId(null)}
                    >
                      <X size={14} aria-hidden="true" />
                      <span>{t('clipboard.actionCancelEdit', 'Cancel')}</span>
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className="clip-popup__action-btn clip-popup__action-btn--primary"
                      onClick={() => void handleActivate(selectedItem, plainTextByDefault, true)}
                    >
                      <CornerDownLeft size={14} aria-hidden="true" />
                      <span>{t('clipboard.actionPaste', 'Paste')}</span>
                    </button>

                    {selectedItem.hasRichText && (
                      <button
                        type="button"
                        className="clip-popup__action-btn"
                        onClick={() => void handleActivate(selectedItem, true, true)}
                      >
                        <FileText size={14} aria-hidden="true" />
                        <span>{t('clipboard.actionPastePlain', 'Plain Text')}</span>
                      </button>
                    )}

                    <button
                      type="button"
                      className="clip-popup__action-btn"
                      onClick={() => void handleActivate(selectedItem, plainTextByDefault, false)}
                    >
                      <Copy size={14} aria-hidden="true" />
                      <span>{t('clipboard.actionCopyOnly', 'Copy')}</span>
                    </button>

                    <button
                      type="button"
                      data-testid="detail-append-queue-btn"
                      className="clip-popup__action-btn"
                      onClick={() => void handleAppendSingleToQueue(selectedItem)}
                      title={t('clipboard.actionAddToQueueTip', 'Append this entry to the end of Paste Queue')}
                    >
                      <Plus size={14} aria-hidden="true" />
                      <span>{t('clipboard.actionAddToQueue', 'Queue')}</span>
                    </button>

                    {splitLineCount >= 2 && (
                      <button
                        type="button"
                        data-testid="detail-split-queue-btn"
                        className="clip-popup__action-btn"
                        onClick={() => void handleSplitLinesToQueue(selectedItem, detailText || selectedItem.preview)}
                        title={t('clipboard.actionSplitLinesQueueTip', {
                          count: splitLineCount,
                          defaultValue: `Split ${splitLineCount} non-empty lines into Paste Queue`,
                        })}
                      >
                        <Split size={14} aria-hidden="true" />
                        <span>
                          {t('clipboard.actionSplitLinesQueue', {
                            count: splitLineCount,
                            defaultValue: `Split ${splitLineCount} Lines`,
                          })}
                        </span>
                      </button>
                    )}

                    {(selectedItem.kind === 'text' || selectedItem.kind === 'color') && (
                      <button
                        type="button"
                        className="clip-popup__action-btn"
                        onClick={handleStartEditItem}
                      >
                        <Pencil size={14} aria-hidden="true" />
                        <span>{t('clipboard.actionEdit', 'Edit')}</span>
                      </button>
                    )}

                    {selectedItem.kind === 'image' && (
                      <>
                        <button
                          type="button"
                          className="clip-popup__action-btn"
                          onClick={() => void handlePinImageAction(selectedItem, {})}
                        >
                          <StickyNote size={14} aria-hidden="true" />
                          <span>
                            {pinPasteHotkey
                              ? t('clipboard.actionPinImageWithShortcut', 'Pin ({{shortcut}})', { shortcut: pinPasteHotkey })
                              : t('clipboard.actionPinImage', 'Pin')}
                          </span>
                        </button>
                        <button
                          type="button"
                          className="clip-popup__action-btn"
                          onClick={() => void handlePinImageAction(selectedItem, { autoOcr: true })}
                        >
                          <ScanText size={14} aria-hidden="true" />
                          <span>{t('clipboard.actionOcrImage', 'OCR')}</span>
                        </button>
                        <button
                          type="button"
                          className="clip-popup__action-btn"
                          onClick={() => void handlePinImageAction(selectedItem, { autoTranslate: true })}
                        >
                          <Languages size={14} aria-hidden="true" />
                          <span>{t('clipboard.actionTranslateImage', 'Translate')}</span>
                        </button>
                      </>
                    )}

                    <button
                      type="button"
                      className="clip-popup__action-btn"
                      onClick={() => void handleTogglePin(selectedItem)}
                    >
                      {selectedItem.pinned ? <PinOff size={14} aria-hidden="true" /> : <Pin size={14} aria-hidden="true" />}
                      <span>{selectedItem.pinned ? t('clipboard.actionUnpin', 'Unpin') : t('clipboard.actionPin', 'Pin')}</span>
                    </button>

                    {selectedIds.length > 0 ? (
                      <button
                        type="button"
                        data-testid="detail-batch-delete-btn"
                        className="clip-popup__action-btn clip-popup__action-btn--danger"
                        onClick={() => void handleBatchDelete()}
                      >
                        <Trash2 size={14} aria-hidden="true" />
                        <span>{t('clipboard.batchDelete', { count: selectedIds.length, defaultValue: `Delete (${selectedIds.length})` })}</span>
                      </button>
                    ) : (
                      <button
                        type="button"
                        data-testid="detail-delete-btn"
                        className="clip-popup__action-btn"
                        onClick={() => void handleDelete(selectedItem)}
                      >
                        <Trash2 size={14} aria-hidden="true" />
                        <span>{t('clipboard.actionDelete', 'Delete')}</span>
                      </button>
                    )}
                  </>
                )}
              </div>
            </>
          ) : (
            <div className="clip-popup__empty">
              <span>{t('clipboard.selectItemHint', 'Select an entry to preview')}</span>
            </div>
          )}
        </aside>
      </main>

      <footer className="clip-popup__footer">
        <div className="clip-popup__hints">
          <span className="clip-popup__hint">
            <CodeBadge>Alt+1..9</CodeBadge>
            <span>{t('clipboard.hintQuickPaste', 'Quick Paste')}</span>
          </span>
          <span className="clip-popup__hint">
            <CodeBadge>Enter</CodeBadge>
            <span>{t('clipboard.hintPaste', 'Paste')}</span>
          </span>
          <span className="clip-popup__hint">
            <CodeBadge>Shift+Enter</CodeBadge>
            <span>{t('clipboard.hintPlainText', 'Plain Text')}</span>
          </span>
          <span className="clip-popup__hint">
            <CodeBadge>Ctrl/Shift+Click</CodeBadge>
            <span>{t('clipboard.hintMultiSelect', 'Multi-Select')}</span>
          </span>
          <span className="clip-popup__hint">
            <CodeBadge>{t('clipboard.hintDragKey', 'Drag')}</CodeBadge>
            <span>{t('clipboard.hintDragPaste', 'Drop to Paste')}</span>
          </span>
          <span className="clip-popup__hint">
            <CodeBadge>Esc</CodeBadge>
            <span>{t('clipboard.hintClose', 'Close')}</span>
          </span>
        </div>
        <span>{t('clipboard.persistedBadge', 'Persisted Across Reboots')}</span>
      </footer>
    </div>
  );
};

export default ClipboardApp;
