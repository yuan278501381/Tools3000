/**
 * catalog.mjs — Tools3000 GitHub Issue 自动化治理单一事实源 (SSOT)
 *
 * 集中声明：
 *   1. 标准标签目录（配色 + 语义说明，支持缺失时自动幂等创建）；
 *   2. 领域模块分类规则（area:*，100% 对齐 Tools3000 真实架构域）；
 *   3. 已知已修复高发缺陷规则表（每发新版仅需追加 1 条声明对象，0 逻辑改动）；
 *   4. 下载镜像与官方链接模板（永不硬编码版本号）。
 */

export const REPO_OWNER = 'yuan278501381';
export const REPO_NAME = 'Tools3000';
export const MIRROR_ORIGIN = 'https://dl.tools3000.org';
export const CNB_MIRROR_ORIGIN = 'https://cnb.cool';

/**
 * 受自动化管理的标准标签目录（颜色均为无 # 前缀的 6 位 Hex）
 */
export const MANAGED_LABELS = Object.freeze({
  bug: { color: 'd73a4a', description: 'Something is not working / 缺陷反馈' },
  enhancement: { color: 'a2eeef', description: 'New feature or request / 功能建议' },
  performance: { color: 'f9d0c4', description: 'CPU, memory, or disk performance / 性能与内存' },
  question: { color: 'd876e3', description: 'Further information or usage question / 使用咨询' },
  invalid: { color: 'e4e669', description: 'Invalid or spam report / 无效或恶意内容' },
  'known-fixed': {
    color: '0e8a16',
    description: 'Already fixed in a newer release / 已在新版本修复',
  },
  'outdated-version': {
    color: 'fbca04',
    description: 'Reported on an older version / 旧版本反馈',
  },
  'awaiting-verification': {
    color: 'bfdadc',
    description: 'Waiting for user to verify on latest version / 待用户升级验证',
  },
  'needs-info': {
    color: 'd4c5f9',
    description: 'Needs version, steps, or diagnostic logs / 待补充复现或日志',
  },
  released: {
    color: '1d76db',
    description: 'Fix shipped in an official release / 已随正式版发布',
  },

  // 领域模块标签（对齐 Tools3000 真实模块拓扑）
  'area:capture': {
    color: '006b75',
    description: 'Screenshot, pin, annotation, scroll capture, recorder / 截录贴与画图',
  },
  'area:ocr-translate': {
    color: '1d76db',
    description: 'Offline OCR, DirectML, Live Text, translator / OCR 与翻译',
  },
  'area:search': {
    color: '5319e7',
    description: 'Alt+Space search, index service, shortcuts / 全局搜索与索引服务',
  },
  'area:clipboard': {
    color: '0075ca',
    description: 'Clipboard history, deduplication, paste queue / 剪贴板与粘贴队列',
  },
  'area:gesture': {
    color: 'b60205',
    description: 'Mouse gestures, rocker, wheel, game bypass / 鼠标手势',
  },
  'area:window-kit': {
    color: '0e8a16',
    description: 'Snap zones, workspaces, always-on-top, WindowKit / 窗口管理',
  },
  'area:updater-installer': {
    color: 'd93f0b',
    description: 'In-app update, code signing, installer & permissions / 更新与安装',
  },
  'area:todo': {
    color: 'c2e0c6',
    description: 'To Do tasks, reminders, quick add / 待办与提醒',
  },
  'area:quicklook-viewer': {
    color: 'c5def5',
    description: 'QuickLook preview & Picasa image viewer / 预览与看图器',
  },
  'area:input-tools': {
    color: 'fef2c0',
    description: 'Keycast, keyboard remapper, text expander, file dialog / 输入效率工具',
  },
});

/**
 * 领域模块分类规则（仅作用于高信噪比核心语义区：标题 + 问题描述 + 复现步骤，
 * 严禁扫描 60KB 诊断日志以彻底杜绝误标）
 */
