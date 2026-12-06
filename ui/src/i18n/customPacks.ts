/**
 * Tools3000 统一单文件自定义语言包 (.t3klang.json) 前端核心引擎与 IPC 传输层
 *
 * 架构原则：
 * 1. 严格按需动态加载（import.meta.glob('./locales/*.json')），绝不静态导入任何官方 JSON；
 * 2. 官方基线资源缓存 (baseResourceCache) 不可变，合并覆写永远在深克隆副本上进行，
 *    支持移除覆盖包后 0ms 无损还原官方原版；
 * 3. 同时兼容扁平点号键 ("common.save") 与嵌套对象 ({ common: { save } }) 覆写，
 *    并防御原型链污染键 (__proto__ / constructor / prototype)；
 * 4. 仅依赖无 React 副作用的 i18next 核心单例，与 initReactI18next 初始化物理隔离，
 *    确保任意业务组件与测试环境均可零耦合安全复用。
 */

import i18n from 'i18next';
import { bridgeRequest } from '../hooks/useBridge';
import {
  applyHtmlLanguageAttribute,
  findLanguageMeta,
  normalizeLanguagePreference,
  resolveI18nBundle,
  resolveOfficialLanguageCode,
  type CustomLanguagePreference,
  type I18nBundleCode,
  type LanguageDirection,
  type LanguagePreference,
} from './languages';

export type LocaleResource = Record<string, unknown>;

export interface CustomLanguagePackSummary {
  id: string;
  name: string;
  nativeName: string;
  dir: LanguageDirection;
  baseLocale: string;
  appVersion?: string;
  author?: string;
  fileName: string;
  fileSizeBytes: number;
  uiCount: number;
  nativeCount: number;
  isOfficialOverride: boolean;
  officialTag?: string;
}

export interface ListCustomPacksResult {
  success: boolean;
  directory?: string;
  activeCustomPackId?: string;
  packs?: CustomLanguagePackSummary[];
  error?: string;
}

export interface CustomPackPayloadResult {
  success: boolean;
  found: boolean;
  meta?: CustomLanguagePackSummary;
  ui?: Record<string, unknown>;
  error?: string;
}

export interface ExportLanguagePackParams {
  baseLang: string;
  mode: 'current' | 'template';
  uiEntries: Record<string, string>;
  customMeta?: {
    id?: string;
    name?: string;
    nativeName?: string;
    dir?: LanguageDirection;
    author?: string;
  };
}

export interface ExportLanguagePackResult {
  success: boolean;
  cancelled?: boolean;
  path?: string;
  uiCount?: number;
  nativeCount?: number;
  error?: string;
}

export interface ImportLanguagePackParams {
  activate?: boolean;
  rawJson?: string;
}

export interface ImportLanguagePackResult {
  success: boolean;
  cancelled?: boolean;
  pack?: CustomLanguagePackSummary;
  errors?: string[];
  warnings?: string[];
  error?: string;
}

export interface RemoveCustomPackResult {
  success: boolean;
  fallbackLanguage?: string;
  error?: string;
}

export interface ReloadCustomPacksResult {
  success: boolean;
  packs?: CustomLanguagePackSummary[];
  error?: string;
}

export interface OpenCustomPacksFolderResult {
  success: boolean;
  error?: string;
}

export interface PlaceholderMismatch {
  key: string;
  expected: string[];
  actual: string[];
}

export interface CachedCustomPackMeta {
  id: string;
  baseLocale: string;
  dir: LanguageDirection;
  nativeName: string;
  name?: string;
  isOfficialOverride?: boolean;
  officialTag?: string;
}

export interface ActiveLanguageOverlayState {
  bundleKey: string;
  baseBundle: I18nBundleCode;
  htmlLang: string;
  dir: LanguageDirection;
  nativeName: string;
  isCustomExtension: boolean;
  isOfficialOverride: boolean;
  pack?: CustomLanguagePackSummary;
}

export interface ApplyCustomLanguageOverlayOptions {
  bundleKey: string;
  baseBundle: I18nBundleCode;
  uiOverrides?: Record<string, unknown> | null;
  meta?: Partial<CustomLanguagePackSummary> & { id?: string };
  activate?: boolean;
}

export interface LanguageActivationResult {
  bundleKey: string;
  baseBundle: I18nBundleCode;
  htmlLang: string;
  dir: LanguageDirection;
  hasOverlay: boolean;
  pack?: CustomLanguagePackSummary;
}

