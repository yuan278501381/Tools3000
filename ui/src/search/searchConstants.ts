import {
  AppWindow,
  Bookmark,
  FileArchive,
  FileAudio,
  FileCode,
  FileImage,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
  Sparkles,
} from 'lucide-react';
import type {
  ColumnSetting,
  FormatCategory,
  SyntaxExampleItem,
  WindowPreset,
} from './searchTypes';

export const DEFAULT_COLUMNS: ColumnSetting[] = [
  { id: 'name', labelKey: 'search.colName', visible: true, flex: 32 },
  { id: 'path', labelKey: 'search.colDirectory', visible: true, flex: 42 },
  { id: 'size', labelKey: 'search.colSize', visible: true },
  { id: 'modified', labelKey: 'search.colModified', visible: true },
  { id: 'created', labelKey: 'search.colCreated', visible: true },
  { id: 'snippets', labelKey: 'search.colSnippets', visible: true },
];

export const WINDOW_PRESETS: WindowPreset[] = [
  { id: 'standard', label: 'Standard (800×600)', width: 800, height: 600 },
  { id: 'wide', label: 'Widescreen (1000×650)', width: 1000, height: 650 },
  { id: 'large', label: 'Large (1200×750)', width: 1200, height: 750 },
  { id: 'extra', label: 'Ultra-Wide (1400×800)', width: 1400, height: 800 },
];

export const CATEGORY_DEFS = [
  { id: 'all', labelKey: 'search.catAll', defaultLabel: 'All', prefix: '', scopeDescKey: '', scopeDescDefault: '', icon: Sparkles },
  { id: 'app', labelKey: 'search.catApps', defaultLabel: 'Apps', prefix: 'app:', scopeDescKey: 'search.scopeTipApp', scopeDescDefault: 'Offline Start Menu apps and Windows system commands (Backspace to clear)', icon: AppWindow },
  { id: 'bookmark', labelKey: 'search.catBookmarks', defaultLabel: 'Bookmarks', prefix: 'b:', scopeDescKey: 'search.scopeTipBookmark', scopeDescDefault: 'Offline Edge / Chrome / Brave browser bookmarks (Backspace to clear)', icon: Bookmark },
  { id: 'content', labelKey: 'search.catContent', defaultLabel: 'Content', prefix: 'content:', scopeDescKey: 'search.scopeTipContent', scopeDescDefault: 'Full-text search inside documents, code, PDF, Office and CAD files (Backspace to clear)', icon: FileText },
  { id: 'doc', labelKey: 'search.catDocs', defaultLabel: 'Documents', prefix: 'doc:', scopeDescKey: 'search.scopeTipDoc', scopeDescDefault: 'Covers 50+ document formats: Office, WPS, PDF, OFD, Markdown, TXT, CSV, EPUB, emails & notes (Backspace to clear)', icon: FileSpreadsheet },
  { id: 'image', labelKey: 'search.catImages', defaultLabel: 'Images', prefix: 'pic:', scopeDescKey: 'search.scopeTipImage', scopeDescDefault: 'Covers 35+ image & design formats: PNG, JPG, WebP, AVIF, HEIC, SVG, RAW, PSD, AI (Backspace to clear)', icon: FileImage },
  { id: 'video', labelKey: 'search.catVideos', defaultLabel: 'Videos', prefix: 'video:', scopeDescKey: 'search.scopeTipVideo', scopeDescDefault: 'Covers 20+ video formats: MP4, MKV, MOV, AVI, WebM, FLV, TS, RMVB (Backspace to clear)', icon: FileVideo },
  { id: 'audio', labelKey: 'search.catAudio', defaultLabel: 'Audio', prefix: 'audio:', scopeDescKey: 'search.scopeTipAudio', scopeDescDefault: 'Covers 20+ audio formats: MP3, FLAC, WAV, AAC, M4A, OGG, Opus, APE (Backspace to clear)', icon: FileAudio },
  { id: 'archive', labelKey: 'search.catArchives', defaultLabel: 'Archives', prefix: 'archive:', scopeDescKey: 'search.scopeTipArchive', scopeDescDefault: 'Covers 20+ archive & package formats: ZIP, RAR, 7Z, TAR, GZ, ZST, ISO, APK (Backspace to clear)', icon: FileArchive },
  { id: 'code', labelKey: 'search.catCode', defaultLabel: 'Code', prefix: 'code:', scopeDescKey: 'search.scopeTipCode', scopeDescDefault: 'Covers 85+ code & config formats: C/C++, TS/JS, Python, Rust, Go, Java, SQL, JSON, YAML (Backspace to clear)', icon: FileCode },
  { id: 'folder', labelKey: 'search.catFolders', defaultLabel: 'Folders', prefix: 'folder:', scopeDescKey: 'search.scopeTipFolder', scopeDescDefault: 'Matches folders and directories only (Backspace to clear)', icon: Folder },
] as const;

export type SearchCategoryId = (typeof CATEGORY_DEFS)[number]['id'];

/** 搜索分类栏固定区（仅锁定「全部」在最左首位，包含「文档内容」在内的其余分类均可自由拖拽排序）。 */
export const PINNED_SEARCH_CATEGORY_IDS: readonly SearchCategoryId[] = ['all'] as const;

