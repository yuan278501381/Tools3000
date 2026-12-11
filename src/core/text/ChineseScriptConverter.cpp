// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptConverter.cpp — 离线简繁中文互转引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/text/ChineseScriptConverter.h"

#include <windows.h>

#include <algorithm>
#include <cctype>
#include <limits>
#include <unordered_map>
#include <vector>

namespace tools3000::core::text {

namespace {

// LCMAP_SIMPLIFIED_CHINESE / LCMAP_TRADITIONAL_CHINESE 仅在中文区域设置下生效，统一以 zh-CN 驱动双向映射
constexpr const wchar_t* kMappingLocale = L"zh-CN";

struct PhrasePair {
    std::wstring_view from;
    std::wstring_view to;
};

// ── 字符级校正（在系统映射结果上按原文逐字覆写） ───────────────────────────────
// Windows NLS 对「一简对多繁」字符采取保守策略：后 / 里 / 么 / 于 / 云 / 愿 原样保留、症 误转为 癥；
// 繁转简方向则遗漏 後 / 乾 / 於 / 徵、并把 麼 转为异体 麽、鍾 转为 锺。
// 此处按两岸三地最常见用法给出缺省字形，少数例外由下方词组表覆盖。
struct CharOverride {
    wchar_t from;
    wchar_t to;
};

constexpr CharOverride kToTraditionalChars[] = {
    {L'后', L'後'}, {L'里', L'裡'}, {L'么', L'麼'}, {L'于', L'於'},
    {L'云', L'雲'}, {L'愿', L'願'}, {L'症', L'症'},
};

constexpr CharOverride kToSimplifiedChars[] = {
    {L'後', L'后'}, {L'乾', L'干'}, {L'於', L'于'}, {L'麼', L'么'},
    {L'麽', L'么'}, {L'徵', L'征'}, {L'鍾', L'钟'},
};

// ── 简 -> 繁 常用词组校正表 ──────────────────────────────────────────────────
// 仅收录「一简对多繁」的高频词；源/目标必须逐码元等长（单测门禁强校验）。
// 统一采用港台通行的标准繁体字形，不做「软件 -> 軟體」之类的地区用语替换。
// 采用最长正向匹配，左侧语境词（如 方面、处理、平台）作为保护词一并收录，
// 防止「方面包括 -> 方麵包括」「平台风险 -> 平颱風險」一类跨词误配。
constexpr PhrasePair kToTraditionalPhrases[] = {
    // 发：發（发生）/ 髮（头发）
    {L"头发", L"頭髮"}, {L"理发店", L"理髮店"}, {L"理发师", L"理髮師"}, {L"白发苍苍", L"白髮蒼蒼"},
    {L"洗发水", L"洗髮水"}, {L"洗发精", L"洗髮精"}, {L"护发素", L"護髮素"}, {L"发型", L"髮型"},
    {L"发廊", L"髮廊"}, {L"发夹", L"髮夾"}, {L"发胶", L"髮膠"}, {L"发丝", L"髮絲"},
    {L"烫发", L"燙髮"}, {L"毛发", L"毛髮"}, {L"剪发", L"剪髮"},
    //   保护词：以「头 / 发」收尾的常见词，避免误吞后续的「发型 / 头发」
    {L"镜头", L"鏡頭"}, {L"带头", L"帶頭"}, {L"源头", L"源頭"}, {L"龙头", L"龍頭"},
    {L"从头", L"從頭"}, {L"势头", L"勢頭"}, {L"开头", L"開頭"}, {L"回头", L"回頭"},
    {L"开发", L"開發"}, {L"研发", L"研發"}, {L"爆发", L"爆發"}, {L"突发", L"突發"},
    {L"自发", L"自發"}, {L"激发", L"激發"}, {L"引发", L"引發"}, {L"触发", L"觸發"},
    {L"批发", L"批發"}, {L"出发", L"出發"}, {L"启发", L"啟發"}, {L"散发", L"散發"},
    {L"沙发", L"沙發"}, {L"分发", L"分發"}, {L"颁发", L"頒發"}, {L"蒸发", L"蒸發"},
    // 后：後（缺省）/ 后（皇后）
    {L"皇后", L"皇后"}, {L"王后", L"王后"}, {L"皇太后", L"皇太后"}, {L"后羿", L"后羿"},
    {L"国王", L"國王"},
    // 面：面（缺省）/ 麵（面条）
    {L"面条", L"麵條"}, {L"面包", L"麵包"}, {L"面粉", L"麵粉"}, {L"拉面", L"拉麵"},
    {L"泡面", L"泡麵"}, {L"炒面", L"炒麵"}, {L"凉面", L"涼麵"}, {L"面食", L"麵食"},
    {L"面馆", L"麵館"}, {L"挂面", L"掛麵"}, {L"面团", L"麵團"}, {L"方便面", L"方便麵"},
    {L"牛肉面", L"牛肉麵"}, {L"刀削面", L"刀削麵"},
    //   保护词：以「面」收尾的常见词
    {L"方面", L"方面"}, {L"全面", L"全面"}, {L"表面", L"表面"}, {L"里面", L"裡面"},
    {L"外面", L"外面"}, {L"上面", L"上面"}, {L"下面", L"下面"}, {L"前面", L"前面"},
    {L"后面", L"後面"}, {L"对面", L"對面"}, {L"正面", L"正面"}, {L"反面", L"反面"},
    {L"侧面", L"側面"}, {L"局面", L"局面"}, {L"场面", L"場面"}, {L"画面", L"畫面"},
    {L"页面", L"頁面"}, {L"界面", L"界面"}, {L"平面", L"平面"}, {L"地面", L"地面"},
    {L"路面", L"路面"}, {L"水面", L"水面"}, {L"见面", L"見面"}, {L"会面", L"會面"},
    {L"版面", L"版面"}, {L"层面", L"層面"}, {L"桌面", L"桌面"}, {L"封面", L"封面"},
    {L"当面", L"當面"}, {L"书面", L"書面"}, {L"片面", L"片面"}, {L"字面", L"字面"},
    // 干：干（缺省）/ 乾（干净）/ 幹（干部）
    {L"干净", L"乾淨"}, {L"干燥", L"乾燥"}, {L"饼干", L"餅乾"}, {L"干杯", L"乾杯"},
    {L"干旱", L"乾旱"}, {L"干枯", L"乾枯"}, {L"干脆", L"乾脆"}, {L"干涸", L"乾涸"},
    {L"晒干", L"曬乾"}, {L"烘干", L"烘乾"}, {L"干货", L"乾貨"}, {L"干洗", L"乾洗"},
    {L"干部", L"幹部"}, {L"干活", L"幹活"}, {L"干嘛", L"幹嘛"}, {L"干吗", L"幹嗎"},
    {L"干啥", L"幹啥"}, {L"干什么", L"幹什麼"}, {L"树干", L"樹幹"}, {L"主干", L"主幹"},
    {L"骨干", L"骨幹"}, {L"干劲", L"幹勁"}, {L"干线", L"幹線"},
    // 里：裡（缺省）/ 里（公里）
    {L"公里", L"公里"}, {L"英里", L"英里"}, {L"千里", L"千里"}, {L"万里", L"萬里"},
    {L"百里", L"百里"}, {L"邻里", L"鄰里"}, {L"里程碑", L"里程碑"}, {L"里程数", L"里程數"},
    {L"总里程", L"總里程"},
    // 只：只（缺省）/ 隻（量词）
    {L"一只", L"一隻"}, {L"两只", L"兩隻"}, {L"三只", L"三隻"}, {L"四只", L"四隻"},
    {L"五只", L"五隻"}, {L"几只", L"幾隻"}, {L"船只", L"船隻"},
    // 系：系（缺省）/ 係（关系）/ 繫（联系）
    {L"关系", L"關係"}, {L"联系", L"聯繫"}, {L"维系", L"維繫"}, {L"系数", L"係數"},
    // 松：松（缺省）/ 鬆（放松）
    {L"放松", L"放鬆"}, {L"轻松", L"輕鬆"}, {L"宽松", L"寬鬆"}, {L"松开", L"鬆開"},
    {L"松弛", L"鬆弛"}, {L"蓬松", L"蓬鬆"}, {L"松散", L"鬆散"},
    // 范：范（缺省）/ 範（范围）
    {L"范围", L"範圍"}, {L"规范", L"規範"}, {L"示范", L"示範"}, {L"模范", L"模範"},
    {L"典范", L"典範"}, {L"防范", L"防範"}, {L"范例", L"範例"}, {L"范畴", L"範疇"},
    {L"范本", L"範本"}, {L"范式", L"範式"}, {L"范文", L"範文"},
    // 制：制（缺省）/ 製（制造）
    {L"制造", L"製造"}, {L"制作", L"製作"}, {L"制品", L"製品"}, {L"复制", L"複製"},
    {L"绘制", L"繪製"}, {L"研制", L"研製"}, {L"印制", L"印製"}, {L"录制", L"錄製"},
    {L"制成", L"製成"}, {L"制片", L"製片"}, {L"制药", L"製藥"},
    // 复：復（缺省）/ 複（复杂）/ 覆（答复）
    {L"复杂", L"複雜"}, {L"重复", L"重複"}, {L"复数", L"複數"}, {L"复合", L"複合"},
    {L"复印", L"複印"}, {L"复习", L"複習"}, {L"复写", L"複寫"}, {L"答复", L"答覆"},
    {L"反复", L"反覆"},
    // 冲：沖（缺省）/ 衝（冲突）
    {L"冲突", L"衝突"}, {L"冲击", L"衝擊"}, {L"冲动", L"衝動"}, {L"冲刺", L"衝刺"},
    {L"冲锋", L"衝鋒"}, {L"冲浪", L"衝浪"}, {L"缓冲", L"緩衝"}, {L"冲破", L"衝破"},
    // 准：準（缺省）/ 准（批准）
    {L"批准", L"批准"}, {L"不准确", L"不準確"}, {L"不准", L"不准"}, {L"准许", L"准許"},
    {L"核准", L"核准"}, {L"准予", L"准予"},
    // 钟：鐘（缺省）/ 鍾（钟情）
    {L"钟情", L"鍾情"}, {L"钟爱", L"鍾愛"},
    // 表：表（缺省）/ 錶（手表）
    {L"手表", L"手錶"}, {L"钟表", L"鐘錶"}, {L"腕表", L"腕錶"},
    // 尽：盡（缺省）/ 儘（尽管）
    {L"尽管", L"儘管"}, {L"尽快", L"儘快"}, {L"尽早", L"儘早"},
    // 获：獲（缺省）/ 穫（收获）
    {L"收获", L"收穫"},
    // 汇：匯（缺省）/ 彙（词汇）
    {L"词汇", L"詞彙"}, {L"汇编", L"彙編"},
    // 余：余（缺省）/ 餘（其余）
    {L"其余", L"其餘"}, {L"剩余", L"剩餘"}, {L"业余", L"業餘"}, {L"余额", L"餘額"},
    {L"多余", L"多餘"}, {L"余下", L"餘下"}, {L"余地", L"餘地"}, {L"残余", L"殘餘"},
    {L"盈余", L"盈餘"}, {L"课余", L"課餘"}, {L"余震", L"餘震"},
    // 征：征（缺省）/ 徵（特征）
    {L"特征", L"特徵"}, {L"象征", L"象徵"}, {L"征求", L"徵求"}, {L"征收", L"徵收"},
    {L"征兆", L"徵兆"}, {L"征文", L"徵文"}, {L"征询", L"徵詢"},
    // 致：致（缺省）/ 緻（精致）
    {L"精致", L"精緻"}, {L"细致", L"細緻"},
    // 卷：卷（缺省）/ 捲（卷入）
    {L"卷入", L"捲入"}, {L"席卷", L"席捲"}, {L"卷起", L"捲起"},
    // 板：板（缺省）/ 闆（老板）
    {L"老板", L"老闆"},
    // 丑：丑（缺省）/ 醜（丑陋）
    {L"丑陋", L"醜陋"}, {L"丑闻", L"醜聞"}, {L"丑恶", L"醜惡"},
    // 几：幾（缺省）/ 几（茶几）
    {L"茶几", L"茶几"},
    // 采：采（缺省）/ 採（采用）
    {L"采用", L"採用"}, {L"采取", L"採取"}, {L"采访", L"採訪"}, {L"采购", L"採購"},
    {L"采集", L"採集"}, {L"开采", L"開採"}, {L"采纳", L"採納"},
    // 历：歷（缺省）/ 曆（日历）
    {L"日历", L"日曆"}, {L"农历", L"農曆"}, {L"阳历", L"陽曆"}, {L"阴历", L"陰曆"},
    {L"公历", L"公曆"}, {L"历法", L"曆法"}, {L"挂历", L"掛曆"},
    // 斗：斗（缺省）/ 鬥（斗争）
    {L"斗争", L"鬥爭"}, {L"战斗", L"戰鬥"}, {L"奋斗", L"奮鬥"}, {L"打斗", L"打鬥"},
    {L"搏斗", L"搏鬥"},
    // 谷：谷（缺省）/ 穀（谷物）
    {L"稻谷", L"稻穀"}, {L"谷物", L"穀物"}, {L"五谷", L"五穀"},
    // 游：游（缺省）/ 遊（旅游）
    {L"旅游", L"旅遊"}, {L"游戏", L"遊戲"}, {L"游客", L"遊客"}, {L"游览", L"遊覽"},
    {L"导游", L"導遊"}, {L"游乐", L"遊樂"}, {L"游行", L"遊行"}, {L"郊游", L"郊遊"},
    // 向：向（缺省）/ 嚮（向往）
    {L"向往", L"嚮往"},
    // 签：簽（缺省）/ 籤（标签）
    {L"标签", L"標籤"}, {L"书签", L"書籤"}, {L"抽签", L"抽籤"},
    // 胡 / 须：鬍 / 鬚
    {L"胡须", L"鬍鬚"}, {L"胡子", L"鬍子"},
    // 赞：贊（缺省）/ 讚（称赞）
    {L"称赞", L"稱讚"}, {L"赞美", L"讚美"}, {L"赞叹", L"讚嘆"},
    // 托：托（缺省）/ 託（委托）
    {L"委托", L"委託"}, {L"拜托", L"拜託"}, {L"托付", L"託付"},
    // 涂：涂（缺省）/ 塗（涂抹）
    {L"糊涂", L"糊塗"}, {L"涂抹", L"塗抹"}, {L"涂改", L"塗改"},
    // 凶：兇（缺省）/ 凶（吉凶）
    {L"吉凶", L"吉凶"}, {L"凶多吉少", L"凶多吉少"}, {L"凶兆", L"凶兆"}, {L"凶宅", L"凶宅"},
    // 回：回（缺省）/ 迴（回避）
    {L"回避", L"迴避"}, {L"巡回", L"巡迴"}, {L"轮回", L"輪迴"}, {L"迂回", L"迂迴"},
    // 姜 / 千 / 舍 / 郁
    {L"生姜", L"生薑"}, {L"秋千", L"鞦韆"}, {L"舍弃", L"捨棄"}, {L"施舍", L"施捨"},
    {L"舍不得", L"捨不得"}, {L"忧郁", L"憂鬱"}, {L"郁闷", L"鬱悶"},
    // 志：志（缺省）/ 誌（杂志）
    {L"杂志", L"雜誌"}, {L"标志", L"標誌"}, {L"日志", L"日誌"},
    // 注：注（缺省）/ 註（注册）
    {L"注册", L"註冊"}, {L"注释", L"註釋"}, {L"注解", L"註解"}, {L"备注", L"備註"},
    {L"注销", L"註銷"},
    // 周：周（缺省）/ 週（周末）
    {L"周末", L"週末"}, {L"周年", L"週年"}, {L"周期", L"週期"}, {L"周报", L"週報"},
    // 台：臺（缺省）/ 颱（台风）；以「台」收尾的常见词作为保护词
    {L"台风", L"颱風"}, {L"平台", L"平臺"}, {L"舞台", L"舞臺"}, {L"后台", L"後臺"},
    {L"前台", L"前臺"}, {L"电台", L"電臺"}, {L"阳台", L"陽臺"}, {L"讲台", L"講臺"},
    {L"站台", L"站臺"},
    // 云：雲（缺省）/ 云（人云亦云）
    {L"人云亦云", L"人云亦云"}, {L"云云", L"云云"},
    // 症：症（缺省）/ 癥（症结）
    {L"症结", L"癥結"},
    // 咸 / 杰 / 尸 / 夸 / 筑 / 淀 / 霉 / 占 / 刮
    {L"咸鱼", L"鹹魚"}, {L"咸菜", L"鹹菜"}, {L"咸味", L"鹹味"}, {L"咸蛋", L"鹹蛋"},
    {L"杰出", L"傑出"}, {L"杰作", L"傑作"}, {L"豪杰", L"豪傑"}, {L"俊杰", L"俊傑"},
    {L"尸体", L"屍體"}, {L"尸首", L"屍首"}, {L"僵尸", L"殭屍"}, {L"尸骨", L"屍骨"},
    {L"夸奖", L"誇獎"}, {L"夸张", L"誇張"}, {L"夸大", L"誇大"}, {L"夸耀", L"誇耀"},
    {L"建筑", L"建築"}, {L"构筑", L"構築"}, {L"修筑", L"修築"},
    {L"沉淀", L"沉澱"}, {L"淀粉", L"澱粉"}, {L"霉菌", L"黴菌"},
    {L"占领", L"佔領"}, {L"占用", L"佔用"}, {L"占据", L"佔據"}, {L"占有", L"佔有"},
    {L"霸占", L"霸佔"}, {L"侵占", L"侵佔"}, {L"抢占", L"搶佔"},
    {L"刮风", L"颳風"},
};

// ── 繁 -> 简 常用词组校正表 ──────────────────────────────────────────────────
// 繁转简为「多繁对一简」，仅保留规范简体中仍沿用原字的专名与词语（系统会把 著 一律转为 着）。
constexpr PhrasePair kToSimplifiedPhrases[] = {
    {L"乾隆", L"乾隆"}, {L"乾坤", L"乾坤"},
    {L"著作", L"著作"}, {L"著名", L"著名"}, {L"顯著", L"显著"}, {L"名著", L"名著"},
    {L"原著", L"原著"}, {L"巨著", L"巨著"}, {L"專著", L"专著"}, {L"著稱", L"著称"},
    {L"土著", L"土著"}, {L"著者", L"著者"}, {L"論著", L"论著"}, {L"編著", L"编著"},
    {L"藉口", L"借口"}, {L"憑藉", L"凭借"}, {L"藉此", L"借此"}, {L"藉由", L"借由"},
    {L"答覆", L"答复"}, {L"回覆", L"回复"}, {L"反覆", L"反复"},
};

using PhraseIndex = std::unordered_map<wchar_t, std::vector<const PhrasePair*>>;

PhraseIndex buildPhraseIndex(const PhrasePair* begin, const PhrasePair* end) {
    PhraseIndex index;
    for (const PhrasePair* p = begin; p != end; ++p) {
        if (!p->from.empty()) {
            index[p->from.front()].push_back(p);
        }
    }
    // 同首字按源词长度降序，保证最长匹配优先
    for (auto& [ch, bucket] : index) {
        (void)ch;
        std::stable_sort(bucket.begin(), bucket.end(), [](const PhrasePair* a, const PhrasePair* b) {
            return a->from.size() > b->from.size();
        });
    }
    return index;
}

const PhraseIndex& phraseIndexFor(ChineseScript target) {
    static const PhraseIndex kTraditionalIndex =
        buildPhraseIndex(std::begin(kToTraditionalPhrases), std::end(kToTraditionalPhrases));
    static const PhraseIndex kSimplifiedIndex =
        buildPhraseIndex(std::begin(kToSimplifiedPhrases), std::end(kToSimplifiedPhrases));
    return target == ChineseScript::Traditional ? kTraditionalIndex : kSimplifiedIndex;
}

void applyCharOverrides(std::wstring_view source, std::wstring& mapped, ChineseScript target) noexcept {
    if (source.size() != mapped.size()) {
        return;
    }
    const CharOverride* begin = (target == ChineseScript::Traditional) ? std::begin(kToTraditionalChars)
                                                                      : std::begin(kToSimplifiedChars);
    const CharOverride* end = (target == ChineseScript::Traditional) ? std::end(kToTraditionalChars)
                                                                    : std::end(kToSimplifiedChars);
    for (size_t i = 0; i < source.size(); ++i) {
        for (const CharOverride* o = begin; o != end; ++o) {
            if (source[i] == o->from) {
                mapped[i] = o->to;
                break;
            }
        }
    }
}

bool tableIsLengthAligned(const PhrasePair* begin, const PhrasePair* end) noexcept {
    for (const PhrasePair* p = begin; p != end; ++p) {
        if (p->from.empty() || p->from.size() != p->to.size()) {
            return false;
        }
    }
    return true;
}

std::string toLowerAscii(std::string_view raw) {
    std::string out;
    out.reserve(raw.size());
    for (const unsigned char ch : raw) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

}  // namespace

bool ChineseScriptConverter::mapCharacters(std::wstring_view text, ChineseScript target, std::wstring& out) {
    out.assign(text.data(), text.size());
    if (text.empty()) {
        return true;
    }
    if (text.size() > static_cast<size_t>((std::numeric_limits<int>::max)())) {
        return false;
    }

    const DWORD flags = (target == ChineseScript::Simplified) ? LCMAP_SIMPLIFIED_CHINESE : LCMAP_TRADITIONAL_CHINESE;
    const int srcLen = static_cast<int>(text.size());
    const int needed = LCMapStringEx(kMappingLocale, flags, text.data(), srcLen, nullptr, 0, nullptr, nullptr, 0);
    if (needed <= 0) {
        return false;
    }

    std::wstring buffer(static_cast<size_t>(needed), L'\0');
    const int written = LCMapStringEx(
        kMappingLocale, flags, text.data(), srcLen, buffer.data(), needed, nullptr, nullptr, 0);
    if (written <= 0) {
        return false;
    }
    buffer.resize(static_cast<size_t>(written));
    applyCharOverrides(text, buffer, target);
    out = std::move(buffer);
    return true;
}

ChineseScriptConversion ChineseScriptConverter::convert(std::wstring_view text, ChineseConvertDirection direction) {
    ChineseScriptConversion result;
    result.text.assign(text.data(), text.size());
    if (text.empty()) {
        result.success = true;
        result.targetScript = resolveTargetScript(direction, 0, 0);
        result.sourceScript = oppositeScript(result.targetScript);
        return result;
    }

    std::wstring toSimplified;
    std::wstring toTraditional;
    const bool simplifiedOk = mapCharacters(text, ChineseScript::Simplified, toSimplified);
    const bool traditionalOk = mapCharacters(text, ChineseScript::Traditional, toTraditional);
    const size_t changesWhenSimplified = simplifiedOk ? countChangedCodeUnits(text, toSimplified) : 0;
    const size_t changesWhenTraditionalized = traditionalOk ? countChangedCodeUnits(text, toTraditional) : 0;

    result.sourceScript = oppositeScript(chooseAutoTarget(changesWhenSimplified, changesWhenTraditionalized));
    result.targetScript = resolveTargetScript(direction, changesWhenSimplified, changesWhenTraditionalized);

    const bool targetIsSimplified = (result.targetScript == ChineseScript::Simplified);
    if (targetIsSimplified ? !simplifiedOk : !traditionalOk) {
        return result;
    }

    std::wstring& mapped = targetIsSimplified ? toSimplified : toTraditional;
    (void)applyPhraseCorrections(text, mapped, result.targetScript);
    result.changedChars = countChangedCodeUnits(text, mapped);
    result.text = std::move(mapped);
    result.success = true;
    return result;
}

size_t ChineseScriptConverter::countChangedCodeUnits(std::wstring_view a, std::wstring_view b) noexcept {
    const size_t common = (std::min)(a.size(), b.size());
    size_t changed = (std::max)(a.size(), b.size()) - common;
    for (size_t i = 0; i < common; ++i) {
        if (a[i] != b[i]) {
            ++changed;
        }
    }
    return changed;
}

ChineseScript ChineseScriptConverter::chooseAutoTarget(
    size_t changesWhenSimplified, size_t changesWhenTraditionalized) noexcept {
    return changesWhenSimplified > changesWhenTraditionalized ? ChineseScript::Simplified
                                                              : ChineseScript::Traditional;
}

ChineseScript ChineseScriptConverter::resolveTargetScript(
    ChineseConvertDirection direction,
    size_t changesWhenSimplified,
    size_t changesWhenTraditionalized) noexcept {
    switch (direction) {
        case ChineseConvertDirection::ToTraditional:
            return ChineseScript::Traditional;
        case ChineseConvertDirection::ToSimplified:
            return ChineseScript::Simplified;
        case ChineseConvertDirection::Auto:
        default:
            return chooseAutoTarget(changesWhenSimplified, changesWhenTraditionalized);
    }
}

size_t ChineseScriptConverter::applyPhraseCorrections(
    std::wstring_view source, std::wstring& converted, ChineseScript target) {
    if (source.empty() || source.size() != converted.size()) {
        return 0;
    }

    const PhraseIndex& index = phraseIndexFor(target);
    size_t rewritten = 0;
    size_t i = 0;
    while (i < source.size()) {
        const PhrasePair* match = nullptr;
        if (const auto it = index.find(source[i]); it != index.end()) {
            const size_t remaining = source.size() - i;
            for (const PhrasePair* candidate : it->second) {
                if (candidate->from.size() <= remaining && source.compare(i, candidate->from.size(), candidate->from) == 0) {
                    match = candidate;
                    break;
                }
            }
        }
        if (!match) {
            ++i;
            continue;
        }
        for (size_t k = 0; k < match->to.size(); ++k) {
            if (converted[i + k] != match->to[k]) {
                converted[i + k] = match->to[k];
                ++rewritten;
            }
        }
        i += match->from.size();
    }
    return rewritten;
}

bool ChineseScriptConverter::phraseTablesAreLengthAligned() noexcept {
    return tableIsLengthAligned(std::begin(kToTraditionalPhrases), std::end(kToTraditionalPhrases)) &&
           tableIsLengthAligned(std::begin(kToSimplifiedPhrases), std::end(kToSimplifiedPhrases));
}

size_t ChineseScriptConverter::phraseCorrectionCount(ChineseScript target) noexcept {
    return target == ChineseScript::Traditional ? std::size(kToTraditionalPhrases) : std::size(kToSimplifiedPhrases);
}

ChineseConvertDirection ChineseScriptConverter::parseDirection(std::string_view raw) noexcept {
    try {
        const std::string value = toLowerAscii(raw);
        if (value == "to_traditional" || value == "traditional" || value == "zh-tw" || value == "zh-hant") {
            return ChineseConvertDirection::ToTraditional;
        }
        if (value == "to_simplified" || value == "simplified" || value == "zh-cn" || value == "zh-hans") {
            return ChineseConvertDirection::ToSimplified;
        }
    } catch (...) {
    }
    return ChineseConvertDirection::Auto;
}

const char* ChineseScriptConverter::directionToString(ChineseConvertDirection direction) noexcept {
    switch (direction) {
        case ChineseConvertDirection::ToTraditional:
            return "to_traditional";
        case ChineseConvertDirection::ToSimplified:
            return "to_simplified";
        case ChineseConvertDirection::Auto:
        default:
            return "auto";
    }
}

ChineseConvertDirection ChineseScriptConverter::directionForTarget(ChineseScript target) noexcept {
    return target == ChineseScript::Simplified ? ChineseConvertDirection::ToSimplified
                                               : ChineseConvertDirection::ToTraditional;
}

const char* ChineseScriptConverter::scriptLanguageCode(ChineseScript script) noexcept {
    return script == ChineseScript::Simplified ? "zh-CN" : "zh-TW";
}

ChineseScript ChineseScriptConverter::oppositeScript(ChineseScript script) noexcept {
    return script == ChineseScript::Simplified ? ChineseScript::Traditional : ChineseScript::Simplified;
}

}  // namespace tools3000::core::text