export interface LoadAndActivateLanguageOptions {
  fetchOverlay?: boolean;
  forceRefresh?: boolean;
}

export const CUSTOM_LANG_PREFIX = 'custom:';
export const CUSTOM_LANG_PACKS_CHANGED_EVENT = 'tools3000:custom-lang-packs-changed';
export const CUSTOM_LANG_META_STORAGE_KEY = 'tools3000:custom-lang-meta';

const APPEARANCE_CHANNEL_NAME = 'tools3000_appearance';
const FORBIDDEN_OBJECT_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

// 16 语种全部拆分为独立按需加载 chunk：首屏仅读取当前有效单一语言包（0 冗余预加载）
const LOCALE_MODULES = import.meta.glob<{ default: LocaleResource }>('./locales/*.json');

// 不可变官方原始快照缓存：移除覆盖包或重新叠加时 0ms 直接从原始快照克隆还原
export const baseResourceCache = new Map<I18nBundleCode, LocaleResource>();
const localeInFlightLoads = new Map<I18nBundleCode, Promise<LocaleResource>>();

const activeOverlayByBundle = new Map<string, ActiveLanguageOverlayState>();
const activeMergedResourceByBundle = new Map<string, LocaleResource>();
let currentLanguagePreference: LanguagePreference = 'auto';
let activationSequence = 0;

export function getActiveMergedResource(bundleKey: string): LocaleResource | undefined {
  const cached = activeMergedResourceByBundle.get(bundleKey);
  return cached ? deepCloneLocaleTree(cached) : undefined;
}

