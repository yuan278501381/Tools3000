#pragma once

#include "core/utils/Export.h"

namespace tools3000::version {

// 静态头文件 + 单 TU (generated/Tools3000Version.cpp) 跨 DLL 导出：
// 升级 VERSION 时不再重写任何公共头文件，彻底消除全仓 C++ 与单测级联重编。
TOOLS3000CORE_API const char* string() noexcept;
TOOLS3000CORE_API const char* buildDate() noexcept;
TOOLS3000CORE_API int major() noexcept;
TOOLS3000CORE_API int minor() noexcept;
TOOLS3000CORE_API int patch() noexcept;

}  // namespace tools3000::version
