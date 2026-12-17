-- ─────────────────────────────────────────────────────────────────────────────
-- translate_clipboard.lua — 翻译剪贴板文本
--
-- 行为: 读取剪贴板文本, 在默认浏览器中打开 Google 翻译 (自动检测源语言 → 中文)。
-- 若剪贴板为空, 弹出提示。
-- ─────────────────────────────────────────────────────────────────────────────

local text = t3k.clipboard.getText()
if not text or text == "" then
    t3k.toast("剪贴板没有可翻译的文本")
    return
end

text = text:gsub("^%s+", ""):gsub("%s+$", "")

local url = "https://translate.google.com/?sl=auto&tl=zh-CN&op=translate&text="
         .. t3k.url.encode(text)
t3k.shell.open(url)
t3k.log.info("translate_clipboard: 已打开翻译页面")