function getLocaleLoader(bundle: I18nBundleCode): (() => Promise<{ default: LocaleResource }>) | undefined {
  return LOCALE_MODULES[`./locales/${bundle}.json`] ?? LOCALE_MODULES['./locales/en.json'];
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/**
 * 深拷贝语言资源对象树，彻底隔离官方不可变基线快照与运行期覆盖副本。
 */
export function deepCloneLocaleTree<T extends Record<string, unknown>>(source: T): T {
  const clone: Record<string, unknown> = {};
  for (const [key, val] of Object.entries(source)) {
    if (FORBIDDEN_OBJECT_KEYS.has(key)) continue;
    if (isPlainObject(val)) {
      clone[key] = deepCloneLocaleTree(val);
    } else if (Array.isArray(val)) {
      clone[key] = val.slice();
    } else {
      clone[key] = val;
    }
  }
  return clone as T;
}

/**
 * 按需动态加载官方原始语言包，并缓存不可变基线快照至 baseResourceCache。
 */
export function loadOfficialBaseBundle(rawLanguage: string): Promise<LocaleResource> {
  const bundle = resolveI18nBundle(rawLanguage);
  const cachedSnapshot = baseResourceCache.get(bundle);
  if (cachedSnapshot) {
    return Promise.resolve(cachedSnapshot);
  }
  const inFlight = localeInFlightLoads.get(bundle);
  if (inFlight) {
    return inFlight;
  }

  const loader = getLocaleLoader(bundle);
  if (!loader) {
    return Promise.reject(new Error(`Missing locale bundle: ${bundle}`));
  }

  const promise = loader()
    .then((mod) => {
      const snapshot = deepCloneLocaleTree(mod.default ?? {});
      baseResourceCache.set(bundle, snapshot);
      localeInFlightLoads.delete(bundle);
      return snapshot;
    })
    .catch((err) => {
      localeInFlightLoads.delete(bundle);
      if (bundle !== 'en') {
        return loadOfficialBaseBundle('en');
      }
      throw err;
    });

  localeInFlightLoads.set(bundle, promise);
  return promise;
}

/**
 * 按需加载官方基础语言包（返回安全深拷贝，永远不暴露 baseResourceCache 不可变原件）。
 */
export async function loadLocaleBundle(rawLanguage: string): Promise<LocaleResource> {
  const snapshot = await loadOfficialBaseBundle(rawLanguage);
  return deepCloneLocaleTree(snapshot);
}

export function clearOfficialBaseBundleCache(): void {
  baseResourceCache.clear();
  localeInFlightLoads.clear();
}

export function isCustomLanguagePreference(value: unknown): value is CustomLanguagePreference {
  if (typeof value !== 'string') return false;
  const trimmed = value.trim();
  return (
    trimmed.toLowerCase().startsWith(CUSTOM_LANG_PREFIX) &&
    trimmed.slice(CUSTOM_LANG_PREFIX.length).trim().length > 0
  );
}

export function extractCustomPackId(value: unknown): string | null {
  if (!isCustomLanguagePreference(value)) return null;
  const id = value.trim().slice(CUSTOM_LANG_PREFIX.length).trim();
  return id || null;
}

export function toCustomLanguagePreference(id: string): CustomLanguagePreference {
  const trimmed = id.trim();
  const stripped = trimmed.toLowerCase().startsWith(CUSTOM_LANG_PREFIX)
    ? trimmed.slice(CUSTOM_LANG_PREFIX.length).trim()
    : trimmed;
  return `${CUSTOM_LANG_PREFIX}${stripped}` as CustomLanguagePreference;
}

export function getCustomPackBadge(id: string): string {
  const primary = id.trim().split(/[-_]/)[0] || id.trim();
  const alpha = primary.replace(/[^a-zA-Z0-9]/g, '').toUpperCase();
  return (alpha.slice(0, 2) || 'CU').padEnd(2, ' ');
}

export function formatPackFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/**
 * 将嵌套 locale JSON 展平为按字典序排序的扁平键值表，供导出 .t3klang.json 使用。
 */
export function flattenLocaleTree(obj: unknown): Record<string, string> {
  const acc: Record<string, string> = {};

  const walk = (node: unknown, prefix: string): void => {
    if (!isPlainObject(node)) return;
    for (const [key, value] of Object.entries(node)) {
      if (FORBIDDEN_OBJECT_KEYS.has(key)) continue;
      const fullKey = prefix ? `${prefix}.${key}` : key;
      if (typeof value === 'string') {
        acc[fullKey] = value;
      } else if (isPlainObject(value)) {
        walk(value, fullKey);
      }
    }
  };

  walk(obj, '');

  const sorted: Record<string, string> = {};
  for (const key of Object.keys(acc).sort()) {
    sorted[key] = acc[key];
  }
  return sorted;
}

function extractNonEmptyOverrides(
  overrideObj: unknown,
  prefix = '',
  out: Record<string, string> = {},
): Record<string, string> {
  if (!isPlainObject(overrideObj)) return out;
  for (const [key, value] of Object.entries(overrideObj)) {
    if (FORBIDDEN_OBJECT_KEYS.has(key)) continue;
    const fullKey = prefix ? `${prefix}.${key}` : key;
    if (typeof value === 'string') {
      if (value.trim().length > 0) {
        out[fullKey] = value;
      }
    } else if (isPlainObject(value)) {
      extractNonEmptyOverrides(value, fullKey, out);
    }
  }
  return out;
}

function setNestedValue(target: Record<string, unknown>, dotKey: string, value: string): void {
  const parts = dotKey.split('.').filter(Boolean);
  if (parts.length === 0) return;
  for (const part of parts) {
    if (FORBIDDEN_OBJECT_KEYS.has(part)) return;
  }

  let cursor: Record<string, unknown> = target;
  for (let i = 0; i < parts.length - 1; i += 1) {
    const seg = parts[i];
    const next = cursor[seg];
    if (!isPlainObject(next)) {
      cursor[seg] = {};
    }
    cursor = cursor[seg] as Record<string, unknown>;
  }
  cursor[parts[parts.length - 1]] = value;
}

/**
 * 将自定义语言包的 ui 覆盖项（支持扁平 "common.save"、嵌套 { common: { save } } 或混合格式）
 * 不可变地合并到官方基线副本中：
 * - 仅覆盖非空字符串（忽略空串、纯空白与非字符串值）；
 * - 保留全部基线未覆盖键；
 * - 永远不污染 baseTree 原型或内部对象引用。
 */
export function mergeFlatOrNestedOverrides(
  baseTree: LocaleResource,
  overrideObj: unknown,
): LocaleResource {
  const merged = deepCloneLocaleTree(baseTree);
  const flatOverrides = extractNonEmptyOverrides(overrideObj);
  for (const [keyPath, value] of Object.entries(flatOverrides)) {
    setNestedValue(merged, keyPath, value);
  }
  return merged;
}

/**
 * 提取文本中的 i18next 双花括号插值变量名（按字母序归一化，允许翻译调整语序）。
 */
export function extractPlaceholders(text: string): string[] {
  const matches: string[] = [];
  const regex = /\{\{\s*([^}]+?)\s*\}\}/g;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(text)) !== null) {
    const token = match[1].trim();
    if (token) {
      matches.push(token);
    }
  }
  return matches.sort();
}