export const AREA_CLASSIFICATION_RULES = Object.freeze([
  {
    label: 'area:updater-installer',
    strongPatterns: [
      /\bsignatureinvalid\b/i,
      /\bcert_e_untrustedroot\b/i,
      /\b0x800b0109\b/i,
      /\bupdatechecker\b/i,
      /\bcreateprocess\b.{0,24}(?:代码\s*5|code\s*5|拒绝访问|access\s+denied)/i,
      /(?:在线更新|自动更新|应用内更新|检查更新|更新失败|更新异常|更新过程发生异常|升级失败|安装包|卸载失败|覆盖安装|portable\s*update)/i,
      /\b(?:in-app\s+update|auto[- ]?update|installer|uninstaller|winget|scoop)\b/i,
    ],
    weakPatterns: [/(?:更新|升级|安装|卸载|签名|证书)/i],
  },
  {
    label: 'area:ocr-translate',
    strongPatterns: [
      /\b(?:ocr|pp-?ocr|deepocr|directml|live\s*text|paddleocr|onnx)\b/i,
      /(?:提取文字|文字识别|识字|静默识字|实况文本|原位翻译|截图翻译|划词翻译|翻译工作台|翻译\s*api|离线模型)/i,
    ],
    weakPatterns: [/(?:翻译|识别文字|译文)/i],
  },
  {
    label: 'area:capture',
    strongPatterns: [
      /(?:截图|截屏|贴图|长截图|全向截图|滚动截|录屏|演播室|屏幕画布|屏幕画图|标注|马赛克|智能消除|美化外壳|取色|聚光灯|序号徽章|隐藏序号)/i,
      /\b(?:captureoverlay|pinwindow|scrollcapture|screenrecorder|recordencodeworker|screenannotator|snipaste|screenshot|pin\s+fold|hdr\s+capture)\b/i,
    ],
    weakPatterns: [/(?:选区|工具栏|画笔|箭头|矩形|录制|gif|mp4)/i],
  },
  {
    label: 'area:search',
    strongPatterns: [
      /(?:快速文件搜索|全局搜索|全盘搜索|文件搜索|搜索服务|索引服务|重建索引|磁盘写放大|快捷启动页|空输入|匹配完整路径|搜索快捷方式)/i,
      /\b(?:tools3000_service|tools3000\.db|usn\s*journal|mft|alt\s*\+\s*space|everything|quick\s*search|file\s*search|index\s*service)\b/i,
    ],
    weakPatterns: [/(?:搜索|索引|检索|书签搜索|快捷方式)/i],
  },
  {
    label: 'area:clipboard',
    strongPatterns: [
      /(?:剪贴板|剪切板|粘贴队列|历史去重|剪贴板历史|剪贴板面板|剪贴板去重)/i,
      /\b(?:clipboard|paste\s*queue|clipboardui|history\.t3k)\b/i,
    ],
    weakPatterns: [/(?:复制粘贴|去重|回车粘贴)/i],
  },
  {
    label: 'area:gesture',
    strongPatterns: [
      /(?:鼠标手势|右键手势|摇杆手势|滚轮手势|边缘手势|手势轨迹|手势失效|手势识别)/i,
      /\b(?:mouse\s*gesture|plugin_gesture|gestureengine|rocker\s*gesture)\b/i,
    ],
    weakPatterns: [/(?:手势|右键菜单|中键|侧键)/i],
  },
  {
    label: 'area:window-kit',
    strongPatterns: [
      /\b(?:windowkit|tools3000_windowkit|snap\s*zones?|always\s*on\s*top|alt[- +]drag|quick\s*switch|fancyzones)\b/i,
      /(?:窗口管理|磁吸分屏|分屏布局|工作区布局|窗口置顶|窗口透明|聚焦边框|窗口快切|alt\s*拖拽|边缘吸附)/i,
    ],
    weakPatterns: [/(?:分屏|工作区|置顶|透明度)/i],
  },
  {
    label: 'area:todo',
    strongPatterns: [
      /(?:待办事项|待办清单|待办提醒|快速添加待办|我的一天)/i,
      /\b(?:todo_engine|todo\s*reminder|quick\s*add|to-?do)\b/i,
    ],
    weakPatterns: [/(?:待办|提醒卡片)/i],
  },
  {
    label: 'area:quicklook-viewer',
    strongPatterns: [
      /\b(?:quicklook|picasa|tools3000_picasa_viewer|image\s*viewer)\b/i,
      /(?:空格预览|快速预览|看图器|图片查看器|全景看图)/i,
    ],
    weakPatterns: [/(?:预览窗口|看图)/i],
  },
  {
    label: 'area:input-tools',
    strongPatterns: [
      /(?:按键可视化|按键提示|键位映射|改键|短语展开|文本扩展|文件对话框增强|对话框跳转|超级面板|动作流)/i,
      /\b(?:keycast|keyboard\s*remapper|text\s*expander|dialogenhancer|superpanel|file\s*locksmith)\b/i,
    ],
    weakPatterns: [/(?:快捷键|热键|对话框|短语|宏)/i],
  },
]);

