// ─────────────────────────────────────────────────────────────────────────────
// i18n.rs — 16 语种单一事实源（编译期从 i18n/locales/*.json 生成）
//           + 自定义语言包 (.t3klang.json) 运行期热覆盖 + RTL 与字族解析
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipboardLanguage {
    ZhCN,
    ZhTW,
    EnUS,
    JaJP,
    KoKR,
    RuRU,
    PtBR,
    EsES,
    DeDE,
    FrFR,
    PlPL,
    TrTR,
    ViVN,
    ItIT,
    IdID,
    ArSA,
}

include!(concat!(env!("OUT_DIR"), "/generated_i18n.rs"));

impl ClipboardLanguage {
    pub const ALL: [ClipboardLanguage; 16] = [
        Self::ZhCN,
        Self::ZhTW,
        Self::EnUS,
        Self::JaJP,
        Self::KoKR,
        Self::RuRU,
        Self::PtBR,
        Self::EsES,
        Self::DeDE,
        Self::FrFR,
        Self::PlPL,
        Self::TrTR,
        Self::ViVN,
        Self::ItIT,
        Self::IdID,
        Self::ArSA,
    ];

    pub fn from_tag(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
        match norm.as_str() {
            "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "zh-hant-hk"
            | "zh-hant-mo" | "tw" | "cht" => Self::ZhTW,
            "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-hans-sg" | "chs" => {
                Self::ZhCN
            }
            "en" | "en-us" | "en-gb" => Self::EnUS,
            "ja" | "ja-jp" | "jp" => Self::JaJP,
            "ko" | "ko-kr" | "kr" => Self::KoKR,
            "ru" | "ru-ru" => Self::RuRU,
            "pt" | "pt-br" | "pt-pt" => Self::PtBR,
            "es" | "es-es" | "es-419" | "es-mx" => Self::EsES,
            "de" | "de-de" | "de-at" | "de-ch" => Self::DeDE,
            "fr" | "fr-fr" | "fr-ca" | "fr-ch" => Self::FrFR,
            "pl" | "pl-pl" => Self::PlPL,
            "tr" | "tr-tr" => Self::TrTR,
            "vi" | "vi-vn" => Self::ViVN,
            "it" | "it-it" => Self::ItIT,
            "id" | "id-id" | "in" | "in-id" => Self::IdID,
            "ar" | "ar-sa" | "ar-eg" | "ar-ae" => Self::ArSA,
            _ => {
                if norm.starts_with("zh-hant")
                    || norm.starts_with("zh-tw")
                    || norm.starts_with("zh-hk")
                    || norm.starts_with("zh-mo")
                {
                    Self::ZhTW
                } else if norm.starts_with("zh-") {
                    Self::ZhCN
                } else if norm.starts_with("ja-") {
                    Self::JaJP
                } else if norm.starts_with("ko-") {
                    Self::KoKR
                } else if norm.starts_with("ru-") {
                    Self::RuRU
                } else if norm.starts_with("pt-") {
                    Self::PtBR
                } else if norm.starts_with("es-") {
                    Self::EsES
                } else if norm.starts_with("de-") {
                    Self::DeDE
                } else if norm.starts_with("fr-") {
                    Self::FrFR
                } else if norm.starts_with("pl-") {
                    Self::PlPL
                } else if norm.starts_with("tr-") {
                    Self::TrTR
                } else if norm.starts_with("vi-") {
                    Self::ViVN
                } else if norm.starts_with("it-") {
                    Self::ItIT
                } else if norm.starts_with("id-") {
                    Self::IdID
                } else if norm.starts_with("ar-") {
                    Self::ArSA
                } else {
                    Self::EnUS
                }
            }
        }
    }

    pub fn is_rtl(self) -> bool {
        matches!(self, Self::ArSA)
    }