/**
 * 本地校验覆盖词条与基线词条之间的 {{param}} 占位符一致性。
 */
export function validateUiPlaceholdersLocally(
  baseFlat: Record<string, string>,
  overrideFlat: Record<string, string>,
): PlaceholderMismatch[] {
  const mismatches: PlaceholderMismatch[] = [];
  for (const [key, overrideValue] of Object.entries(overrideFlat)) {
    if (typeof overrideValue !== 'string' || overrideValue.trim().length === 0) continue;
    if (!Object.prototype.hasOwnProperty.call(baseFlat, key)) continue;
    const baseValue = baseFlat[key];
    const expected = extractPlaceholders(baseValue);
    const actual = extractPlaceholders(overrideValue);
    if (expected.join('\u0000') !== actual.join('\u0000')) {
      mismatches.push({ key, expected, actual });
    }
  }
  return mismatches.sort((a, b) => a.key.localeCompare(b.key));
}

/**
 * 按需动态加载目标官方语言包并展平为排序 Record<string, string>，供导出 .t3klang.json 使用。
 * 严禁静态导入 JSON，始终复用按需 chunk 懒加载管线。
 */
export async function collectBaseUiEntriesForExport(baseLangCode: string): Promise<Record<string, string>> {
  const baseTree = await loadOfficialBaseBundle(baseLangCode);
  return flattenLocaleTree(baseTree);
}