/**
 * 已知已修复高发缺陷规则库（SSOT）
 *
 * 规则匹配严格执行：
 *   - 必须存在明确的用户版本号且 reportedVersion <= affectedMaxVersion；
 *   - 仅作用于非纯功能建议的 Issue（Bug / 性能 / 普通反馈）；
 *   - 核心文本（或显式开启 allowLogMatch 时的精确错误指纹）高置信度命中才触发；
 *   - 每条规则均携带中英双语修复说明与特殊升级指引（如签名更新需手动覆盖一次）。
 */
export const KNOWN_FIXED_RULES = Object.freeze([
  {
    id: 'updater-signature-invalid-v175',
    affectedMaxVersion: '1.7.4',
    fixedInVersion: '1.7.5',
    requiresManualOverwrite: true,
    allowLogMatch: true,
    areaLabel: 'area:updater-installer',
    match({ coreText, logText }) {
      const hasSigError =
        /\bsignatureinvalid\b/i.test(coreText) ||
        /\bsignatureinvalid\b/i.test(logText) ||
        /\bcert_e_untrustedroot\b/i.test(logText) ||
        /\b0x800b0109\b/i.test(logText);
      const hasUpdateSigZh =
        /(?:更新|升级).{0,24}(?:签名|校验|异常|失败)/.test(coreText) &&
        /(?:signature|签名|证书|校验)/i.test(`${coreText}\n${logText}`);
      return hasSigError || hasUpdateSigZh;
    },
    zhSummary:
      '旧版本（`v1.7.4` 及更早版本）在线更新提示 `signatureInvalid` / 签名校验异常，已在 **v1.7.5** 及后续版本彻底修复（新增同源证书指纹与独立 PE 摘要双验真）。',
    zhUpgradeNote:
      '由于旧版自身的在线校验逻辑无法直接热更新，**只需手动下载最新版覆盖安装/解压覆盖一次**即可恢复正常，后续版本即可正常一键在线更新。您的全部配置、快捷键、手势、剪贴板历史、待办、贴图与离线模型都会 **100% 完整保留**。',
    enSummary:
      'The `signatureInvalid` in-app update error on `v1.7.4` and earlier has been fixed in **v1.7.5+** (with same-origin Authenticode digest verification).',
    enUpgradeNote:
      'Because older versions cannot self-verify the updated signature during in-app update, please perform a **one-time manual overwrite install** with the latest release below. All settings, shortcuts, gestures, clipboard history, To-Do tasks, pins, and offline OCR models are **100% preserved**.',
  },
  {
    id: 'installer-createprocess-code5-v176',
    affectedMaxVersion: '1.7.5',
    fixedInVersion: '1.7.6',
    requiresManualOverwrite: true,
    allowLogMatch: true,
    areaLabel: 'area:updater-installer',
    match({ coreText, logText }) {
      const combined = `${coreText}\n${logText}`;
      return (
        /createprocess.{0,30}(?:代码\s*5|code\s*5|拒绝访问|access\s+is\s+denied)/i.test(combined) ||
        /(?:安装完成|安装后|安装到.{0,8}盘).{0,30}(?:代码\s*5|拒绝访问|无法启动|权限不足)/.test(coreText)
      );
    },
    zhSummary:
      '安装到非系统盘自定义目录后启动报 `CreateProcess 代码 5` / 拒绝访问的问题，已在 **v1.7.6** 修复（安装器自动补齐 `Users` 只读执行 ACL 并新增启动重试自愈）。',
    zhUpgradeNote: '请下载最新版安装包直接覆盖安装即可自动修复目录权限。',
    enSummary:
      'The `CreateProcess code 5` / Access Denied launch error when installing to a non-system drive was fixed in **v1.7.6**.',
    enUpgradeNote:
      'Please download and overwrite-install the latest installer below to automatically repair directory permissions.',
  },
  {
    id: 'capture-press-release-buttons-v172',
    affectedMaxVersion: '1.7.2',
    fixedInVersion: '1.7.3',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:capture',
    match({ coreText }) {
      return (
        /(?:截图|截屏).{0,40}(?:按钮|功能项|确定|工具栏).{0,30}(?:无响应|点不动|单击无效|双击才|点击失效)/.test(
          coreText,
        ) ||
        /(?:button|toolbar).{0,30}(?:unresponsive|no response|need double click)/i.test(coreText)
      );
    },
    zhSummary:
      '截图工具栏按钮单击无响应或需双击才触发的交互问题，已在 **v1.7.2 / v1.7.3** 统一收口 Press-then-Release 交互机制后修复。',
    zhUpgradeNote: '请升级至最新正式版后重新测试。',
    enSummary:
      'Unresponsive capture toolbar button clicks (requiring double-click) were fixed in **v1.7.2 / v1.7.3**.',
    enUpgradeNote: 'Please upgrade to the latest release and verify.',
  },
  {
    id: 'transparent-png-pin-black-bg-v174',
    affectedMaxVersion: '1.7.3',
    fixedInVersion: '1.7.4',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:capture',
    match({ coreText }) {
      return (
        /(?:透明|png|alpha).{0,24}(?:贴图|pin).{0,20}(?:黑底|纯黑|变黑|黑色背景)/i.test(coreText) ||
        /(?:贴图|pin).{0,24}(?:透明|png).{0,20}(?:黑底|变黑|黑色)/i.test(coreText)
      );
    },
    zhSummary:
      '透明 PNG 贴图显示黑底的问题，已在 **v1.7.4** 升级 Per-Pixel Alpha 分层渲染后彻底修复。',
    zhUpgradeNote: '请升级至最新正式版体验透明贴图效果。',
    enSummary:
      'Transparent PNG pins rendering with a black background were fixed in **v1.7.4** via Per-Pixel Alpha layered rendering.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
  {
    id: 'clipboard-enter-paste-v175',
    affectedMaxVersion: '1.7.4',
    fixedInVersion: '1.7.5',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:clipboard',
    match({ coreText }) {
      return (
        /(?:剪贴板|剪切板).{0,30}(?:回车|enter).{0,24}(?:不粘贴|不会粘贴|没反应|无响应|无效|无法粘贴)/i.test(
          coreText,
        )
      );
    },
    zhSummary:
      '剪贴板面板按下回车不会粘贴的问题，已在 **v1.7.5** 新增硬件 `VK_RETURN` 后置兜底与 IME 组字状态自愈后修复。',
    zhUpgradeNote: '请升级至最新正式版体验。',
    enSummary:
      'Pressing Enter not pasting in the clipboard popup was fixed in **v1.7.5**.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
  {
    id: 'search-empty-startpage-reset-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:search',
    match({ coreText }) {
      return (
        /(?:空态启动页|快捷启动页|空输入).{0,35}(?:恢复|重置|变回|变成|还是显示).{0,20}(?:全盘|全部文件|所有文件)/.test(
          coreText,
        )
      );
    },
    zhSummary:
      '搜索设置中「空态启动页 / 快捷启动页」自动恢复为显示全部文件的竞态问题，已在 **v1.7.10** 彻底修复。',
    zhUpgradeNote: '请升级至最新正式版即可稳定生效。',
    enSummary:
      'The race condition reverting Quick Start Page back to All Files on empty search input was fixed in **v1.7.10**.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
  {
    id: 'search-db-write-amplification-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:search',
    match({ coreText }) {
      return (
        /(?:tools3000\.db|tools3000_service|索引|搜索服务).{0,40}(?:写放大|频繁写|全量重写|硬盘写入|磁盘写入|写入量很大|几十\s*g|写盘)/i.test(
          coreText,
        )
      );
    },
    zhSummary:
      '大文件库下 `Tools3000_Service.exe` 频繁整库重写 `Tools3000.db` 导致磁盘写放大的问题，已在 **v1.7.10** 升级为「只读主库 + 轻量增量侧车 WAL」架构彻底根治。',
    zhUpgradeNote: '请升级至最新正式版即可大幅降低后台磁盘写入量。',
    enSummary:
      'Repeated full rewrites of `Tools3000.db` causing disk write amplification were eliminated in **v1.7.10** via incremental delta WAL persistence.',
    enUpgradeNote: 'Please upgrade to the latest release.',
  },
  {
    id: 'capture-win11-startmenu-focus-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:capture',
    match({ coreText }) {
      return /(?:开始菜单|start\s*menu|通知中心).{0,30}(?:截图|截屏).{0,24}(?:无法|不能|焦点|失焦|无响应|盖不住)/i.test(
        coreText,
      );
    },
    zhSummary:
      'Windows 11 开始菜单展开时呼出截屏无法获取焦点的问题，已在 **v1.7.10** 修复。',
    zhUpgradeNote: '请升级至最新正式版验证。',
    enSummary:
      'Capture overlay failing to acquire focus while the Windows 11 Start Menu is open was fixed in **v1.7.10**.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
  {
    id: 'clipboard-dedup-rapid-rewrite-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:clipboard',
    match({ coreText }) {
      return (
        /(?:剪贴板|剪切板).{0,35}(?:未去重|不去重|没有去重|两条.{0,10}重复|重复记录|quicker)/i.test(
          coreText,
        )
      );
    },
    zhSummary:
      '剪贴板尾随空白漏去重以及上游划词/文本清洗工具（如 Quicker）连写留下两条相邻重复记录的问题，已在 **v1.7.10** 升级双层去重与 650ms 短窗合并后修复。',
    zhUpgradeNote: '请升级至最新正式版并确认设置中已开启「历史去重」。',
    enSummary:
      'Trailing-whitespace duplicates and adjacent duplicate entries from rapid clipboard-cleaning tools (e.g., Quicker) were fixed in **v1.7.10**.',
    enUpgradeNote: 'Please upgrade to the latest release and ensure clipboard deduplication is enabled.',
  },
  {
    id: 'capture-copy-paste-missing-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:capture',
    match({ coreText }) {
      return (
        /(?:截图|截屏).{0,30}(?:粘贴不上|贴不上|粘贴不了|粘贴失败|剪贴板.{0,8}空|无法粘贴)/.test(coreText)
      );
    },
    zhSummary:
      '截图完成后立即粘贴失灵（即使截图历史中已有记录）的问题，已在 **v1.7.10** 改为「剪贴板优先交付 + 常驻所有者句柄 + 冲突补写重试」后重点加固修复。',
    zhUpgradeNote: '请升级至最新正式版体验。',
    enSummary:
      'Screenshots failing to paste immediately after capture (even when saved in history) were fixed in **v1.7.10** with clipboard-first delivery and a persistent owner window.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
  {
    id: 'ocr-first-run-memory-spike-v1710',
    affectedMaxVersion: '1.7.9',
    fixedInVersion: '1.7.10',
    requiresManualOverwrite: false,
    allowLogMatch: false,
    areaLabel: 'area:ocr-translate',
    match({ coreText }) {
      return (
        /\bocr\b.{0,30}(?:内存.{0,16}(?:飙|暴涨|很高|占满|1\.8|2g|2\s*gb)|memory\s*spike)/i.test(
          coreText,
        )
      );
    },
    zhSummary:
      '首次手动 OCR 瞬态内存飙升至 1.8~2GB 的问题，已在 **v1.7.10** 引入 DirectML GPU 探针健康缓存与编译后 2 秒即时软修剪显著削峰。',
    zhUpgradeNote: '请升级至最新正式版体验。',
    enSummary:
      'First-time manual OCR memory spikes (1.8-2 GB) were significantly reduced in **v1.7.10** via persistent DirectML probe caching and 2-second post-compile heap trimming.',
    enUpgradeNote: 'Please upgrade to the latest release to verify.',
  },
]);

export function buildDownloadLinks(latestVersion) {
  const clean = String(latestVersion || '').replace(/^v/i, '').trim();
  const tag = clean ? `v${clean}` : 'latest';
  return {
    tag,
    releasePageUrl: clean
      ? `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/tag/${tag}`
      : `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest`,
    cnbReleasePageUrl: clean
      ? `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases/tag/${tag}`
      : `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases`,
    setupCnbUrl: clean
      ? `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases/download/${tag}/Tools3000-${tag}-Setup.exe`
      : `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases`,
    portableCnbUrl: clean
      ? `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases/download/${tag}/Tools3000-${tag}-win-x64-portable.zip`
      : `${CNB_MIRROR_ORIGIN}/${REPO_OWNER}/${REPO_NAME}/-/releases`,
    setupMirrorUrl: clean
      ? `${MIRROR_ORIGIN}/releases/${tag}/Tools3000-${tag}-Setup.exe`
      : `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest`,
    portableMirrorUrl: clean
      ? `${MIRROR_ORIGIN}/releases/${tag}/Tools3000-${tag}-win-x64-portable.zip`
      : `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest`,
    setupGithubUrl: clean
      ? `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/download/${tag}/Tools3000-${tag}-Setup.exe`
      : `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest`,
    portableGithubUrl: clean
      ? `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/download/${tag}/Tools3000-${tag}-win-x64-portable.zip`
      : `https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/latest`,
  };
}
