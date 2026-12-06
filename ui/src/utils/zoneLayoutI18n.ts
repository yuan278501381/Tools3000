// ─────────────────────────────────────────────────────────────────────────────
// zoneLayoutI18n.ts — 内置 SnapZones 分屏模板名称实时国际化映射 (SSOT)
//
// 仅在模板 ID 与默认内置名称匹配（未被用户手动重命名）时返回当前语言译文，
// 保障用户自定义改名的布局永远保留原名。
// ─────────────────────────────────────────────────────────────────────────────

import type { TFunction } from 'i18next';
import type { SnapZoneLayout } from '../types/windowManager';

interface BuiltinTemplateMeta {
  readonly key: string;
  readonly fallback: string;
  readonly defaultNames: readonly string[];
}

const BUILTIN_TEMPLATE_MAP: Record<string, BuiltinTemplateMeta> = {
  template_none: {
    key: 'windowManager.templateNone',
    fallback: 'No layout',
    defaultNames: ['no layout', 'none', '\u65e0\u5e03\u5c40'],
  },
  template_focus: {
    key: 'windowManager.templateFocus',
    fallback: 'Focus',
    defaultNames: ['focus', '\u805a\u7126', '\u4e13\u6ce8'],
  },
  template_columns: {
    key: 'windowManager.templateColumns',
    fallback: 'Columns',
    defaultNames: ['columns', '\u5217\u5e03\u5c40', '\u591a\u5217'],
  },
  template_rows: {
    key: 'windowManager.templateRows',
    fallback: 'Rows',
    defaultNames: ['rows', '\u884c\u5e03\u5c40', '\u591a\u884c'],
  },
  template_grid: {
    key: 'windowManager.templateGrid',
    fallback: 'Grid',
    defaultNames: ['grid', '\u7f51\u683c', '\u7f51\u683c\u5e03\u5c40'],
  },
  template_priority_grid: {
    key: 'windowManager.templatePriorityGrid',
    fallback: 'Priority Grid',
    defaultNames: ['priority grid', '\u4f18\u5148\u7f51\u683c', '\u4e3b\u6b21\u7f51\u683c'],
  },
};

export function getLocalizedZoneLayoutNameById(
  id: string | undefined,
  rawName: string | undefined,
  t: TFunction,
): string {
  const safeName = (rawName ?? '').trim();
  const meta = id ? BUILTIN_TEMPLATE_MAP[id] : undefined;
  if (!meta) {
    return safeName || (id ?? '');
  }
  const lower = safeName.toLowerCase();
  if (!lower || meta.defaultNames.includes(lower)) {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    return t(meta.key as any, meta.fallback);
  }
  return safeName;
}

export function getLocalizedZoneLayoutName(
  layout: Pick<SnapZoneLayout, 'id' | 'name'>,
  t: TFunction,
): string {
  return getLocalizedZoneLayoutNameById(layout.id, layout.name, t);
}
