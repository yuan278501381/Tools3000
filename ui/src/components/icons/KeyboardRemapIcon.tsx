/* ─────────────────────────────────────────────────────────────────────────────
 * KeyboardRemapIcon — 键盘映射专属精工矢量图标 (Lucide 24x24 规范兼容)
 *
 * 视觉隐喻:
 *   - 左上物理键帽 (源按键) + 右下物理键帽 (映射目标键)
 *   - 右上与左下双向圆角转向箭头，精确传达「按键 A <-> 按键 B 映射」
 *   - 在 16px 侧边栏、18px 托盘、20px Hero 卡片均保持像素级清晰度，
 *     且与 Keyboard (按键回显) / Command (快捷键总览) 零视觉撞车
 * ───────────────────────────────────────────────────────────────────────────── */

import { forwardRef } from 'react';
import type { LucideIcon, LucideProps } from 'lucide-react';

export const KeyboardRemapIcon: LucideIcon = forwardRef<SVGSVGElement, LucideProps>(
  (
    {
      color = 'currentColor',
      size = 24,
      strokeWidth = 2,
      absoluteStrokeWidth = false,
      className,
      children,
      ...rest
    },
    ref,
  ) => {
    const resolvedStrokeWidth = absoluteStrokeWidth
      ? (Number(strokeWidth) * 24) / Number(size)
      : strokeWidth;

    return (
      <svg
        ref={ref}
        xmlns="http://www.w3.org/2000/svg"
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke={color}
        strokeWidth={resolvedStrokeWidth}
        strokeLinecap="round"
        strokeLinejoin="round"
        className={className ? `lucide lucide-keyboard-remap ${className}` : 'lucide lucide-keyboard-remap'}
        {...rest}
      >
        {/* 左上物理键帽 (源键) */}
        <rect x="2.5" y="2.5" width="8.5" height="8.5" rx="2" />
        <path d="M6.75 6.75h.01" />
        {/* 右下物理键帽 (目标键) */}
        <rect x="13" y="13" width="8.5" height="8.5" rx="2" />
        <path d="M16.25 17.25h2" />
        {/* 右上映射流向箭头 (源键 -> 目标键) */}
        <path d="M14 5.5h1.5a2 2 0 0 1 2 2v2" />
        <path d="m15.5 7.5 2 2 2-2" />
        {/* 左下回环映射箭头 (目标键 -> 源键) */}
        <path d="M10 18.5H8.5a2 2 0 0 1-2-2v-2" />
        <path d="m4.5 16.5 2-2 2 2" />
        {children}
      </svg>
    );
  },
);

KeyboardRemapIcon.displayName = 'KeyboardRemapIcon';