/** 搜索分类栏默认顺序单一事实源（自动从 CATEGORY_DEFS 派生）。 */
export const DEFAULT_SEARCH_CATEGORY_ORDER: readonly SearchCategoryId[] = CATEGORY_DEFS.map(
  (def) => def.id,
);

/** 可由用户自由拖拽自定义排序的分类 ID 集合（不含固定核心分类）。 */
export const DEFAULT_CUSTOM_CATEGORY_ORDER: readonly SearchCategoryId[] = CATEGORY_DEFS.filter(
  (def) => !PINNED_SEARCH_CATEGORY_IDS.includes(def.id),
).map((def) => def.id);

export const SEARCH_CATEGORY_ORDER_STORAGE_KEY = 'tools3000_search_category_order';

export const SYNTAX_CATEGORIES = [
  { id: 'all', labelKey: 'search.syntaxCatAll', defaultLabel: 'All Syntax' },
  { id: 'content', labelKey: 'search.syntaxCatContent', defaultLabel: 'Content Search' },
  { id: 'path', labelKey: 'search.syntaxCatPath', defaultLabel: 'Path & Drive' },
  { id: 'ext', labelKey: 'search.syntaxCatExt', defaultLabel: 'Wildcards & Exts' },
  { id: 'logic', labelKey: 'search.syntaxCatLogic', defaultLabel: 'Logic & Regex' },
  { id: 'calc', labelKey: 'search.syntaxCatCalc', defaultLabel: 'Calculator' },
];

export const SYNTAX_EXAMPLES: SyntaxExampleItem[] = [
  { category: 'content', syntax: 'content:SELECT', descKey: 'search.syntaxExContent1', defaultDesc: 'Full-text search inside code, documents, designs, and CAD', highlight: true },
  { category: 'content', syntax: 'ext:docx;sql content:order', descKey: 'search.syntaxExContent2', defaultDesc: 'Penetrate search in files of specified extension types' },
  { category: 'content', syntax: 'c:\\ content:report', descKey: 'search.syntaxExContent3', defaultDesc: 'Limit full-text search strictly under directory path' },
  { category: 'path', syntax: 'c:\\', descKey: 'search.syntaxExPath1', defaultDesc: 'Limit search scope strictly within C: root and directory' },
  { category: 'path', syntax: 'c:\\repo\\ *.ts', descKey: 'search.syntaxExPath2', defaultDesc: 'Search specific file types within given subdirectory' },
  { category: 'path', syntax: 'gzml\\user', descKey: 'search.syntaxExPathSlashPinyin', defaultDesc: 'Cross-folder slash path search with Pinyin initials / full Pinyin (supports \\ and /)', highlight: true },
  { category: 'path', syntax: '*gzml*\\*user*', descKey: 'search.syntaxExPathSlashWildcard', defaultDesc: 'Cross-level wildcard + Pinyin path match across nested subfolders' },
  { category: 'path', syntax: 'parent:gzml\\user', descKey: 'search.syntaxExPathParent', defaultDesc: 'Filter by parent directory path (supports Pinyin initials and aliases p:)' },
  { category: 'path', syntax: 'path:windows', descKey: 'search.syntaxExPath3', defaultDesc: 'Match keyword in complete file path' },
  { category: 'path', syntax: 'folder: project', descKey: 'search.syntaxExPath4', defaultDesc: 'Match folders and directories only, exclude files' },
  { category: 'ext', syntax: '*.txt', descKey: 'search.syntaxExExt1', defaultDesc: 'Wildcard match all files with txt extension' },
  { category: 'ext', syntax: 'ext:jpg;png;webp', descKey: 'search.syntaxExExt2', defaultDesc: 'Filter multiple extensions at once (semicolon separated)' },
  { category: 'ext', syntax: 'file: *.pdf', descKey: 'search.syntaxExExt3', defaultDesc: 'Search files only, exclude folders' },
  { category: 'ext', syntax: '"Program Files"', descKey: 'search.syntaxExExt4', defaultDesc: 'Double quotes phrase exact match (handles paths with spaces)' },
  { category: 'ext', syntax: 'exact:README.md', descKey: 'search.syntaxExExact', defaultDesc: 'Exact full filename match without partial substring hits' },
  { category: 'logic', syntax: 'report !draft', descKey: 'search.syntaxExLogic1', defaultDesc: 'Contains report but excludes items containing draft (NOT)' },
  { category: 'logic', syntax: 'ext:jpg | ext:png', descKey: 'search.syntaxExLogic2', defaultDesc: 'Logical OR condition combined search' },
  { category: 'logic', syntax: 'regex:^app_\\d+\\.log$', descKey: 'search.syntaxExLogic3', defaultDesc: 'Regex search (starts with app_digits)' },
  { category: 'logic', syntax: 'case:Tools3000', descKey: 'search.syntaxExLogic4', defaultDesc: 'Case-sensitive exact match' },
  { category: 'logic', syntax: 'pinyin:wd', descKey: 'search.syntaxExLogic5', defaultDesc: 'Explicit Pinyin initials / full Pinyin search (e.g. wd for wendang)' },
  { category: 'logic', syntax: 'nopy:wd', descKey: 'search.syntaxExNoPinyin', defaultDesc: 'Disable Pinyin matching for this term to match literal English letters only' },
  { category: 'logic', syntax: 'size:>10mb', descKey: 'search.syntaxExSize', defaultDesc: 'Filter by file size (supports kb / mb / gb and > < >= <=)' },
  { category: 'logic', syntax: 'dm:today', descKey: 'search.syntaxExDate', defaultDesc: 'Filter by modified date (today / yesterday / thisweek / 2026-09)' },
  { category: 'logic', syntax: 'b:github', descKey: 'search.syntaxExBookmark', defaultDesc: 'Search local Edge / Chrome / Brave browser bookmarks offline (supports b: and bm:; b:\\ still targets drive B)', highlight: true },
  { category: 'logic', syntax: 'app:code', descKey: 'search.syntaxExApp', defaultDesc: 'Search installed Start Menu, App Paths, and portable apps offline without waking the file index service', highlight: true },
  { category: 'logic', syntax: 'cmd:env', descKey: 'search.syntaxExCommand', defaultDesc: 'Launch 35+ built-in Windows system commands offline (e.g. env, services, devmgmt, hosts, taskmgr)', highlight: true },
  { category: 'logic', syntax: 'set:display', descKey: 'search.syntaxExSettings', defaultDesc: 'Open 85+ Windows 10/11 System Settings offline with set:/settings: (e.g. display, sound, bluetooth, wifi, proxy, startup)', highlight: true },
  { category: 'calc', syntax: 'exp(2) + log2(8)', descKey: 'search.syntaxExCalcMath', defaultDesc: 'Offline instant scientific calculator (supports +, -, *, /, ^, %, sqrt, exp, ln, log2, log10, sin, cos, pi; Enter copies result)', highlight: true },
  { category: 'calc', syntax: '255 to hex', descKey: 'search.syntaxExCalcRadix', defaultDesc: 'Programmer radix conversion and arithmetic (0xFF, 0b1010, to hex / bin / oct / dec)', highlight: true },
  { category: 'calc', syntax: '1024mb to gb', descKey: 'search.syntaxExCalcUnit', defaultDesc: 'Offline unit conversion for storage, length, mass, time, and temperature (e.g. 37c to f)' },
];