    /// 16 语种字体栈：
    /// - 简体中文优先使用已注册的思源黑体 500，回退 Microsoft YaHei UI；
    /// - 其余 15 语种走各自 Windows 原生字族。
    pub fn primary_font_family(self, noto_sc_family: Option<&str>) -> &str {
        match self {
            Self::ZhCN => noto_sc_family.unwrap_or("Microsoft YaHei UI"),
            Self::ZhTW => "Microsoft JhengHei UI",
            Self::JaJP => "Yu Gothic UI",
            Self::KoKR => "Malgun Gothic",
            Self::ArSA => "Segoe UI",
            _ => "Segoe UI",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocaleBundle {
    pub lang: ClipboardLanguage,
    pub is_rtl: bool,
    pub overrides: HashMap<String, String>,
}

impl Default for LocaleBundle {
    fn default() -> Self {
        Self {
            lang: ClipboardLanguage::EnUS,
            is_rtl: false,
            overrides: HashMap::new(),
        }
    }
}

pub const EXTRA_CLIPBOARD_KEYS: &[&str] = &[
    "clearHistoryBtn",
    "clearHistoryShort",
    "confirmClearHistoryBtn",
    "historyClearedToast",
    "copiedToast",
    "densityComfortable",
    "densityStandard",
    "densityCompact",
    "tooltipListDensity",
    "densityScopeHintText",
    "densityScopeHintEnableBtn",
    "densityScopeHintKeepBtn",
    "actionEditNote",
    "addNoteHint",
    "notePlaceholder",
    "noteSavedToast",
    "trashTitle",
    "trashTooltip",
    "trashExitTooltip",
    "trashStatusSummary",
    "trashRestoreBtn",
    "trashRestoreAllBtn",
    "trashPurgeBtn",
    "trashEmptyBtn",
    "trashConfirmEmptyBtn",
    "trashEmptyHint",
    "trashRemainDays",
    "trashRemainHours",
    "trashRemainSoon",
    "undoTrashedSingle",
    "undoTrashedMulti",
    "undoActionBtn",
    "trashRestoredToast",
    "trashPurgedToast",
    "trashEmptiedToast",
    "actionPinMoveTop",
    "actionPinMoveUp",
    "actionPinMoveDown",
    "tipDragReorderPinned",
    "reannotateImageBtn",
    "editableLayersBadge",
];

pub fn lookup_extra_builtin(lang: ClipboardLanguage, key: &str) -> &'static str {
    match lang {
        ClipboardLanguage::ZhCN => match key {
            "clearHistoryBtn" => "清空历史（保留置顶）",
            "clearHistoryShort" => "清空",
            "confirmClearHistoryBtn" => "确认清空",
            "historyClearedToast" => "已清空非置顶历史",
            "copiedToast" => "已复制到剪贴板",
            "densityComfortable" => "舒适卡片",
            "densityStandard" => "标准双行",
            "densityCompact" => "紧凑单行",
            "tooltipListDensity" => "切换列表密度",
            "densityScopeHintText" => {
                "要按分类记住各自密度吗？（如全部紧凑、图片舒适）· 可随时在「设置 → 剪贴板」修改"
            }
            "densityScopeHintEnableBtn" => "开启分栏记忆",
            "densityScopeHintKeepBtn" => "保持统一",
            "actionEditNote" => "编辑备注 (F2)",
            "addNoteHint" => "添加备注 (F2)...",
            "notePlaceholder" => "输入自定义备注，留空清除（另存图片优先使用此名）",
            "noteSavedToast" => "备注已更新",
            "trashTitle" => "回收站",
            "trashTooltip" => "回收站",
            "trashExitTooltip" => "返回历史记录 (Esc)",
            "trashStatusSummary" => "共 {{count}} 项 · {{days}} 天后自动清理",
            "trashRestoreBtn" => "还原",
            "trashRestoreAllBtn" => "全部还原",
            "trashPurgeBtn" => "彻底删除",
            "trashEmptyBtn" => "清空回收站",
            "trashConfirmEmptyBtn" => "确认清空",
            "trashEmptyHint" => "回收站为空。删除的条目会在此安全暂存，可随时无损还原。",
            "trashRemainDays" => "剩余 {{n}} 天",
            "trashRemainHours" => "剩余 {{n}} 小时",
            "trashRemainSoon" => "即将清理",
            "undoTrashedSingle" => "已移入回收站",
            "undoTrashedMulti" => "已将 {{count}} 项移入回收站",
            "undoActionBtn" => "撤销 (Ctrl+Z)",
            "trashRestoredToast" => "已还原 {{count}} 项",
            "trashPurgedToast" => "已彻底删除",
            "trashEmptiedToast" => "回收站已清空",
            "actionPinMoveTop" => "移至最顶 (Alt+Home)",
            "actionPinMoveUp" => "上移一位 (Alt+↑)",
            "actionPinMoveDown" => "下移一位 (Alt+↓)",
            "tipDragReorderPinned" => "拖动调整置顶顺序 (Alt+↑/↓)",
            "reannotateImageBtn" => "重新标注",
            "editableLayersBadge" => "可编辑图层",
            _ => "",
        },
        ClipboardLanguage::ZhTW => match key {
            "clearHistoryBtn" => "清空歷史（保留釘選）",
            "clearHistoryShort" => "清空",
            "confirmClearHistoryBtn" => "確認清空",
            "historyClearedToast" => "已清空未釘選歷史",
            "copiedToast" => "已複製到剪貼簿",
            "densityComfortable" => "舒適卡片",
            "densityStandard" => "標準雙行",
            "densityCompact" => "緊湊單行",
            "tooltipListDensity" => "切換清單密度",
            "densityScopeHintText" => {
                "要按分類記住各自密度嗎？（如全部緊湊、圖片舒適）· 可隨時在「設定 → 剪貼簿」修改"
            }
            "densityScopeHintEnableBtn" => "開啟分類記憶",
            "densityScopeHintKeepBtn" => "保持統一",
            "actionEditNote" => "編輯備註 (F2)",
            "addNoteHint" => "新增備註 (F2)...",
            "notePlaceholder" => "輸入自訂備註，留空清除（另存圖片優先使用此名稱）",
            "noteSavedToast" => "備註已更新",
            "trashTitle" => "資源回收筒",
            "trashTooltip" => "資源回收筒",
            "trashExitTooltip" => "返回歷史紀錄 (Esc)",
            "trashStatusSummary" => "共 {{count}} 項 · {{days}} 天後自動清理",
            "trashRestoreBtn" => "還原",
            "trashRestoreAllBtn" => "全部還原",
            "trashPurgeBtn" => "永久刪除",
            "trashEmptyBtn" => "清空回收筒",
            "trashConfirmEmptyBtn" => "確認清空",
            "trashEmptyHint" => "資源回收筒為空。刪除的項目會在此安全暫存，隨時可無損還原。",
            "trashRemainDays" => "剩餘 {{n}} 天",
            "trashRemainHours" => "剩餘 {{n}} 小時",
            "trashRemainSoon" => "即將清理",
            "undoTrashedSingle" => "已移至資源回收筒",
            "undoTrashedMulti" => "已將 {{count}} 項移至資源回收筒",
            "undoActionBtn" => "復原 (Ctrl+Z)",
            "trashRestoredToast" => "已還原 {{count}} 項",
            "trashPurgedToast" => "已永久刪除",
            "trashEmptiedToast" => "資源回收筒已清空",
            "actionPinMoveTop" => "移至最頂 (Alt+Home)",
            "actionPinMoveUp" => "上移一位 (Alt+↑)",
            "actionPinMoveDown" => "下移一位 (Alt+↓)",
            "tipDragReorderPinned" => "拖曳調整釘選順序 (Alt+↑/↓)",
            "reannotateImageBtn" => "重新標註",
            "editableLayersBadge" => "可編輯圖層",
            _ => "",
        },
        ClipboardLanguage::EnUS => match key {
            "clearHistoryBtn" => "Clear history (keep pinned)",
            "clearHistoryShort" => "Clear",
            "confirmClearHistoryBtn" => "Confirm Clear",
            "historyClearedToast" => "Cleared unpinned history",
            "copiedToast" => "Copied to clipboard",
            "densityComfortable" => "Comfortable",
            "densityStandard" => "Standard",
            "densityCompact" => "Compact",
            "tooltipListDensity" => "Switch list density",
            "densityScopeHintText" => {
                "Remember density per category (e.g. Compact for All, Comfortable for Images)? Change anytime in Settings → Clipboard."
            }
            "densityScopeHintEnableBtn" => "Enable Per-Category",
            "densityScopeHintKeepBtn" => "Keep Unified",
            "actionEditNote" => "Edit Note (F2)",
            "addNoteHint" => "Add note (F2)...",
            "notePlaceholder" => "Enter custom note, leave empty to clear",
            "noteSavedToast" => "Note updated",
            "trashTitle" => "Trash",
            "trashTooltip" => "Trash Bin",
            "trashExitTooltip" => "Back to History (Esc)",
            "trashStatusSummary" => "{{count}} items · Auto-clean in {{days}}d",
            "trashRestoreBtn" => "Restore",
            "trashRestoreAllBtn" => "Restore All",
            "trashPurgeBtn" => "Delete Permanently",
            "trashEmptyBtn" => "Empty Trash",
            "trashConfirmEmptyBtn" => "Confirm Empty",
            "trashEmptyHint" => {
                "Trash is empty. Deleted items stay here safely and can be restored anytime."
            }
            "trashRemainDays" => "{{n}}d left",
            "trashRemainHours" => "{{n}}h left",
            "trashRemainSoon" => "< 1h left",
            "undoTrashedSingle" => "Moved to trash",
            "undoTrashedMulti" => "Moved {{count}} items to trash",
            "undoActionBtn" => "Undo (Ctrl+Z)",
            "trashRestoredToast" => "Restored {{count}} items",
            "trashPurgedToast" => "Permanently deleted",
            "trashEmptiedToast" => "Trash emptied",
            "actionPinMoveTop" => "Move to Top (Alt+Home)",
            "actionPinMoveUp" => "Move Up (Alt+↑)",
            "actionPinMoveDown" => "Move Down (Alt+↓)",
            "tipDragReorderPinned" => "Drag to reorder pinned items (Alt+↑/↓)",
            "reannotateImageBtn" => "Re-annotate",
            "editableLayersBadge" => "Editable Layers",
            _ => "",
        },
        ClipboardLanguage::JaJP => match key {
            "clearHistoryBtn" => "履歴をクリア（ピン留めを保持）",
            "clearHistoryShort" => "クリア",
            "confirmClearHistoryBtn" => "クリア確認",
            "historyClearedToast" => "ピン留め以外の履歴をクリアしました",
            "copiedToast" => "クリップボードにコピーしました",
            "densityComfortable" => "ゆったり",
            "densityStandard" => "標準",
            "densityCompact" => "コンパクト",
            "tooltipListDensity" => "リスト密度を切り替え",
            "densityScopeHintText" => {
                "カテゴリごとにリスト密度を記憶しますか？（例：すべてはコンパクト、画像はゆったり）設定 → クリップボードでいつでも変更可能。"
            }
            "densityScopeHintEnableBtn" => "カテゴリ別に記憶",
            "densityScopeHintKeepBtn" => "統一を維持",
            "actionEditNote" => "メモを編集 (F2)",
            "addNoteHint" => "メモを追加 (F2)...",
            "notePlaceholder" => "カスタムメモを入力（空欄でクリア）",
            "noteSavedToast" => "メモを更新しました",
            "trashTitle" => "ゴミ箱",
            "trashTooltip" => "ゴミ箱",
            "trashExitTooltip" => "履歴に戻る (Esc)",
            "trashStatusSummary" => "全 {{count}} 件 · {{days}} 日後に自動削除",
            "trashRestoreBtn" => "復元",
            "trashRestoreAllBtn" => "すべて復元",
            "trashPurgeBtn" => "完全に削除",
            "trashEmptyBtn" => "ゴミ箱を空にする",
            "trashConfirmEmptyBtn" => "空にする確認",
            "trashEmptyHint" => {
                "ゴミ箱は空です。削除した項目はここに一時保管され、いつでも復元できます。"
            }
            "trashRemainDays" => "残り {{n}} 日",
            "trashRemainHours" => "残り {{n}} 時間",
            "trashRemainSoon" => "まもなく削除",
            "undoTrashedSingle" => "ゴミ箱に移動しました",
            "undoTrashedMulti" => "{{count}} 件をゴミ箱に移動しました",
            "undoActionBtn" => "元に戻す (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} 件を復元しました",
            "trashPurgedToast" => "完全に削除しました",
            "trashEmptiedToast" => "ゴミ箱を空にしました",
            "actionPinMoveTop" => "一番上へ移動 (Alt+Home)",
            "actionPinMoveUp" => "1つ上へ移動 (Alt+↑)",
            "actionPinMoveDown" => "1つ下へ移動 (Alt+↓)",
            "tipDragReorderPinned" => "ドラッグでピン留め順を変更 (Alt+↑/↓)",
            "reannotateImageBtn" => "再注釈",
            "editableLayersBadge" => "編集可能レイヤー",
            _ => "",
        },
        ClipboardLanguage::KoKR => match key {
            "clearHistoryBtn" => "기록 지우기 (고정 항목 유지)",
            "clearHistoryShort" => "비우기",
            "confirmClearHistoryBtn" => "지우기 확인",
            "historyClearedToast" => "고정되지 않은 기록을 지웠습니다",
            "copiedToast" => "클립보드에 복사되었습니다",
            "densityComfortable" => "여유롭게",
            "densityStandard" => "표준",
            "densityCompact" => "간략히",
            "tooltipListDensity" => "목록 밀도 전환",
            "densityScopeHintText" => {
                "카테고리별로 목록 밀도를 따로 기억할까요? (예: 전체는 간략히, 이미지는 여유롭게) 설정 → 클립보드에서 언제든 변경 가능합니다."
            }
            "densityScopeHintEnableBtn" => "카테고리별 기억 켜기",
            "densityScopeHintKeepBtn" => "통일 유지",
            "actionEditNote" => "메모 편집 (F2)",
            "addNoteHint" => "메모 추가 (F2)...",
            "notePlaceholder" => "사용자 지정 메모 입력 (비워 두면 삭제)",
            "noteSavedToast" => "메모가 업데이트되었습니다",
            "trashTitle" => "휴지통",
            "trashTooltip" => "휴지통",
            "trashExitTooltip" => "기록으로 돌아가기 (Esc)",
            "trashStatusSummary" => "총 {{count}}개 · {{days}}일 후 자동 삭제",
            "trashRestoreBtn" => "복원",
            "trashRestoreAllBtn" => "모두 복원",
            "trashPurgeBtn" => "영구 삭제",
            "trashEmptyBtn" => "휴지통 비우기",
            "trashConfirmEmptyBtn" => "비우기 확인",
            "trashEmptyHint" => {
                "휴지통이 비어 있습니다. 삭제된 항목은 여기에 안전하게 보관되며 언제든 복원할 수 있습니다."
            }
            "trashRemainDays" => "{{n}}일 남음",
            "trashRemainHours" => "{{n}}시간 남음",
            "trashRemainSoon" => "곧 삭제됨",
            "undoTrashedSingle" => "휴지통으로 이동됨",
            "undoTrashedMulti" => "{{count}}개 항목을 휴지통으로 이동함",
            "undoActionBtn" => "실행 취소 (Ctrl+Z)",
            "trashRestoredToast" => "{{count}}개 항목을 복원했습니다",
            "trashPurgedToast" => "영구 삭제되었습니다",
            "trashEmptiedToast" => "휴지통을 비웠습니다",
            "actionPinMoveTop" => "맨 위로 이동 (Alt+Home)",
            "actionPinMoveUp" => "위로 이동 (Alt+↑)",
            "actionPinMoveDown" => "아래로 이동 (Alt+↓)",
            "tipDragReorderPinned" => "드래그하여 고정 순서 변경 (Alt+↑/↓)",
            "reannotateImageBtn" => "다시 주석",
            "editableLayersBadge" => "편집 가능 레이어",
            _ => "",
        },
        ClipboardLanguage::RuRU => match key {
            "clearHistoryBtn" => "Очистить историю (сохранить закреплённые)",
            "clearHistoryShort" => "Очистить",
            "confirmClearHistoryBtn" => "Подтвердить",
            "historyClearedToast" => "Незакреплённая история очищена",
            "copiedToast" => "Скопировано в буфер обмена",
            "densityComfortable" => "Просторный",
            "densityStandard" => "Стандартный",
            "densityCompact" => "Компактный",
            "tooltipListDensity" => "Переключить плотность списка",
            "densityScopeHintText" => {
                "Запоминать плотность для каждой категории отдельно? Можно изменить в Настройки → Буфер обмена."
            }
            "densityScopeHintEnableBtn" => "По категориям",
            "densityScopeHintKeepBtn" => "Оставить единой",
            "actionEditNote" => "Изменить заметку (F2)",
            "addNoteHint" => "Добавить заметку (F2)...",
            "notePlaceholder" => "Введите заметку или оставьте пустым для очистки",
            "noteSavedToast" => "Заметка обновлена",
            "trashTitle" => "Корзина",
            "trashTooltip" => "Корзина",
            "trashExitTooltip" => "Назад к истории (Esc)",
            "trashStatusSummary" => "Всего {{count}} · автоочистка через {{days}} дн.",
            "trashRestoreBtn" => "Восстановить",
            "trashRestoreAllBtn" => "Восстановить все",
            "trashPurgeBtn" => "Удалить навсегда",
            "trashEmptyBtn" => "Очистить корзину",
            "trashConfirmEmptyBtn" => "Подтвердить очистку",
            "trashEmptyHint" => {
                "Корзина пуста. Удалённые элементы безопасно хранятся здесь и могут быть восстановлены."
            }
            "trashRemainDays" => "Осталось {{n}} дн.",
            "trashRemainHours" => "Осталось {{n}} ч.",
            "trashRemainSoon" => "Скоро очистка",
            "undoTrashedSingle" => "Перемещено в корзину",
            "undoTrashedMulti" => "В корзину перемещено: {{count}}",
            "undoActionBtn" => "Отменить (Ctrl+Z)",
            "trashRestoredToast" => "Восстановлено: {{count}}",
            "trashPurgedToast" => "Удалено навсегда",
            "trashEmptiedToast" => "Корзина очищена",
            "actionPinMoveTop" => "В начало списка (Alt+Home)",
            "actionPinMoveUp" => "Переместить вверх (Alt+↑)",
            "actionPinMoveDown" => "Переместить вниз (Alt+↓)",
            "tipDragReorderPinned" => "Перетащите для смены порядка (Alt+↑/↓)",
            "reannotateImageBtn" => "Аннотировать снова",
            "editableLayersBadge" => "Редактируемые слои",
            _ => "",
        },
        ClipboardLanguage::PtBR => match key {
            "clearHistoryBtn" => "Limpar histórico (manter fixados)",
            "clearHistoryShort" => "Limpar",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Histórico não fixado limpo",
            "copiedToast" => "Copiado para a área de transferência",
            "densityComfortable" => "Confortável",
            "densityStandard" => "Padrão",
            "densityCompact" => "Compacto",
            "tooltipListDensity" => "Alternar densidade da lista",
            "densityScopeHintText" => {
                "Lembrar a densidade por categoria (ex.: Compacto em Tudo, Confortável em Imagens)? Altere quando quiser em Configurações → Área de transferência."
            }
            "densityScopeHintEnableBtn" => "Ativar por categoria",
            "densityScopeHintKeepBtn" => "Manter unificada",
            "actionEditNote" => "Editar nota (F2)",
            "addNoteHint" => "Adicionar nota (F2)...",
            "notePlaceholder" => "Digite uma nota personalizada ou deixe vazio para limpar",
            "noteSavedToast" => "Nota atualizada",
            "trashTitle" => "Lixeira",
            "trashTooltip" => "Lixeira",
            "trashExitTooltip" => "Voltar ao histórico (Esc)",
            "trashStatusSummary" => "{{count}} itens · Limpeza automática em {{days}}d",
            "trashRestoreBtn" => "Restaurar",
            "trashRestoreAllBtn" => "Restaurar tudo",
            "trashPurgeBtn" => "Excluir permanentemente",
            "trashEmptyBtn" => "Esvaziar lixeira",
            "trashConfirmEmptyBtn" => "Confirmar esvaziamento",
            "trashEmptyHint" => {
                "A lixeira está vazia. Itens excluídos ficam guardados aqui com segurança para restauração."
            }
            "trashRemainDays" => "{{n}}d restantes",
            "trashRemainHours" => "{{n}}h restantes",
            "trashRemainSoon" => "< 1h restante",
            "undoTrashedSingle" => "Movido para a lixeira",
            "undoTrashedMulti" => "{{count}} itens movidos para a lixeira",
            "undoActionBtn" => "Desfazer (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} itens restaurados",
            "trashPurgedToast" => "Excluído permanentemente",
            "trashEmptiedToast" => "Lixeira esvaziada",
            "actionPinMoveTop" => "Mover para o topo (Alt+Home)",
            "actionPinMoveUp" => "Mover para cima (Alt+↑)",
            "actionPinMoveDown" => "Mover para baixo (Alt+↓)",
            "tipDragReorderPinned" => "Arraste para reordenar fixados (Alt+↑/↓)",
            "reannotateImageBtn" => "Reanotar",
            "editableLayersBadge" => "Camadas editáveis",
            _ => "",
        },
        ClipboardLanguage::EsES => match key {
            "clearHistoryBtn" => "Limpiar historial (mantener fijados)",
            "clearHistoryShort" => "Limpiar",
            "confirmClearHistoryBtn" => "Confirmar",
            "historyClearedToast" => "Historial no fijado limpiado",
            "copiedToast" => "Copiado al portapapeles",
            "densityComfortable" => "Cómoda",
            "densityStandard" => "Estándar",
            "densityCompact" => "Compacta",
            "tooltipListDensity" => "Cambiar densidad de la lista",
            "densityScopeHintText" => {
                "¿Recordar la densidad por categoría (p. ej., Compacta en Todo, Cómoda en Imágenes)? Cámbialo en Configuración → Portapapeles."
            }
            "densityScopeHintEnableBtn" => "Activar por categoría",
            "densityScopeHintKeepBtn" => "Mantener unificada",
            "actionEditNote" => "Editar nota (F2)",
            "addNoteHint" => "Añadir nota (F2)...",
            "notePlaceholder" => "Escribe una nota o déjalo vacío para borrar",
            "noteSavedToast" => "Nota actualizada",
            "trashTitle" => "Papelera",
            "trashTooltip" => "Papelera",
            "trashExitTooltip" => "Volver al historial (Esc)",
            "trashStatusSummary" => "{{count}} elementos · Limpieza automática en {{days}}d",
            "trashRestoreBtn" => "Restaurar",
            "trashRestoreAllBtn" => "Restaurar todo",
            "trashPurgeBtn" => "Eliminar definitivamente",
            "trashEmptyBtn" => "Vaciar papelera",
            "trashConfirmEmptyBtn" => "Confirmar vaciado",
            "trashEmptyHint" => {
                "La papelera está vacía. Los elementos eliminados se guardan aquí y pueden restaurarse."
            }
            "trashRemainDays" => "Quedan {{n}}d",
            "trashRemainHours" => "Quedan {{n}}h",
            "trashRemainSoon" => "< 1h restante",
            "undoTrashedSingle" => "Movido a la papelera",
            "undoTrashedMulti" => "{{count}} elementos movidos a la papelera",
            "undoActionBtn" => "Deshacer (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} elementos restaurados",
            "trashPurgedToast" => "Eliminado definitivamente",
            "trashEmptiedToast" => "Papelera vaciada",
            "actionPinMoveTop" => "Mover al principio (Alt+Home)",
            "actionPinMoveUp" => "Subir (Alt+↑)",
            "actionPinMoveDown" => "Bajar (Alt+↓)",
            "tipDragReorderPinned" => "Arrastra para reordenar fijados (Alt+↑/↓)",
            "reannotateImageBtn" => "Reanotar",
            "editableLayersBadge" => "Capas editables",
            _ => "",
        },
        ClipboardLanguage::DeDE => match key {
            "clearHistoryBtn" => "Verlauf leeren (Angeheftete behalten)",
            "clearHistoryShort" => "Leeren",
            "confirmClearHistoryBtn" => "Bestätigen",
            "historyClearedToast" => "Nicht angehefteter Verlauf geleert",
            "copiedToast" => "In die Zwischenablage kopiert",
            "densityComfortable" => "Komfortabel",
            "densityStandard" => "Standardansicht",
            "densityCompact" => "Kompakt",
            "tooltipListDensity" => "Listendichte wechseln",
            "densityScopeHintText" => {
                "Listendichte je Kategorie getrennt merken (z. B. Kompakt für Alle, Komfortabel für Bilder)? Jederzeit unter Einstellungen → Zwischenablage änderbar."
            }
            "densityScopeHintEnableBtn" => "Pro Kategorie aktivieren",
            "densityScopeHintKeepBtn" => "Einheitlich behalten",
            "actionEditNote" => "Notiz bearbeiten (F2)",
            "addNoteHint" => "Notiz hinzufügen (F2)...",
            "notePlaceholder" => "Eigene Notiz eingeben, leer lassen zum Löschen",
            "noteSavedToast" => "Notiz aktualisiert",
            "trashTitle" => "Papierkorb",
            "trashTooltip" => "Papierkorb",
            "trashExitTooltip" => "Zurück zum Verlauf (Esc)",
            "trashStatusSummary" => "{{count}} Einträge · Autom. Bereinigung nach {{days}} T.",
            "trashRestoreBtn" => "Wiederherstellen",
            "trashRestoreAllBtn" => "Alle wiederherstellen",
            "trashPurgeBtn" => "Endgültig löschen",
            "trashEmptyBtn" => "Papierkorb leeren",
            "trashConfirmEmptyBtn" => "Leeren bestätigen",
            "trashEmptyHint" => {
                "Der Papierkorb ist leer. Gelöschte Einträge bleiben hier sicher wiederherstellbar."
            }
            "trashRemainDays" => "Noch {{n}} T.",
            "trashRemainHours" => "Noch {{n}} Std.",
            "trashRemainSoon" => "< 1 Std.",
            "undoTrashedSingle" => "In den Papierkorb verschoben",
            "undoTrashedMulti" => "{{count}} Einträge in den Papierkorb verschoben",
            "undoActionBtn" => "Rückgängig (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} Einträge wiederhergestellt",
            "trashPurgedToast" => "Endgültig gelöscht",
            "trashEmptiedToast" => "Papierkorb geleert",
            "actionPinMoveTop" => "Ganz nach oben (Alt+Home)",
            "actionPinMoveUp" => "Nach oben (Alt+↑)",
            "actionPinMoveDown" => "Nach unten (Alt+↓)",
            "tipDragReorderPinned" => "Ziehen zum Sortieren (Alt+↑/↓)",
            "reannotateImageBtn" => "Erneut annotieren",
            "editableLayersBadge" => "Bearbeitbare Ebenen",
            _ => "",
        },
        ClipboardLanguage::FrFR => match key {
            "clearHistoryBtn" => "Effacer l'historique (garder les épinglés)",
            "clearHistoryShort" => "Effacer",
            "confirmClearHistoryBtn" => "Confirmer",
            "historyClearedToast" => "Historique non épinglé effacé",
            "copiedToast" => "Copié dans le presse-papiers",
            "densityComfortable" => "Confortable",
            "densityStandard" => "Vue standard",
            "densityCompact" => "Vue compacte",
            "tooltipListDensity" => "Changer la densité de la liste",
            "densityScopeHintText" => {
                "Mémoriser la densité par catégorie (ex. Compacte pour Tout, Confortable pour Images) ? Modifiable dans Paramètres → Presse-papiers."
            }
            "densityScopeHintEnableBtn" => "Activer par catégorie",
            "densityScopeHintKeepBtn" => "Garder unifiée",
            "actionEditNote" => "Modifier la note (F2)",
            "addNoteHint" => "Ajouter une note (F2)...",
            "notePlaceholder" => "Saisissez une note, laissez vide pour effacer",
            "noteSavedToast" => "Note mise à jour",
            "trashTitle" => "Corbeille",
            "trashTooltip" => "Corbeille",
            "trashExitTooltip" => "Retour à l'historique (Esc)",
            "trashStatusSummary" => "{{count}} éléments · Purge auto dans {{days}} j",
            "trashRestoreBtn" => "Restaurer",
            "trashRestoreAllBtn" => "Tout restaurer",
            "trashPurgeBtn" => "Supprimer définitivement",
            "trashEmptyBtn" => "Vider la corbeille",
            "trashConfirmEmptyBtn" => "Confirmer le vidage",
            "trashEmptyHint" => {
                "La corbeille est vide. Les éléments supprimés y restent restaurables en toute sécurité."
            }
            "trashRemainDays" => "{{n}} j restants",
            "trashRemainHours" => "{{n}} h restantes",
            "trashRemainSoon" => "< 1 h restante",
            "undoTrashedSingle" => "Déplacé vers la corbeille",
            "undoTrashedMulti" => "{{count}} éléments déplacés vers la corbeille",
            "undoActionBtn" => "Annuler (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} éléments restaurés",
            "trashPurgedToast" => "Supprimé définitivement",
            "trashEmptiedToast" => "Corbeille vidée",
            "actionPinMoveTop" => "Placer en haut (Alt+Home)",
            "actionPinMoveUp" => "Monter (Alt+↑)",
            "actionPinMoveDown" => "Descendre (Alt+↓)",
            "tipDragReorderPinned" => "Glisser pour réordonner (Alt+↑/↓)",
            "reannotateImageBtn" => "Réannoter",
            "editableLayersBadge" => "Calques modifiables",
            _ => "",
        },
        ClipboardLanguage::PlPL => match key {
            "clearHistoryBtn" => "Wyczyść historię (zachowaj przypięte)",
            "clearHistoryShort" => "Wyczyść",
            "confirmClearHistoryBtn" => "Potwierdź",
            "historyClearedToast" => "Wyczyszczono nieprzypiętą historię",
            "copiedToast" => "Skopiowano do schowka",
            "densityComfortable" => "Komfortowy",
            "densityStandard" => "Standardowy",
            "densityCompact" => "Kompaktowy",
            "tooltipListDensity" => "Przełącz gęstość listy",
            "densityScopeHintText" => {
                "Zapamiętywać gęstość osobno dla każdej kategorii? Możesz to zmienić w Ustawienia → Schowek."
            }
            "densityScopeHintEnableBtn" => "Włącz wg kategorii",
            "densityScopeHintKeepBtn" => "Zachowaj jednolitą",
            "actionEditNote" => "Edytuj notatkę (F2)",
            "addNoteHint" => "Dodaj notatkę (F2)...",
            "notePlaceholder" => "Wpisz własną notatkę, pozostaw puste aby wyczyścić",
            "noteSavedToast" => "Notatka zaktualizowana",
            "trashTitle" => "Kosz",
            "trashTooltip" => "Kosz",
            "trashExitTooltip" => "Powrót do historii (Esc)",
            "trashStatusSummary" => "{{count}} elem. · Auto-usuwanie za {{days}} dni",
            "trashRestoreBtn" => "Przywróć",
            "trashRestoreAllBtn" => "Przywróć wszystko",
            "trashPurgeBtn" => "Usuń trwale",
            "trashEmptyBtn" => "Opróżnij kosz",
            "trashConfirmEmptyBtn" => "Potwierdź opróżnienie",
            "trashEmptyHint" => {
                "Kosz jest pusty. Usunięte elementy są tu bezpiecznie przechowywane do przywrócenia."
            }
            "trashRemainDays" => "Pozostało {{n}} dni",
            "trashRemainHours" => "Pozostało {{n}} godz.",
            "trashRemainSoon" => "< 1 godz.",
            "undoTrashedSingle" => "Przeniesiono do kosza",
            "undoTrashedMulti" => "Przeniesiono do kosza: {{count}}",
            "undoActionBtn" => "Cofnij (Ctrl+Z)",
            "trashRestoredToast" => "Przywrócono: {{count}}",
            "trashPurgedToast" => "Usunięto trwale",
            "trashEmptiedToast" => "Kosz opróżniony",
            "actionPinMoveTop" => "Przenieś na górę (Alt+Home)",
            "actionPinMoveUp" => "Przenieś w górę (Alt+↑)",
            "actionPinMoveDown" => "Przenieś w dół (Alt+↓)",
            "tipDragReorderPinned" => "Przeciągnij, aby zmienić kolejność (Alt+↑/↓)",
            "reannotateImageBtn" => "Adnotuj ponownie",
            "editableLayersBadge" => "Warstwy edytowalne",
            _ => "",
        },
        ClipboardLanguage::TrTR => match key {
            "clearHistoryBtn" => "Geçmişi temizle (sabitlenenleri koru)",
            "clearHistoryShort" => "Temizle",
            "confirmClearHistoryBtn" => "Onayla",
            "historyClearedToast" => "Sabitlenmeyen geçmiş temizlendi",
            "copiedToast" => "Panoya kopyalandı",
            "densityComfortable" => "Rahat",
            "densityStandard" => "Standart",
            "densityCompact" => "Sıkı",
            "tooltipListDensity" => "Liste yoğunluğunu değiştir",
            "densityScopeHintText" => {
                "Liste yoğunluğu kategori başına ayrı hatırlansın mı? Ayarlar → Pano bölümünden istediğiniz zaman değiştirebilirsiniz."
            }
            "densityScopeHintEnableBtn" => "Kategori Bazlı Aç",
            "densityScopeHintKeepBtn" => "Tek Düzen Kalsın",
            "actionEditNote" => "Notu düzenle (F2)",
            "addNoteHint" => "Not ekle (F2)...",
            "notePlaceholder" => "Özel not girin, temizlemek için boş bırakın",
            "noteSavedToast" => "Not güncellendi",
            "trashTitle" => "Çöp Kutusu",
            "trashTooltip" => "Çöp Kutusu",
            "trashExitTooltip" => "Geçmişe dön (Esc)",
            "trashStatusSummary" => "{{count}} öğe · {{days}} gün sonra otomatik silinir",
            "trashRestoreBtn" => "Geri Yükle",
            "trashRestoreAllBtn" => "Tümünü Geri Yükle",
            "trashPurgeBtn" => "Kalıcı Olarak Sil",
            "trashEmptyBtn" => "Çöp Kutusunu Boşalt",
            "trashConfirmEmptyBtn" => "Boşaltmayı Onayla",
            "trashEmptyHint" => {
                "Çöp kutusu boş. Silinen öğeler burada güvenle saklanır ve istenildiğinde geri yüklenir."
            }
            "trashRemainDays" => "{{n}} gün kaldı",
            "trashRemainHours" => "{{n}} sa kaldı",
            "trashRemainSoon" => "< 1 sa kaldı",
            "undoTrashedSingle" => "Çöp kutusuna taşındı",
            "undoTrashedMulti" => "{{count}} öğe çöp kutusuna taşındı",
            "undoActionBtn" => "Geri Al (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} öğe geri yüklendi",
            "trashPurgedToast" => "Kalıcı olarak silindi",
            "trashEmptiedToast" => "Çöp kutusu boşaltıldı",
            "actionPinMoveTop" => "En üste taşı (Alt+Home)",
            "actionPinMoveUp" => "Yukarı taşı (Alt+↑)",
            "actionPinMoveDown" => "Aşağı taşı (Alt+↓)",
            "tipDragReorderPinned" => "Sıralamak için sürükleyin (Alt+↑/↓)",
            "reannotateImageBtn" => "Yeniden Açıkla",
            "editableLayersBadge" => "Düzenlenebilir Katmanlar",
            _ => "",
        },
        ClipboardLanguage::ViVN => match key {
            "clearHistoryBtn" => "Xóa lịch sử (giữ mục đã ghim)",
            "clearHistoryShort" => "Xóa",
            "confirmClearHistoryBtn" => "Xác nhận xóa",
            "historyClearedToast" => "Đã xóa lịch sử chưa ghim",
            "copiedToast" => "Đã sao chép vào bảng tạm",
            "densityComfortable" => "Thoải mái",
            "densityStandard" => "Tiêu chuẩn",
            "densityCompact" => "Gọn nhẹ",
            "tooltipListDensity" => "Chuyển mật độ danh sách",
            "densityScopeHintText" => {
                "Nhớ mật độ riêng cho từng danh mục (vd: Gọn nhẹ cho Tất cả, Thoải mái cho Hình ảnh)? Đổi bất kỳ lúc nào trong Cài đặt → Bảng tạm."
            }
            "densityScopeHintEnableBtn" => "Bật theo danh mục",
            "densityScopeHintKeepBtn" => "Giữ thống nhất",
            "actionEditNote" => "Sửa ghi chú (F2)",
            "addNoteHint" => "Thêm ghi chú (F2)...",
            "notePlaceholder" => "Nhập ghi chú tùy chỉnh, để trống để xóa",
            "noteSavedToast" => "Đã cập nhật ghi chú",
            "trashTitle" => "Thùng rác",
            "trashTooltip" => "Thùng rác",
            "trashExitTooltip" => "Quay lại lịch sử (Esc)",
            "trashStatusSummary" => "{{count}} mục · Tự xóa sau {{days}} ngày",
            "trashRestoreBtn" => "Khôi phục",
            "trashRestoreAllBtn" => "Khôi phục tất cả",
            "trashPurgeBtn" => "Xóa vĩnh viễn",
            "trashEmptyBtn" => "Dọn thùng rác",
            "trashConfirmEmptyBtn" => "Xác nhận dọn",
            "trashEmptyHint" => {
                "Thùng rác trống. Các mục đã xóa được lưu an toàn tại đây để khôi phục bất kỳ lúc nào."
            }
            "trashRemainDays" => "Còn {{n}} ngày",
            "trashRemainHours" => "Còn {{n}} giờ",
            "trashRemainSoon" => "Sắp xóa",
            "undoTrashedSingle" => "Đã chuyển vào thùng rác",
            "undoTrashedMulti" => "Đã chuyển {{count}} mục vào thùng rác",
            "undoActionBtn" => "Hoàn tác (Ctrl+Z)",
            "trashRestoredToast" => "Đã khôi phục {{count}} mục",
            "trashPurgedToast" => "Đã xóa vĩnh viễn",
            "trashEmptiedToast" => "Đã dọn thùng rác",
            "actionPinMoveTop" => "Đưa lên đầu (Alt+Home)",
            "actionPinMoveUp" => "Di chuyển lên (Alt+↑)",
            "actionPinMoveDown" => "Di chuyển xuống (Alt+↓)",
            "tipDragReorderPinned" => "Kéo để sắp xếp mục đã ghim (Alt+↑/↓)",
            "reannotateImageBtn" => "Chú thích lại",
            "editableLayersBadge" => "Lớp có thể sửa",
            _ => "",
        },
        ClipboardLanguage::ItIT => match key {
            "clearHistoryBtn" => "Cancella cronologia (mantieni fissati)",
            "clearHistoryShort" => "Pulisci",
            "confirmClearHistoryBtn" => "Conferma",
            "historyClearedToast" => "Cronologia non fissata cancellata",
            "copiedToast" => "Copiato negli appunti",
            "densityComfortable" => "Comoda",
            "densityStandard" => "Predefinita",
            "densityCompact" => "Compatta",
            "tooltipListDensity" => "Cambia densità elenco",
            "densityScopeHintText" => {
                "Ricordare la densità per ogni categoria (es. Compatta per Tutto, Comoda per Immagini)? Modificabile in Impostazioni → Appunti."
            }
            "densityScopeHintEnableBtn" => "Attiva per categoria",
            "densityScopeHintKeepBtn" => "Mantieni unificata",
            "actionEditNote" => "Modifica nota (F2)",
            "addNoteHint" => "Aggiungi nota (F2)...",
            "notePlaceholder" => "Inserisci una nota, lascia vuoto per cancellare",
            "noteSavedToast" => "Nota aggiornata",
            "trashTitle" => "Cestino",
            "trashTooltip" => "Cestino",
            "trashExitTooltip" => "Torna alla cronologia (Esc)",
            "trashStatusSummary" => "{{count}} elementi · Pulizia auto tra {{days}} g",
            "trashRestoreBtn" => "Ripristina",
            "trashRestoreAllBtn" => "Ripristina tutto",
            "trashPurgeBtn" => "Elimina definitivamente",
            "trashEmptyBtn" => "Svuota cestino",
            "trashConfirmEmptyBtn" => "Conferma svuotamento",
            "trashEmptyHint" => {
                "Il cestino è vuoto. Gli elementi eliminati restano qui al sicuro e ripristinabili."
            }
            "trashRemainDays" => "{{n}} g rimasti",
            "trashRemainHours" => "{{n}} h rimaste",
            "trashRemainSoon" => "< 1 h rimasta",
            "undoTrashedSingle" => "Spostato nel cestino",
            "undoTrashedMulti" => "{{count}} elementi spostati nel cestino",
            "undoActionBtn" => "Annulla (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} elementi ripristinati",
            "trashPurgedToast" => "Eliminato definitivamente",
            "trashEmptiedToast" => "Cestino svuotato",
            "actionPinMoveTop" => "Sposta in cima (Alt+Home)",
            "actionPinMoveUp" => "Sposta su (Alt+↑)",
            "actionPinMoveDown" => "Sposta giù (Alt+↓)",
            "tipDragReorderPinned" => "Trascina per riordinare (Alt+↑/↓)",
            "reannotateImageBtn" => "Riannota",
            "editableLayersBadge" => "Livelli modificabili",
            _ => "",
        },
        ClipboardLanguage::IdID => match key {
            "clearHistoryBtn" => "Hapus riwayat (pertahankan yang disematkan)",
            "clearHistoryShort" => "Hapus",
            "confirmClearHistoryBtn" => "Konfirmasi",
            "historyClearedToast" => "Riwayat tidak disematkan dihapus",
            "copiedToast" => "Disalin ke papan klip",
            "densityComfortable" => "Nyaman",
            "densityStandard" => "Standar",
            "densityCompact" => "Ringkas",
            "tooltipListDensity" => "Ubah kepadatan daftar",
            "densityScopeHintText" => {
                "Ingat kepadatan terpisah untuk tiap kategori (mis. Ringkas untuk Semua, Nyaman untuk Gambar)? Ubah kapan saja di Pengaturan → Papan Klip."
            }
            "densityScopeHintEnableBtn" => "Aktifkan per Kategori",
            "densityScopeHintKeepBtn" => "Tetap Seragam",
            "actionEditNote" => "Edit catatan (F2)",
            "addNoteHint" => "Tambah catatan (F2)...",
            "notePlaceholder" => "Masukkan catatan khusus, kosongkan untuk menghapus",
            "noteSavedToast" => "Catatan diperbarui",
            "trashTitle" => "Tempat Sampah",
            "trashTooltip" => "Tempat Sampah",
            "trashExitTooltip" => "Kembali ke riwayat (Esc)",
            "trashStatusSummary" => "{{count}} item · Hapus otomatis dalam {{days}} hari",
            "trashRestoreBtn" => "Pulihkan",
            "trashRestoreAllBtn" => "Pulihkan Semua",
            "trashPurgeBtn" => "Hapus Permanen",
            "trashEmptyBtn" => "Kosongkan Sampah",
            "trashConfirmEmptyBtn" => "Konfirmasi Kosongkan",
            "trashEmptyHint" => {
                "Tempat sampah kosong. Item yang dihapus tersimpan aman di sini dan dapat dipulihkan."
            }
            "trashRemainDays" => "Sisa {{n}} hari",
            "trashRemainHours" => "Sisa {{n}} jam",
            "trashRemainSoon" => "Segera dihapus",
            "undoTrashedSingle" => "Dipindahkan ke tempat sampah",
            "undoTrashedMulti" => "{{count}} item dipindahkan ke tempat sampah",
            "undoActionBtn" => "Urungkan (Ctrl+Z)",
            "trashRestoredToast" => "{{count}} item dipulihkan",
            "trashPurgedToast" => "Dihapus permanen",
            "trashEmptiedToast" => "Tempat sampah dikosongkan",
            "actionPinMoveTop" => "Pindahkan ke atas (Alt+Home)",
            "actionPinMoveUp" => "Geser ke atas (Alt+↑)",
            "actionPinMoveDown" => "Geser ke bawah (Alt+↓)",
            "tipDragReorderPinned" => "Seret untuk mengurutkan pin (Alt+↑/↓)",
            "reannotateImageBtn" => "Anotasi Ulang",
            "editableLayersBadge" => "Lapisan Dapat Diedit",
            _ => "",
        },
        ClipboardLanguage::ArSA => match key {
            "clearHistoryBtn" => "مسح السجل (الاحتفاظ بالمثبتة)",
            "clearHistoryShort" => "مسح",
            "confirmClearHistoryBtn" => "تأكيد المسح",
            "historyClearedToast" => "تم مسح السجل غير المثبت",
            "copiedToast" => "تم النسخ إلى الحافظة",
            "densityComfortable" => "مريح",
            "densityStandard" => "قياسي",
            "densityCompact" => "مضغوط",
            "tooltipListDensity" => "تبديل كثافة القائمة",
            "densityScopeHintText" => {
                "هل تريد تذكر كثافة القائمة لكل فئة على حدة؟ يمكنك تغيير ذلك في أي وقت من الإعدادات ← الحافظة."
            }
            "densityScopeHintEnableBtn" => "تفعيل حسب الفئة",
            "densityScopeHintKeepBtn" => "الإبقاء موحداً",
            "actionEditNote" => "تعديل الملاحظة (F2)",
            "addNoteHint" => "إضافة ملاحظة (F2)...",
            "notePlaceholder" => "أدخل ملاحظة مخصصة أو اتركه فارغاً للمسح",
            "noteSavedToast" => "تم تحديث الملاحظة",
            "trashTitle" => "سلة المحذوفات",
            "trashTooltip" => "سلة المحذوفات",
            "trashExitTooltip" => "العودة إلى السجل (Esc)",
            "trashStatusSummary" => "{{count}} عنصر · تنظيف تلقائي بعد {{days}} يوم",
            "trashRestoreBtn" => "استعادة",
            "trashRestoreAllBtn" => "استعادة الكل",
            "trashPurgeBtn" => "حذف نهائي",
            "trashEmptyBtn" => "إفراغ السلة",
            "trashConfirmEmptyBtn" => "تأكيد الإفراغ",
            "trashEmptyHint" => {
                "سلة المحذوفات فارغة. تبقى العناصر المحذوفة هنا بأمان ويمكن استعادتها في أي وقت."
            }
            "trashRemainDays" => "متبقي {{n}} يوم",
            "trashRemainHours" => "متبقي {{n}} ساعة",
            "trashRemainSoon" => "أقل من ساعة",
            "undoTrashedSingle" => "تم النقل إلى سلة المحذوفات",
            "undoTrashedMulti" => "تم نقل {{count}} عنصر إلى سلة المحذوفات",
            "undoActionBtn" => "تراجع (Ctrl+Z)",
            "trashRestoredToast" => "تمت استعادة {{count}} عنصر",
            "trashPurgedToast" => "تم الحذف نهائياً",
            "trashEmptiedToast" => "تم إفراغ سلة المحذوفات",
            "actionPinMoveTop" => "نقل إلى الأعلى (Alt+Home)",
            "actionPinMoveUp" => "تحريك لأعلى (Alt+↑)",
            "actionPinMoveDown" => "تحريك لأسفل (Alt+↓)",
            "tipDragReorderPinned" => "اسحب لإعادة ترتيب المثبتة (Alt+↑/↓)",
            "reannotateImageBtn" => "إعادة التعليق",
            "editableLayersBadge" => "طبقات قابلة للتعديل",
            _ => "",
        },
    }
}

impl LocaleBundle {
    pub fn new(tag: &str, rtl_override: Option<bool>, overrides: HashMap<String, String>) -> Self {
        let lang = ClipboardLanguage::from_tag(tag);
        let is_rtl = rtl_override.unwrap_or_else(|| lang.is_rtl());
        Self {
            lang,
            is_rtl,
            overrides,
        }
    }

    pub fn tr(&self, key: &str) -> String {
        if let Some(custom) = self.overrides.get(key)
            && !custom.is_empty()
        {
            return custom.clone();
        }
        let val = lookup_builtin(self.lang, key);
        if !val.is_empty() {
            return val.to_string();
        }
        let extra = lookup_extra_builtin(self.lang, key);
        if !extra.is_empty() {
            return extra.to_string();
        }
        let en = lookup_builtin(ClipboardLanguage::EnUS, key);
        if !en.is_empty() {
            return en.to_string();
        }
        lookup_extra_builtin(ClipboardLanguage::EnUS, key).to_string()
    }

    pub fn tr_fmt(&self, key: &str, pairs: &[(&str, &str)]) -> String {
        let mut s = self.tr(key);
        for &(name, value) in pairs {
            let token = format!("{{{{{}}}}}", name);
            s = s.replace(&token, value);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_emoji(s: &str) -> bool {
        s.chars().any(|c| {
            let cp = c as u32;
            (0x1F300..=0x1FAFF).contains(&cp) || (0x2600..=0x27BF).contains(&cp)
        })
    }

    fn contains_han(s: &str) -> bool {
        s.chars().any(|c| {
            let cp = c as u32;
            (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp)
        })
    }

    #[test]
    fn all_16_languages_have_100_percent_non_empty_zero_emoji_keys() {
        assert!(
            ALL_CLIPBOARD_KEYS.len() >= 120,
            "expected >= 120 clipboard i18n keys"
        );
        for &lang in &ClipboardLanguage::ALL {
            let forbid_han = !matches!(
                lang,
                ClipboardLanguage::ZhCN | ClipboardLanguage::ZhTW | ClipboardLanguage::JaJP
            );
            for &key in ALL_CLIPBOARD_KEYS {
                let val = lookup_builtin(lang, key);
                assert!(!val.is_empty(), "empty translation for {:?}.{}", lang, key);
                assert!(
                    !contains_emoji(val),
                    "emoji detected in {:?}.{}: {}",
                    lang,
                    key,
                    val
                );
                if forbid_han {
                    assert!(
                        !contains_han(val),
                        "Han script detected in {:?}.{}: {}",
                        lang,
                        key,
                        val
                    );
                }
            }
            for &key in EXTRA_CLIPBOARD_KEYS {
                let val = lookup_extra_builtin(lang, key);
                assert!(
                    !val.is_empty(),
                    "empty extra translation for {:?}.{}",
                    lang,
                    key
                );
                assert!(
                    !contains_emoji(val),
                    "emoji detected in extra {:?}.{}: {}",
                    lang,
                    key,
                    val
                );
                if forbid_han {
                    assert!(
                        !contains_han(val),
                        "Han script detected in extra {:?}.{}: {}",
                        lang,
                        key,
                        val
                    );
                }
                if lang != ClipboardLanguage::EnUS {
                    let en_val = lookup_extra_builtin(ClipboardLanguage::EnUS, key);
                    assert_ne!(val, en_val, "untranslated extra key {:?}.{}", lang, key);
                }
            }
        }
    }

    #[test]
    fn custom_override_and_placeholder_formatting_work() {
        let mut overrides = HashMap::new();
        overrides.insert("popupTitle".to_string(), "Custom Clip".to_string());
        let bundle = LocaleBundle::new("ar-SA", None, overrides);
        assert!(bundle.is_rtl);
        assert_eq!(bundle.tr("popupTitle"), "Custom Clip");
        assert!(!bundle.tr("filterAll").is_empty());

        let en = LocaleBundle::new("en-US", None, HashMap::new());
        assert_eq!(
            en.tr_fmt("totalCountBadge", &[("count", "500")]),
            "500 items"
        );
        assert_eq!(
            en.tr_fmt("actionPinImageWithShortcut", &[("shortcut", "F3")]),
            "Pin (F3)"
        );
    }
}
