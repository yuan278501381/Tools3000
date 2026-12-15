import type React from 'react';

export type SearchToolConfidence = 'exact' | 'keyword' | 'likely';

export interface SearchToolAction {
  id: string;
  labelKey: string;
  labelFallback: string;
  descriptionKey?: string;
  descriptionFallback?: string;
  shortcutHint?: string;
  kind: 'open' | 'instant' | 'open_tool';
  /** 仅 open_tool 类型动作使用：跳转到指定其他工具插件及其初始载荷 */
  targetToolId?: string;
  targetPayload?: string;
  /** 仅 instant 类型动作实现：返回要复制到剪贴板的文本（或 null 表示无需复制） */
  execute?: (payload: string) => { copyText?: string; toastKey?: string; toastFallback?: string } | null;
}

export interface SearchToolMatch {
  toolId: string;
  badgeKey: string;
  badgeFallback: string;
  titleKey: string;
  titleFallback: string;
  summary: string;
  confidence: SearchToolConfidence;
  payload: string;
  isError?: boolean;
  errorSummary?: string;
  actions: SearchToolAction[];
  defaultActionId: string;
}

export interface SearchToolPanelProps {
  initialPayload: string;
  isMaximized: boolean;
  isPinned: boolean;
  onToggleMaximized: () => void;
  onTogglePin: () => void;
  onCopyText: (text: string) => void;
  onSwitchTool?: (toolId: string, payload: string) => void;
  onClose: () => void;
}

export interface SearchToolMatchInput {
  query: string;
  pastedPayload: string | null;
}

export interface SearchToolPlugin {
  id: string;
  /** 返回 true 表示该插件愿意接管本次粘贴的原始多行/大文本，避免灌入单行搜索输入框 */
  shouldCapturePaste?: (rawText: string) => boolean;
  /** 为已接管的粘贴文本生成输入框胶囊标签（如 "JSON" / "2.4 KB"） */
  describeCapturedPaste?: (rawText: string) => { label: string; sizeLabel: string } | null;
  /** 实时匹配当前查询词或粘贴载荷 */
  match: (input: SearchToolMatchInput) => SearchToolMatch | null;
  /** 工具工作台组件 */
  Panel: React.ComponentType<SearchToolPanelProps>;
}