export const CONTENT_FORMAT_CATEGORIES: FormatCategory[] = [
  {
    id: 'code',
    nameKey: 'search.catCode',
    iconName: 'code',
    extensions: [
      'cpp', 'c', 'h', 'hpp', 'hxx', 'inl', 'cs',
      'rs', 'go', 'zig', 'v', 'nim', 'odin', 'd',
      'java', 'kt', 'kts', 'scala', 'groovy', 'dart', 'swift', 'm', 'mm',
      'ts', 'tsx', 'js', 'jsx', 'mjs', 'cjs', 'vue', 'svelte', 'astro',
      'html', 'htm', 'css', 'scss', 'sass', 'less',
      'py', 'pyw', 'rb', 'php', 'pl', 'pm', 'lua',
      'sh', 'bash', 'zsh', 'ps1', 'psm1', 'bat', 'cmd', 'vbs', 'ahk', 'au3',
      'sql', 'prc', 'fnc', 'trg', 'pks', 'pkb', 'pls', 'ch', 'pld',
      'asm', 's', 'glsl', 'hlsl', 'vert', 'frag', 'geom', 'comp', 'shader', 'wgsl',
    ],
  },
  {
    id: 'docs',
    nameKey: 'search.catDocs',
    iconName: 'doc',
    extensions: [
      'doc', 'dot', 'docx', 'docm', 'dotx', 'wps', 'wpt', 'odt', 'rtf',
      'xls', 'xlt', 'xlsx', 'xlsm', 'xltx', 'et', 'ett', 'ods', 'csv', 'tsv',
      'ppt', 'pot', 'pptx', 'pptm', 'potx', 'dps', 'dpt', 'odp',
      'pdf', 'txt', 'md', 'markdown', 'log', 'tex', 'bib', 'rst', 'adoc', 'epub',
      'eml', 'msg', 'chm', 'one', 'diff', 'patch', 'org',
    ],
  },
  {
    id: 'config',
    nameKey: 'search.catConfig',
    iconName: 'config',
    extensions: [
      'json', 'jsonc', 'json5', 'yaml', 'yml', 'toml', 'xml', 'xaml',
      'ini', 'cfg', 'conf', 'config', 'env', 'reg', 'properties',
      'proto', 'graphql', 'gql', 'thrift', 'prisma', 'schema', 'avsc', 'dbml',
      'lock', 'plist', 'prefs',
    ],
  },
  {
    id: 'design',
    nameKey: 'search.catDesign',
    iconName: 'design',
    extensions: ['dxf', 'dwg', 'psd', 'ai', 'cdr', 'xmind', 'svg'],
  },
];

export const IMAGE_EXTENSIONS = /\.(png|jpe?g|webp|bmp|gif|svg|ico)$/i;