export function readCachedCustomPackMeta(): CachedCustomPackMeta | null {
  try {
    const raw = localStorage.getItem(CUSTOM_LANG_META_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<CachedCustomPackMeta> | null;
    if (!parsed || typeof parsed !== 'object' || typeof parsed.id !== 'string' || !parsed.id.trim()) {
      return null;
    }
    return {
      id: parsed.id.trim(),
      baseLocale: typeof parsed.baseLocale === 'string' && parsed.baseLocale.trim() ? parsed.baseLocale.trim() : 'en-US',
      dir: parsed.dir === 'rtl' ? 'rtl' : 'ltr',
      nativeName: typeof parsed.nativeName === 'string' && parsed.nativeName.trim() ? parsed.nativeName.trim() : parsed.id.trim(),
      name: typeof parsed.name === 'string' ? parsed.name : undefined,
      isOfficialOverride: Boolean(parsed.isOfficialOverride),
      officialTag: typeof parsed.officialTag === 'string' ? parsed.officialTag : undefined,
    };
  } catch {
    return null;
  }
}

export function writeCachedCustomPackMeta(meta: CachedCustomPackMeta | null): void {
  try {
    if (!meta) {
      localStorage.removeItem(CUSTOM_LANG_META_STORAGE_KEY);
      return;
    }
    localStorage.setItem(CUSTOM_LANG_META_STORAGE_KEY, JSON.stringify(meta));
  } catch {
    // 忽略受限存储异常
  }
}

export function hasNativeBridge(): boolean {
  return typeof window !== 'undefined' && Boolean(window.chrome?.webview);
}

// ── 运行期热覆盖引擎（不依赖 react-i18next 初始化副作用） ─────────────────────

export function getActiveOverlayState(bundleKey?: string | null): ActiveLanguageOverlayState | null {
  const key = bundleKey || (i18n.isInitialized ? (i18n.resolvedLanguage || i18n.language) : '');
  if (!key) return null;
  return activeOverlayByBundle.get(key) ?? null;
}

export function getExpectedLanguageDomState(
  preference?: unknown,
  explicitSystemLang?: unknown,
): { bundleKey: string; htmlLang: string; dir: LanguageDirection } {
  const normalized = normalizeLanguagePreference(preference);
  if (isCustomLanguagePreference(normalized)) {
    const existing = activeOverlayByBundle.get(normalized);
    if (existing) {
      return {
        bundleKey: existing.bundleKey,
        htmlLang: existing.htmlLang,
        dir: existing.dir,
      };
    }
    const cached = readCachedCustomPackMeta();
    const id = extractCustomPackId(normalized) ?? '';
    if (cached && cached.id === id) {
      return {
        bundleKey: normalized,
        htmlLang: cached.id,
        dir: cached.dir,
      };
    }
    const fallbackMeta = findLanguageMeta(resolveI18nBundle(normalized, explicitSystemLang));
    return {
      bundleKey: normalized,
      htmlLang: id || fallbackMeta.htmlLang,
      dir: fallbackMeta.dir,
    };
  }

  const bundle = resolveI18nBundle(normalized, explicitSystemLang);
  const existing = activeOverlayByBundle.get(bundle);
  if (existing) {
    return {
      bundleKey: existing.bundleKey,
      htmlLang: existing.htmlLang,
      dir: existing.dir,
    };
  }
  const meta = findLanguageMeta(bundle);
  return {
    bundleKey: meta.bundle,
    htmlLang: meta.htmlLang,
    dir: meta.dir,
  };
}

export function resetCustomLanguageOverlayState(): void {
  activeOverlayByBundle.clear();
  activeMergedResourceByBundle.clear();
  currentLanguagePreference = 'auto';
  activationSequence = 0;
}

function replaceI18nResourceBundle(bundleKey: string, resource: LocaleResource): void {
  if (!i18n.isInitialized) return;
  if (i18n.hasResourceBundle(bundleKey, 'translation')) {
    i18n.removeResourceBundle(bundleKey, 'translation');
  }
  i18n.addResourceBundle(bundleKey, 'translation', resource, true, true);
}

async function activateI18nBundleKey(
  bundleKey: string,
  baseBundle: I18nBundleCode,
  htmlLang: string,
  dir: LanguageDirection,
  forceEmit: boolean,
): Promise<void> {
  applyHtmlLanguageAttribute(baseBundle, { lang: htmlLang, dir });
  if (i18n.isInitialized) {
    if (i18n.language !== bundleKey) {
      await i18n.changeLanguage(bundleKey);
    } else if (forceEmit) {
      await i18n.changeLanguage(bundleKey);
      i18n.emit('languageChanged', bundleKey);
    }
  }
  applyHtmlLanguageAttribute(baseBundle, { lang: htmlLang, dir });
}

/**
 * 将自定义语言包（精校覆盖官方或全新自定义扩展语种）不可变地叠加至目标官方基线并热激活。
 */
export async function applyCustomLanguageOverlay(
  options: ApplyCustomLanguageOverlayOptions,
): Promise<LanguageActivationResult> {
  const { bundleKey, baseBundle, uiOverrides, meta, activate = true } = options;
  const baseTree = await loadOfficialBaseBundle(baseBundle);
  const merged = mergeFlatOrNestedOverrides(baseTree, uiOverrides);
  const baseMeta = findLanguageMeta(baseBundle);
  const isCustomExt = isCustomLanguagePreference(bundleKey);
  const packId = meta?.id || extractCustomPackId(bundleKey) || baseMeta.code;
  const dir: LanguageDirection =
    meta?.dir === 'rtl' || meta?.dir === 'ltr' ? meta.dir : baseMeta.dir;
  const htmlLang = isCustomExt ? packId : baseMeta.htmlLang;
  const nativeName = meta?.nativeName?.trim() || meta?.name?.trim() || (isCustomExt ? packId : baseMeta.nativeName);

  activeMergedResourceByBundle.set(bundleKey, deepCloneLocaleTree(merged));
  replaceI18nResourceBundle(bundleKey, merged);

  const summary = meta && meta.id ? (meta as CustomLanguagePackSummary) : undefined;
  activeOverlayByBundle.set(bundleKey, {
    bundleKey,
    baseBundle,
    htmlLang,
    dir,
    nativeName,
    isCustomExtension: isCustomExt,
    isOfficialOverride: !isCustomExt,
    pack: summary,
  });

  if (isCustomExt) {
    writeCachedCustomPackMeta({
      id: packId,
      baseLocale: meta?.baseLocale || baseMeta.code,
      dir,
      nativeName,
      name: meta?.name,
      isOfficialOverride: false,
    });
  } else {
    writeCachedCustomPackMeta(null);
  }

  if (activate) {
    await activateI18nBundleKey(bundleKey, baseBundle, htmlLang, dir, true);
    // 二次兜底：若 backendConnector 在 changeLanguage 期间重新写入，再次确保合并资源生效并通知 React
    replaceI18nResourceBundle(bundleKey, deepCloneLocaleTree(merged));
    if (i18n.isInitialized) {
      i18n.emit('languageChanged', bundleKey);
    }
  }

  return {
    bundleKey,
    baseBundle,
    htmlLang,
    dir,
    hasOverlay: true,
    pack: summary,
  };
}

/**
 * 0ms 从不可变 baseResourceCache 还原目标官方语言原版词条，彻底清除此前覆盖层残留。
 */
export async function restoreOfficialBaseLanguage(
  rawLanguage: string,
  activate = true,
): Promise<LanguageActivationResult> {
  const bundle = resolveI18nBundle(rawLanguage);
  const baseMeta = findLanguageMeta(bundle);
  const baseTree = await loadOfficialBaseBundle(bundle);
  const hadOverlay = activeOverlayByBundle.delete(bundle);
  activeMergedResourceByBundle.delete(bundle);

  replaceI18nResourceBundle(bundle, deepCloneLocaleTree(baseTree));
  writeCachedCustomPackMeta(null);

  if (activate) {
    await activateI18nBundleKey(bundle, bundle, baseMeta.htmlLang, baseMeta.dir, hadOverlay);
    replaceI18nResourceBundle(bundle, deepCloneLocaleTree(baseTree));
    if (hadOverlay && i18n.isInitialized) {
      i18n.emit('languageChanged', bundle);
    }
  }

  return {
    bundleKey: bundle,
    baseBundle: bundle,
    htmlLang: baseMeta.htmlLang,
    dir: baseMeta.dir,
    hasOverlay: false,
  };
}

/**
 * 统一语言激活入口：
 * - 先按需加载官方基线（命中缓存 0ms）；
 * - 按需查询后端是否存在对应的自定义语言包或官方精校覆盖包；
 * - 若存在则叠加到基线副本并同步 html lang / dir 与 i18next 资源束；
 * - 内置序号竞态保护，确保快速连续切换语言时旧异步请求不会覆盖最新选择。
 */
export async function loadAndActivateLanguage(
  preference: unknown,
  explicitSystemLang?: unknown,
  options: LoadAndActivateLanguageOptions = {},
): Promise<LanguageActivationResult | null> {
  const seq = ++activationSequence;
  const normalized = normalizeLanguagePreference(preference);
  currentLanguagePreference = normalized;
  const shouldFetchOverlay = options.fetchOverlay !== false;

  if (isCustomLanguagePreference(normalized)) {
    const packId = extractCustomPackId(normalized);
    if (packId && shouldFetchOverlay) {
      const payload = await getCustomLanguagePackPayload(packId).catch(() => null);
      if (seq !== activationSequence) return null;

      if (payload && payload.success && payload.found) {
        const baseBundle = resolveI18nBundle(payload.meta?.baseLocale || 'en-US');
        const result = await applyCustomLanguageOverlay({
          bundleKey: normalized,
          baseBundle,
          uiOverrides: payload.ui ?? {},
          meta: {
            ...payload.meta,
            id: payload.meta?.id || packId,
          },
          activate: true,
        });
        if (seq !== activationSequence) return null;
        return result;
      }
    }

    // 目标自定义包已不存在或无法读取：安全回退至当前系统/官方语种
    activeOverlayByBundle.delete(normalized);
    activeMergedResourceByBundle.delete(normalized);
    writeCachedCustomPackMeta(null);
    const fallbackOfficial = resolveOfficialLanguageCode('auto', explicitSystemLang);
    if (seq !== activationSequence) return null;
    return loadAndActivateLanguage(fallbackOfficial, explicitSystemLang, options);
  }

  const officialCode = resolveOfficialLanguageCode(normalized, explicitSystemLang);
  const bundle = findLanguageMeta(officialCode).bundle;
  const baseMeta = findLanguageMeta(bundle);

  const basePromise = loadOfficialBaseBundle(bundle);
  const overlayPromise = shouldFetchOverlay
    ? getCustomLanguagePackPayload(officialCode).catch(() => null)
    : Promise.resolve(null);

  const [, payload] = await Promise.all([basePromise, overlayPromise]);
  if (seq !== activationSequence) return null;

  if (payload && payload.success && payload.found && payload.ui && typeof payload.ui === 'object') {
    const result = await applyCustomLanguageOverlay({
      bundleKey: bundle,
      baseBundle: bundle,
      uiOverrides: payload.ui,
      meta: {
        ...payload.meta,
        id: payload.meta?.id || officialCode,
        isOfficialOverride: true,
        officialTag: payload.meta?.officialTag || officialCode,
      },
      activate: true,
    });
    if (seq !== activationSequence) return null;
    return result;
  }

  if (activeOverlayByBundle.has(bundle) || options.forceRefresh) {
    const restored = await restoreOfficialBaseLanguage(bundle, true);
    if (seq !== activationSequence) return null;
    return restored;
  }

  writeCachedCustomPackMeta(null);
  if (i18n.isInitialized && !i18n.hasResourceBundle(bundle, 'translation')) {
    const baseTree = await basePromise;
    if (seq !== activationSequence) return null;
    replaceI18nResourceBundle(bundle, deepCloneLocaleTree(baseTree));
  }

  await activateI18nBundleKey(bundle, bundle, baseMeta.htmlLang, baseMeta.dir, false);
  if (seq !== activationSequence) return null;

  return {
    bundleKey: bundle,
    baseBundle: bundle,
    htmlLang: baseMeta.htmlLang,
    dir: baseMeta.dir,
    hasOverlay: false,
  };
}

/**
 * 重新加载当前激活语种的自定义覆盖层（用于导入/删除/热重载目录后即刻刷新）。
 */
export async function refreshActiveCustomLanguagePack(
  explicitPreference?: unknown,
  explicitSystemLang?: unknown,
): Promise<LanguageActivationResult | null> {
  const pref = explicitPreference ?? (() => {
    try {
      return localStorage.getItem('tools3000:language') || currentLanguagePreference || 'auto';
    } catch {
      return currentLanguagePreference || 'auto';
    }
  })();
  return loadAndActivateLanguage(pref, explicitSystemLang, {
    fetchOverlay: true,
    forceRefresh: true,
  });
}

// ── 后端 IPC 传输层封装 ──────────────────────────────────────────────────────

export function listCustomLanguagePacks(): Promise<ListCustomPacksResult> {
  return bridgeRequest<ListCustomPacksResult>('i18n.listCustomPacks');
}

export function getCustomLanguagePackPayload(id?: string): Promise<CustomPackPayloadResult> {
  return bridgeRequest<CustomPackPayloadResult>('i18n.getCustomPackPayload', id ? { id } : {});
}

export function exportCustomLanguagePack(
  params: ExportLanguagePackParams,
): Promise<ExportLanguagePackResult> {
  return bridgeRequest<ExportLanguagePackResult>(
    'i18n.exportLanguagePack',
    params as unknown as Record<string, unknown>,
  );
}

export function importCustomLanguagePack(
  params: ImportLanguagePackParams = {},
): Promise<ImportLanguagePackResult> {
  return bridgeRequest<ImportLanguagePackResult>(
    'i18n.importLanguagePack',
    params as unknown as Record<string, unknown>,
  );
}

export function removeCustomLanguagePack(id: string): Promise<RemoveCustomPackResult> {
  return bridgeRequest<RemoveCustomPackResult>('i18n.removeCustomPack', { id });
}

export function reloadCustomLanguagePacks(): Promise<ReloadCustomPacksResult> {
  return bridgeRequest<ReloadCustomPacksResult>('i18n.reloadCustomPacks');
}

export function openCustomLanguagePacksFolder(): Promise<OpenCustomPacksFolderResult> {
  return bridgeRequest<OpenCustomPacksFolderResult>('i18n.openCustomPacksFolder');
}

export interface CustomLanguagePacksChangedDetail {
  packs?: CustomLanguagePackSummary[];
  activeLanguage?: string;
}

/**
 * 广播自定义语言包变更事件（当前窗口事件 + BroadcastChannel 跨 WebView 同步）。
 */
export function notifyCustomLanguagePacksChanged(
  detail: CustomLanguagePacksChangedDetail = {},
): void {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(
      new CustomEvent<CustomLanguagePacksChangedDetail>(CUSTOM_LANG_PACKS_CHANGED_EVENT, {
        detail,
      }),
    );
  }
  try {
    if (typeof BroadcastChannel !== 'undefined') {
      const ch = new BroadcastChannel(APPEARANCE_CHANNEL_NAME);
      ch.postMessage({
        customPacksReloaded: true,
        ...(detail.activeLanguage ? { language: detail.activeLanguage } : {}),
        timestamp: Date.now(),
      });
      ch.close();
    }
  } catch {
    // 忽略 BroadcastChannel 不可用异常
  }
}
