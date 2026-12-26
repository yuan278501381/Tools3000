#pragma once

#include "IContentExtractor.h"
#include <cstdint>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

struct IStream;

namespace tools3000::service::content {

class WindowsIFilterExtractor : public IContentExtractor {
public:
    WindowsIFilterExtractor();
    ~WindowsIFilterExtractor() override = default;

    bool canHandle(std::wstring_view extension) const override;

    void appendSupportedExtensions(std::unordered_set<std::wstring>& out) const override {
        out.insert(m_supportedExts.begin(), m_supportedExts.end());
    }

    bool searchContent(
        const std::wstring& filePath,
        std::wstring_view queryPattern,
        bool caseSensitive,
        std::vector<ContentSnippet>& outSnippets,
        size_t maxSnippetsPerFile = 3
    ) override;

    bool searchContentTerms(
        const std::wstring& filePath,
        const std::vector<std::wstring>& queryTerms,
        bool caseSensitive,
        std::vector<ContentSnippet>& outSnippets,
        size_t maxSnippetsPerFile = 3,
        const CancellationCheck& isCancelled = {}
    ) override;

    static bool extractDocumentText(
        const std::wstring& filePath,
        std::wstring_view lowerExt,
        std::wstring& outText,
        const CancellationCheck& isCancelled = {}
    );

    /// 主进程统一走进程外短命隔离 Worker（`Tools3000_Service.exe --ifilter-worker`），
    /// 严禁在主服务进程内加载 query.dll / 第三方 COM IFilter。
    static bool extractViaSystemIFilter(
        const std::wstring& filePath,
        std::wstring& outText,
        const CancellationCheck& isCancelled = {}
    );

    /// 主进程统一走进程外短命隔离 Worker；仅在 `--ifilter-worker` 子进程内部才直接执行 STA COM 提取。
    static bool extractViaSystemIFilterFromHandle(
        void* hFile,
        const std::wstring& fileHintPath,
        const uint8_t* mappedData,
        size_t mappedSize,
        std::wstring& outText,
        const CancellationCheck& isCancelled = {}
    );

    /// 仅供 `Tools3000_Service.exe --ifilter-worker` 短命隔离进程内部调用的受控 COM IFilter 提取入口。
    /// 若在非隔离进程调用，强制拦截返回 false，从物理层杜绝主服务进程加载 query.dll。
    static bool extractViaSystemIFilterInWorkerProcess(
        void* hFile,
        const std::wstring& fileHintPath,
        bool allowPathFallback,
        uint32_t timeoutMs,
        std::wstring& outText
    );

    static bool extractViaBinaryTextScan(
        const uint8_t* data,
        size_t size,
        std::wstring& outText,
        const CancellationCheck& isCancelled = {}
    );

    /// 单元测试专用安全流构造工厂：验证 MemoryViewReadStream / FileHandleReadStream
    /// 在取消回调抛异常、越界 Seek、整数溢出及 Clone 生命周期下的零 terminate 鲁棒性。
    static IStream* createMemoryViewReadStreamForTest(
        std::vector<uint8_t> ownedBytes,
        std::wstring leafName,
        CancellationCheck isCancelled,
        uint64_t deadlineTick = 0
    );

    static IStream* createFileHandleReadStreamForTest(
        void* hFile,
        uint64_t fileSize,
        std::wstring leafName,
        CancellationCheck isCancelled,
        uint64_t deadlineTick = 0
    );

private:
    std::unordered_set<std::wstring> m_supportedExts;
};

} // namespace tools3000::service::content
