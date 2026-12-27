cmake_minimum_required(VERSION 3.25)

# Let individual zero-CRT targets opt out of MSVC's Debug /RTC runtime.
if(POLICY CMP0184)
    cmake_policy(SET CMP0184 NEW)
endif()

# ─────────────────────────────────────────────────────────────────────────────
# Tools3000 — 高性能桌面效率工具 (Microkernel Architecture)
# ─────────────────────────────────────────────────────────────────────────────

file(READ "${CMAKE_CURRENT_SOURCE_DIR}/VERSION" TOOLS3000_VERSION)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/VERSION")
string(STRIP "${TOOLS3000_VERSION}" TOOLS3000_VERSION)
if(NOT TOOLS3000_VERSION MATCHES "^([0-9]+)\\.([0-9]+)\\.([0-9]+)(-(alpha|beta|rc)\\.[0-9]+)?$")
    message(FATAL_ERROR "VERSION must contain a valid SemVer value (for example 1.2.3 or 2.0.0-beta.1), got: ${TOOLS3000_VERSION}")
endif()
set(TOOLS3000_NUMERIC_VERSION "${CMAKE_MATCH_1}.${CMAKE_MATCH_2}.${CMAKE_MATCH_3}")
set(TOOLS3000_PRERELEASE_SUFFIX "${CMAKE_MATCH_4}")
if(TOOLS3000_PRERELEASE_SUFFIX)
    set(TOOLS3000_PRODUCT_VERSION_STR "${TOOLS3000_VERSION}")
else()
    set(TOOLS3000_PRODUCT_VERSION_STR "${TOOLS3000_VERSION}.0")
endif()

if(NOT DEFINED VCPKG_INSTALLED_DIR)
    set(VCPKG_INSTALLED_DIR "${CMAKE_CURRENT_SOURCE_DIR}/vcpkg_installed" CACHE PATH "Path to vcpkg installed directory")
endif()

project(Tools3000
    VERSION ${TOOLS3000_NUMERIC_VERSION}
    DESCRIPTION "High-Performance Modular Windows Productivity Tool"
    LANGUAGES CXX C
)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
option(TOOLS3000_ENABLE_MSVC_ANALYSIS "Run MSVC static analysis on security-sensitive targets" OFF)

if(MSVC)
    add_compile_options(/FS /utf-8)
endif()

string(TIMESTAMP TOOLS3000_BUILD_DATE "%Y-%m-%d")
# 清理历史遗留的生成头文件，防止遮蔽静态头文件 src/core/Tools3000Version.h
file(REMOVE "${CMAKE_BINARY_DIR}/generated/Tools3000Version.h")
configure_file(
    "${CMAKE_SOURCE_DIR}/src/core/Version.cpp.in"
    "${CMAKE_BINARY_DIR}/generated/Tools3000Version.cpp"
    @ONLY
)

# Generate Windows VERSIONINFO from the same project() version used by the UI,
# native APIs and installer. Keeping this as a function lets every shipped
# binary expose an accurate description and original filename in Explorer.
string(TIMESTAMP TOOLS3000_COPYRIGHT_YEAR "%Y" UTC)
function(tools3000_add_version_resource TARGET DESCRIPTION ORIGINAL_FILENAME FILE_TYPE)
    set(TOOLS3000_FILE_DESCRIPTION "${DESCRIPTION}")
    set(TOOLS3000_ORIGINAL_FILENAME "${ORIGINAL_FILENAME}")
    set(TOOLS3000_FILE_TYPE "${FILE_TYPE}")
    set(TOOLS3000_VERSION_RESOURCE
        "${CMAKE_BINARY_DIR}/generated/${TARGET}_version.rc")
    configure_file(
        "${CMAKE_SOURCE_DIR}/src/VersionInfo.rc.in"
        "${TOOLS3000_VERSION_RESOURCE}"
        @ONLY
    )
    target_sources(${TARGET} PRIVATE "${TOOLS3000_VERSION_RESOURCE}")
endfunction()

# Generate a metadata sidecar next to each plugin DLL. The host reads this file
# before LoadLibrary, so disabled or incompatible plugins never map their heavy
# dependencies into the process.
function(tools3000_add_plugin_manifest TARGET)
    set(MANIFEST_OUTPUT "${CMAKE_BINARY_DIR}/bin/plugins/${TARGET}.plugin.json")
    configure_file(
        "${CMAKE_SOURCE_DIR}/resources/plugins/${TARGET}.plugin.json.in"
        "${MANIFEST_OUTPUT}"
        @ONLY
    )
    add_custom_command(TARGET ${TARGET} POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${MANIFEST_OUTPUT}"
            "$<TARGET_FILE_DIR:${TARGET}>/${TARGET}.plugin.json"
        COMMENT "Deploying ${TARGET} plugin manifest..."
    )
    install(FILES "${MANIFEST_OUTPUT}" DESTINATION bin/plugins)
endfunction()

# ── 输出目录 ──────────────────────────────────────────────────────────────────
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin)
set(CMAKE_LIBRARY_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/bin)
set(CMAKE_ARCHIVE_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/lib)

# ── 编译选项 ──────────────────────────────────────────────────────────────────
if(MSVC)
    add_compile_options(
        /utf-8 /W4 /WX- /permissive- /Zc:__cplusplus /MP /Z7
        /external:W0 /external:anglebrackets
    )
    add_compile_options(
        $<$<NOT:$<CONFIG:Debug>>:/Gy>
        $<$<NOT:$<CONFIG:Debug>>:/Gw>
        $<$<NOT:$<CONFIG:Debug>>:/guard:cf>
    )
    add_link_options(
        /DEBUG
        $<$<NOT:$<CONFIG:Debug>>:/INCREMENTAL:NO>
        $<$<NOT:$<CONFIG:Debug>>:/OPT:REF>
        $<$<NOT:$<CONFIG:Debug>>:/OPT:ICF>
        $<$<NOT:$<CONFIG:Debug>>:/GUARD:CF>
        $<$<AND:$<NOT:$<CONFIG:Debug>>,$<OR:$<STREQUAL:$<TARGET_PROPERTY:TYPE>,EXECUTABLE>,$<STREQUAL:$<TARGET_PROPERTY:TYPE>,SHARED_LIBRARY>,$<STREQUAL:$<TARGET_PROPERTY:TYPE>,MODULE_LIBRARY>>>:/PDBALTPATH:$<IF:$<BOOL:$<TARGET_PROPERTY:OUTPUT_NAME>>,$<TARGET_PROPERTY:OUTPUT_NAME>,$<TARGET_PROPERTY:NAME>>.pdb>
    )
    if(NOT ("${CMAKE_GENERATOR_PLATFORM}" STREQUAL "ARM64" OR "${VCPKG_TARGET_TRIPLET}" MATCHES "^arm64" OR "${CMAKE_SYSTEM_PROCESSOR}" MATCHES "^(ARM64|aarch64|arm64)$"))
        add_link_options($<$<NOT:$<CONFIG:Debug>>:/CETCOMPAT>)
    endif()
    add_compile_definitions(
        UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX _CRT_SECURE_NO_WARNINGS
    )
endif()

# ── 依赖库 ───────────────────────────────────────────────────────────────────
find_package(spdlog CONFIG REQUIRED)
find_package(nlohmann_json CONFIG REQUIRED)
find_package(sol2 CONFIG REQUIRED)
find_package(Lua REQUIRED)
find_package(fmt CONFIG REQUIRED)
find_package(OpenCV CONFIG REQUIRED)
find_package(ZXing CONFIG REQUIRED)
find_package(ZLIB REQUIRED)

find_path(FFMPEG_INCLUDE_DIR libavcodec/avcodec.h REQUIRED)
find_library(AVCODEC_LIBRARY avcodec REQUIRED)
find_library(AVFORMAT_LIBRARY avformat REQUIRED)
find_library(AVUTIL_LIBRARY avutil REQUIRED)
find_library(SWSCALE_LIBRARY swscale REQUIRED)
find_library(SWRESAMPLE_LIBRARY swresample REQUIRED)

find_path(WEBP_INCLUDE_DIR webp/mux.h REQUIRED)
find_library(WEBP_LIBRARY NAMES libwebp webp REQUIRED)
find_library(WEBPMUX_LIBRARY NAMES libwebpmux webpmux REQUIRED)

# ── 文件收集 ──────────────────────────────────────────────────────────────────
file(GLOB_RECURSE CORE_SOURCES CONFIGURE_DEPENDS "src/core/*.cpp" "src/core/*.h")

set_property(SOURCE src/Tools3000.rc PROPERTY OBJECT_DEPENDS
    "${CMAKE_SOURCE_DIR}/resources/app.ico"
    "${CMAKE_SOURCE_DIR}/resources/tray.ico"
    "${CMAKE_SOURCE_DIR}/resources/tray_dark.ico"
    "${CMAKE_SOURCE_DIR}/resources/tray_color.ico"
)

# ── 1. Tools3000Core (动态库) ───────────────────────────────────────────────────────
add_library(Tools3000Core SHARED ${CORE_SOURCES} "${CMAKE_BINARY_DIR}/generated/Tools3000Version.cpp")
tools3000_add_version_resource(Tools3000Core "Tools3000 Core Runtime" "Tools3000Core.dll" VFT_DLL)
target_compile_definitions(Tools3000Core PRIVATE TOOLS3000CORE_EXPORTS)
target_include_directories(Tools3000Core PUBLIC
    ${CMAKE_SOURCE_DIR}/src
    ${CMAKE_BINARY_DIR}/generated
    ${LUA_INCLUDE_DIR}
)
target_link_libraries(Tools3000Core PUBLIC
    spdlog::spdlog nlohmann_json::nlohmann_json sol2::sol2 ${LUA_LIBRARIES} fmt::fmt ZLIB::ZLIB
    user32 shell32 advapi32 dbghelp psapi shlwapi winhttp crypt32 bcrypt uiautomationcore oleaut32 ole32 dwmapi gdiplus imm32 shcore propsys windowsapp
    d2d1 dwrite d3d11 dxgi dcomp wbemuuid
)

# ── OBJECT 库定义 (消除 43 个核心源文件在单测中的二次编译) ───────────────────
# 1. capture_*_objects (4 个子域 OBJECT 库，按单向 DAG 分层)
set(CAPTURE_CORE_OBJECT_SOURCES
    src/capture/core/CaptureBackend.cpp
    src/capture/core/WgcWindowCaptureBackend.cpp
    src/capture/core/CaptureBindings.cpp
    src/capture/core/CaptureDisplayPalette.cpp
    src/capture/core/CaptureColorDialog.cpp
    src/capture/core/CaptureVectorIcons.cpp
    src/capture/core/FloatingGlassBar.cpp
    src/capture/core/CornerRadiusHelper.cpp
    src/capture/core/BeautyShell.cpp
    src/capture/core/CpuOffscreenRasterizer.cpp
    src/capture/core/WatermarkRenderer.cpp
    src/capture/core/TextReplaceEngine.cpp
    src/capture/core/InPlaceTranslateEngine.cpp
    src/capture/core/MarkupEngine.cpp
    src/capture/core/MarkupEngineEffects.cpp
    src/capture/core/MarkupEngineShapes.cpp
    src/capture/core/MarkupEngineArrows.cpp
    src/capture/core/MarkupInpaintPipeline.cpp
    src/capture/core/MarkupSidecarStore.cpp
    src/capture/core/CursorOverlay.cpp
    src/capture/core/ClipboardUtils.cpp
    src/capture/core/ShortcutHintOverlay.cpp
    src/capture/core/HudAvoidanceEngine.cpp
    src/capture/core/WindowElementDetector.cpp
    src/capture/core/CaptureHistory.cpp
    src/capture/core/CaptureFeedbackSound.cpp
)
add_library(capture_core_objects OBJECT ${CAPTURE_CORE_OBJECT_SOURCES})
target_include_directories(capture_core_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
if(OpenCV_FOUND)
    target_include_directories(capture_core_objects PUBLIC ${OpenCV_INCLUDE_DIRS})
endif()
if(MSVC)
    target_compile_options(capture_core_objects PRIVATE /bigobj)
endif()
target_link_libraries(capture_core_objects PUBLIC Tools3000Core
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    d2d1 dwrite d3d11 dxgi dxguid dwmapi mfplat mfreadwrite mfuuid bcrypt
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 windowscodecs winhttp windowsapp Shcore imm32 ws2_32
)

set(CAPTURE_PIN_OBJECT_SOURCES
    src/capture/pin/PinSpawnCalculator.cpp
    src/capture/pin/PinPasteCoordinator.cpp
    src/capture/pin/PinInputController.cpp
    src/capture/pin/PinGroupManager.cpp
    src/capture/pin/PinContextMenuModel.cpp
    src/capture/pin/PinContextMenu.cpp
    src/capture/pin/PinFloatingBarWindow.cpp
    src/capture/pin/PinTranslateBarWindow.cpp
    src/capture/pin/PinFoldPeekWindow.cpp
    src/capture/pin/PinNotePopup.cpp
    src/capture/pin/PinNoteCaptionWindow.cpp
    src/capture/pin/PinBorderChromeWindow.cpp
    src/capture/pin/PinImageContextMenu.cpp
    src/capture/pin/PinMemoryGovernor.cpp
    src/capture/pin/PinSessionStore.cpp
)
add_library(capture_pin_objects OBJECT ${CAPTURE_PIN_OBJECT_SOURCES})
target_include_directories(capture_pin_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
if(OpenCV_FOUND)
    target_include_directories(capture_pin_objects PUBLIC ${OpenCV_INCLUDE_DIRS})
endif()
if(MSVC)
    target_compile_options(capture_pin_objects PRIVATE /bigobj)
endif()
target_link_libraries(capture_pin_objects PUBLIC Tools3000Core
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    d2d1 dwrite d3d11 dxgi dxguid dwmapi mfplat mfreadwrite mfuuid bcrypt
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 windowscodecs winhttp windowsapp Shcore imm32 ws2_32
)

set(CAPTURE_RECORDER_OBJECT_SOURCES
    src/capture/recorder/AudioCapture.cpp
    src/capture/recorder/VoiceEnhancer.cpp
    src/capture/recorder/RecordingEnvironmentGuard.cpp
    src/capture/recorder/RecordEncodeWorker.cpp
    src/capture/recorder/MfD3d11Encoder.cpp
    src/capture/recorder/ScreenRecorder.cpp
    src/capture/recorder/StudioBackdropCatalog.cpp
    src/capture/recorder/StudioExportWorker.cpp
    src/capture/recorder/StudioSessionStore.cpp
    src/capture/recorder/StudioTimeline.cpp
    src/capture/recorder/StudioAudioPlayer.cpp
    src/capture/recorder/StudioVideoCompositor.cpp
    src/capture/recorder/StudioVideoCompositorAnnotations.cpp
    src/capture/recorder/StudioVideoCompositorExport.cpp
    src/capture/recorder/StudioPreviewWindow.cpp
    src/capture/recorder/StudioPreviewWindowDrawers.cpp
    src/capture/recorder/StudioPreviewWindowExport.cpp
    src/capture/recorder/StudioPreviewWindowInput.cpp
    src/capture/recorder/StudioPreviewWindowRender.cpp
    src/capture/recorder/StudioPreviewWindowTimeline.cpp
    src/capture/recorder/RecordingIndicator.cpp
    src/capture/recorder/RecordingGpuProbe.cpp
)
add_library(capture_recorder_objects OBJECT ${CAPTURE_RECORDER_OBJECT_SOURCES})
target_include_directories(capture_recorder_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
if(FFMPEG_INCLUDE_DIR)
    target_include_directories(capture_recorder_objects PUBLIC ${FFMPEG_INCLUDE_DIR})
endif()
if(WEBP_INCLUDE_DIR)
    target_include_directories(capture_recorder_objects PUBLIC ${WEBP_INCLUDE_DIR})
endif()
if(OpenCV_FOUND)
    target_include_directories(capture_recorder_objects PUBLIC ${OpenCV_INCLUDE_DIRS})
endif()
if(MSVC)
    target_compile_options(capture_recorder_objects PRIVATE /bigobj)
endif()
target_link_libraries(capture_recorder_objects PUBLIC Tools3000Core
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    ${AVCODEC_LIBRARY} ${AVFORMAT_LIBRARY} ${AVUTIL_LIBRARY} ${SWSCALE_LIBRARY} ${SWRESAMPLE_LIBRARY}
    ${WEBP_LIBRARY} ${WEBPMUX_LIBRARY}
    d2d1 dwrite d3d11 dxgi dxguid dwmapi mfplat mfreadwrite mfuuid bcrypt
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 windowscodecs winhttp windowsapp Shcore imm32 ws2_32
)

set(CAPTURE_EDITOR_OBJECT_SOURCES
    src/capture/editor/CaptureToolbarLayout.cpp
    src/capture/editor/CaptureBindingPopup.cpp
    src/capture/editor/CaptureToolbarCustomizer.cpp
    src/capture/editor/CaptureDropdownMenu.cpp
    src/capture/editor/CaptureStylePopover.cpp
    src/capture/editor/TransientResultOverlay.cpp
    src/capture/editor/ScrollCapture.cpp
    src/capture/editor/ScrollCapturePan.cpp
    src/capture/editor/ScrollCaptureEditorOverlay.cpp
    src/capture/editor/ScrollCaptureOverlay.cpp
    src/capture/editor/ScrollCaptureOverlayControlBar.cpp
    src/capture/editor/ScrollCaptureOverlayDock.cpp
    src/capture/editor/ScrollCaptureOverlayLoupe.cpp
)
add_library(capture_editor_objects OBJECT ${CAPTURE_EDITOR_OBJECT_SOURCES})
target_include_directories(capture_editor_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
if(OpenCV_FOUND)
    target_include_directories(capture_editor_objects PUBLIC ${OpenCV_INCLUDE_DIRS})
endif()
if(MSVC)
    target_compile_options(capture_editor_objects PRIVATE /bigobj)
endif()
target_link_libraries(capture_editor_objects PUBLIC Tools3000Core
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    d2d1 dwrite d3d11 dxgi dxguid dwmapi mfplat mfreadwrite mfuuid bcrypt
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 windowscodecs winhttp windowsapp Shcore imm32 ws2_32
)

# 2. gesture_objects (13 个源文件)
set(GESTURE_OBJECT_SOURCES
    src/gesture/GestureRecognizer.cpp
    src/gesture/ScopeRule.cpp
    src/gesture/GestureAction.cpp
    src/gesture/GestureProfile.cpp
    src/gesture/EmptySpaceDoubleClick.cpp
    src/gesture/BuiltinCommands.cpp
    src/gesture/HotCornerEngine.cpp
    src/gesture/HotZoneIndicatorOverlay.cpp
    src/gesture/MouseHook.cpp
    src/gesture/GesturePacer.cpp
    src/gesture/GestureEngine.cpp
    src/gesture/GestureDispatchWorker.cpp
    src/gesture/GestureTrailOverlay.cpp
)
add_library(gesture_objects OBJECT ${GESTURE_OBJECT_SOURCES})
target_include_directories(gesture_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(gesture_objects PUBLIC Tools3000Core
    d2d1 dwrite windowscodecs user32 shell32 shcore dwmapi dcomp d3d11 dxgi winmm ole32 oleaut32 wbemuuid
)

# 3. service_objects (12 个源文件)
set(SERVICE_OBJECT_SOURCES
    src/service/PinyinEngine.cpp
    src/service/SearchExpression.cpp
    src/service/MappedSnapshot.cpp
    src/service/FileIndexStore.cpp
    src/service/MftParser.cpp
    src/service/MftParserDelta.cpp
    src/service/MftParserQuery.cpp
    src/service/MftParserExternalFolder.cpp
    src/service/FolderIndexPipeHandlers.cpp
    src/service/db/RunHistoryManager.cpp
    src/service/db/SearchHistoryManager.cpp
    src/service/db/DatabaseManager.cpp
    src/service/content/PlainTextExtractor.cpp
    src/service/content/ZipXmlExtractor.cpp
    src/service/content/PsdAiExtractor.cpp
    src/service/content/DxfExtractor.cpp
    src/service/content/PdfExtractor.cpp
    src/service/content/OutOfProcessIFilterRunner.cpp
    src/service/content/WindowsIFilterExtractor.cpp
    src/service/content/ContentSearchEngine.cpp
)
find_program(RUSTC_EXECUTABLE rustc HINTS "$ENV{USERPROFILE}/.cargo/bin")
if(NOT RUSTC_EXECUTABLE)
    message(FATAL_ERROR "rustc not found! Required for tools3000_content_rs.")
endif()
if("${CMAKE_GENERATOR_PLATFORM}" STREQUAL "ARM64" OR "${VCPKG_TARGET_TRIPLET}" MATCHES "^arm64" OR "${CMAKE_SYSTEM_PROCESSOR}" MATCHES "^(ARM64|aarch64|arm64)$")
    set(RUSTC_TARGET_TRIPLE "aarch64-pc-windows-msvc")
else()
    set(RUSTC_TARGET_TRIPLE "x86_64-pc-windows-msvc")
endif()
# The GPUI host compiles display.rs directly. Native UI uses the same transform
# via a static batch adapter, without an IPC dependency on the host process.
set(RUST_DISPLAY_LIB "${CMAKE_BINARY_DIR}/lib/tools3000_display_rs.lib")
add_custom_command(
    OUTPUT "${RUST_DISPLAY_LIB}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_BINARY_DIR}/lib"
    COMMAND "${RUSTC_EXECUTABLE}" --edition 2021 --crate-name tools3000_display_rs
            -C metadata=tools3000_display_rs --crate-type staticlib --target "${RUSTC_TARGET_TRIPLE}"
            -C opt-level=3 -C panic=abort "${CMAKE_SOURCE_DIR}/src/color/native.rs" -o "${RUST_DISPLAY_LIB}"
    DEPENDS src/color/native.rs src/color/display.rs src/color/accents.rs
    VERBATIM
)
add_custom_target(tools3000_display_rs_target DEPENDS "${RUST_DISPLAY_LIB}")
add_dependencies(capture_core_objects tools3000_display_rs_target)

set(RUST_CONTENT_LIB "${CMAKE_BINARY_DIR}/lib/tools3000_content_rs.lib")
set(RUST_CONTENT_SRC "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/lib.rs")
add_custom_command(
    OUTPUT "${RUST_CONTENT_LIB}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_BINARY_DIR}/lib"
    COMMAND "${RUSTC_EXECUTABLE}" --edition 2021 --crate-name tools3000_content_rs -C metadata=tools3000_content_rs --crate-type staticlib --target "${RUSTC_TARGET_TRIPLE}" -C opt-level=3 -C panic=abort "${RUST_CONTENT_SRC}" -o "${RUST_CONTENT_LIB}"
    DEPENDS
        "${RUST_CONTENT_SRC}"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/constants.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/encoding.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/simd.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/snippet.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/matcher.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/src/ffi.rs"
        "${CMAKE_SOURCE_DIR}/src/service/rust_content/Cargo.toml"
    COMMENT "Building Rust SIMD content search kernel (tools3000_content_rs.lib)..."
    VERBATIM
)
add_custom_target(tools3000_content_rs_target DEPENDS "${RUST_CONTENT_LIB}")

# Rust staticlib (1.87+/1.100+ std::sys::sync futex -> WaitOnAddress/WakeByAddress*) 所需 Windows 系统导入库单一事实源
set(TOOLS3000_RUST_STD_WIN_LIBS ntdll userenv ws2_32 bcrypt synchronization)

add_library(service_objects OBJECT ${SERVICE_OBJECT_SOURCES})
add_dependencies(service_objects tools3000_content_rs_target)
target_include_directories(service_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(service_objects PUBLIC "${RUST_CONTENT_LIB}" spdlog::spdlog fmt::fmt nlohmann_json::nlohmann_json ZLIB::ZLIB advapi32 user32 shell32 ole32 dbghelp ${TOOLS3000_RUST_STD_WIN_LIBS})

# 4. dialog_objects (4 个源文件)
set(DIALOG_OBJECT_SOURCES
    src/dialog/PathMemoryManager.cpp
    src/dialog/ExplorerTracker.cpp
    src/dialog/DialogNavigator.cpp
    src/dialog/SystemRecentFolders.cpp
)
add_library(dialog_objects OBJECT ${DIALOG_OBJECT_SOURCES})
target_include_directories(dialog_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(dialog_objects PUBLIC Tools3000Core
    d2d1 dwrite msimg32 user32 shell32 shcore ole32 oleaut32 shlwapi UIAutomationCore advapi32
)

# 5. keycast_objects (1 个源文件)
set(KEYCAST_OBJECT_SOURCES
    src/keycast/KeycastOverlay.cpp
)
add_library(keycast_objects OBJECT ${KEYCAST_OBJECT_SOURCES})
target_include_directories(keycast_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(keycast_objects PUBLIC Tools3000Core
    d2d1 dwrite msimg32 user32 shell32 shcore dwmapi
)

# 6. ui_objects (含纯 Rust 持久化剪贴板内核静态库 tools3000_clipboard_rs.lib)
set(RUST_CLIPBOARD_LIB "${CMAKE_BINARY_DIR}/lib/tools3000_clipboard_rs.lib")
set(RUST_CLIPBOARD_SRC "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/lib.rs")
add_custom_command(
    OUTPUT "${RUST_CLIPBOARD_LIB}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_BINARY_DIR}/lib"
    COMMAND "${RUSTC_EXECUTABLE}" --edition 2021 --crate-name tools3000_clipboard_rs -C metadata=tools3000_clipboard_rs --crate-type staticlib --target "${RUSTC_TARGET_TRIPLE}" -C opt-level=3 -C panic=abort "${RUST_CLIPBOARD_SRC}" -o "${RUST_CLIPBOARD_LIB}"
    DEPENDS
        "${RUST_CLIPBOARD_SRC}"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/dedup.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/model.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/pin_order.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/storage.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/store.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/trash.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/src/ffi.rs"
        "${CMAKE_SOURCE_DIR}/src/clipboard/rust_clipboard/Cargo.toml"
    COMMENT "Building Rust persistent clipboard kernel (tools3000_clipboard_rs.lib)..."
    VERBATIM
)
add_custom_target(tools3000_clipboard_rs_target DEPENDS "${RUST_CLIPBOARD_LIB}")

# 纯 Rust KeyboardRemapper 统一键盘映射与引导层状态机静态库 (tools3000_kbd_remap_rs.lib)
set(RUST_KBD_REMAP_LIB "${CMAKE_BINARY_DIR}/lib/tools3000_kbd_remap_rs.lib")
set(RUST_KBD_REMAP_SRC "${CMAKE_SOURCE_DIR}/src/keyboard_remapper/rust_engine/src/lib.rs")
add_custom_command(
    OUTPUT "${RUST_KBD_REMAP_LIB}"
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_BINARY_DIR}/lib"
    COMMAND "${RUSTC_EXECUTABLE}" --edition 2021 --crate-name tools3000_kbd_remap_rs -C metadata=tools3000_kbd_remap_rs --crate-type staticlib --target "${RUSTC_TARGET_TRIPLE}" -C opt-level=3 -C panic=abort "${RUST_KBD_REMAP_SRC}" -o "${RUST_KBD_REMAP_LIB}"
    DEPENDS
        "${RUST_KBD_REMAP_SRC}"
        "${CMAKE_SOURCE_DIR}/src/keyboard_remapper/rust_engine/Cargo.toml"
    COMMENT "Building Rust KeyboardRemapper unified state machine kernel (tools3000_kbd_remap_rs.lib)..."
    VERBATIM
)
add_custom_target(tools3000_kbd_remap_rs_target DEPENDS "${RUST_KBD_REMAP_LIB}")

set(UI_OBJECT_SOURCES
    src/keyboard_remapper/KeyboardRemapper.cpp
    src/keyboard_remapper/MouseRemapper.cpp
    src/clipboard/ClipboardManager.cpp
    src/clipboard/ClipboardNoteSync.cpp
    src/clipboard/ClipboardPinOrderBridge.cpp
    src/clipboard/ClipboardTrashBridge.cpp
    src/clipboard/ClipboardNativeDrag.cpp
    src/clipboard/PasteQueueEngine.cpp
    src/ui/PasteQueueOverlay.cpp
    src/text_expander/TextExpanderManager.cpp
    src/ui/QuickTranslatePopupWindow.cpp
    src/ui/QuickTranslateZhConvertHelper.cpp
    src/ui/InPlaceTextReplacer.cpp
    src/ui/NativeSuperPanelHost.cpp
    src/ui/NativeUiHostClient.cpp
    src/ui/CinemaZoomEngine.cpp
    src/ui/SpotlightOverlay.cpp
    src/ui/SpotlightOverlayInputController.cpp
    src/ui/SpotlightOverlayRenderer.cpp
    src/ui/ScreenAnnotatorOverlay.cpp
    src/ui/ScreenAnnotatorTextRenderer.cpp
    src/ui/ScreenAnnotatorZoomBridge.cpp
    src/ui/QuickLookPreviewHost.cpp
    src/ui/QuickLookOfficePdfWorker.cpp
    src/ui/QuickLookVideoHost.cpp
    src/ui/TodoReminderService.cpp
    src/ui/ExplorerTypeToSearchBridge.cpp
    src/tray/TrayIcon.cpp
)
add_library(ui_objects OBJECT ${UI_OBJECT_SOURCES})
add_dependencies(ui_objects tools3000_clipboard_rs_target tools3000_kbd_remap_rs_target)
target_include_directories(ui_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(ui_objects PUBLIC "${RUST_CLIPBOARD_LIB}" "${RUST_KBD_REMAP_LIB}" Tools3000Core
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 shcore d2d1 dwrite wtsapi32 dwmapi windowscodecs version ${TOOLS3000_RUST_STD_WIN_LIBS}
)

# 6.5. host_core_objects 与 host_app_objects (宿主装配核心与 GUI 胶水双层解耦)
set(HOST_CORE_OBJECT_SOURCES
    src/host/HostRuntimeState.cpp
    src/host/HostCliAndSingleInstance.cpp
    src/host/ManagedChildRegistry.cpp
    src/host/HostIpcRouteCatalog.cpp
)
add_library(host_core_objects OBJECT ${HOST_CORE_OBJECT_SOURCES})
target_include_directories(host_core_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(host_core_objects PUBLIC Tools3000Core
    user32 shell32 advapi32 ole32 oleaut32 shlwapi comdlg32
)

set(HOST_APP_OBJECT_SOURCES
    src/host/HostStartupBootstrap.cpp
    src/host/HostMessageWindow.cpp
    src/host/HostForegroundAndShortcuts.cpp
    src/host/HostIpcRouter.cpp
    src/host/HostIpcSystemRoutes.cpp
    src/host/HostIpcQuickLookSearchRoutes.cpp
    src/host/HostIpcInputOverlayRoutes.cpp
    src/host/HostInputHookWiring.cpp
    src/host/HostSubsystemCommandAndSearchWiring.cpp
    src/host/HostSubsystemOverlayAndServiceWiring.cpp
    src/host/HostSubsystemLifecycle.cpp
)
add_library(host_app_objects OBJECT ${HOST_APP_OBJECT_SOURCES})
target_include_directories(host_app_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(host_app_objects PUBLIC Tools3000Core ZLIB::ZLIB
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 comdlg32 shcore d2d1 dwrite wtsapi32 dwmapi windowscodecs version propsys psapi
)

# 7. ocr_objects (13 个源文件 — 供 Plugin_Capture 与 Capture/OCR 单测零重复编译共享)
set(OCR_OBJECT_SOURCES
    src/ocr/OcrEngine.cpp
    src/ocr/OcrParagraphMergePolicy.cpp
    src/ocr/DeepOcrEngine.cpp
    src/ocr/DeepOcrEngineCanary.cpp
    src/ocr/DeepOcrEngineModel.cpp
    src/ocr/DeepOcrEnginePostprocess.cpp
    src/ocr/DeepOcrTileDetector.cpp
    src/ocr/OcrWorkerClient.cpp
    src/ocr/OcrWorkerHost.cpp
    src/ocr/OcrTableReconstructor.cpp
    src/ocr/OcrWorkbenchDocument.cpp
    src/ocr/OcrResultWindow.cpp
    src/ocr/OcrResultWindowWorkbench.cpp
)
add_library(ocr_objects OBJECT ${OCR_OBJECT_SOURCES})
target_include_directories(ocr_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
if(OpenCV_FOUND)
    target_include_directories(ocr_objects PUBLIC ${OpenCV_INCLUDE_DIRS})
endif()
target_link_libraries(ocr_objects PUBLIC Tools3000Core
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    ZXing::ZXing
    d2d1 dwrite d3d11 dxgi dwmapi windowscodecs shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 winhttp windowsapp Shcore
)

# 8. search_objects (共享索引/属性源文件 — 供 Plugin_Search 与 Search 单测零重复编译共享)
set(SEARCH_OBJECT_SOURCES
    src/search/SearchPropertyExtractor.cpp
    src/search/BrowserBookmarkIndex.cpp
    src/search/SystemCommandCatalog.cpp
    src/search/InstalledAppIndex.cpp
    src/search/InstalledAppIndexFusion.cpp
    src/search/EverythingIpcBridge.cpp
    src/common/search_protocol/FolderIndexStore.cpp
    src/search/UserFolderIndexWorker.cpp
)
add_library(search_objects OBJECT ${SEARCH_OBJECT_SOURCES})
target_include_directories(search_objects PUBLIC ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(search_objects PUBLIC Tools3000Core
    nlohmann_json::nlohmann_json spdlog::spdlog advapi32 shell32 bcrypt version windowscodecs propsys ole32 oleaut32
)

# ── 2. Plugin_Gesture (动态库) ────────────────────────────────────────────────
set(GESTURE_OTHER_SOURCES
    src/gesture/PluginEntry.cpp
)
add_library(Plugin_Gesture SHARED ${GESTURE_OTHER_SOURCES} $<TARGET_OBJECTS:gesture_objects>)
tools3000_add_version_resource(Plugin_Gesture "Tools3000 Gesture Plugin" "Plugin_Gesture.dll" VFT_DLL)
tools3000_add_plugin_manifest(Plugin_Gesture)
target_compile_definitions(Plugin_Gesture PRIVATE PLUGIN_EXPORTS)
target_include_directories(Plugin_Gesture PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Plugin_Gesture PRIVATE Tools3000Core
    d2d1 dwrite windowscodecs user32 shell32 shcore dwmapi dcomp d3d11 dxgi winmm ole32 oleaut32 wbemuuid
)
set_target_properties(Plugin_Gesture PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin/plugins")

# ── 3. Plugin_Capture (动态库) ────────────────────────────────────────────────
set(CAPTURE_CORE_PLUGIN_SOURCES
    src/capture/core/SeasonalToolbarDecorator.cpp
)
set(CAPTURE_PIN_PLUGIN_SOURCES
    src/capture/pin/PinGroupBarOverlay.cpp
    src/capture/pin/PinWindow.cpp
    src/capture/pin/PinFoldPreview.cpp
    src/capture/pin/PinWindowInput.cpp
    src/capture/pin/PinWindowContextMenuActions.cpp
    src/capture/pin/PinWindowOcr.cpp
    src/capture/pin/PinWindowRender.cpp
    src/capture/pin/PinWindowLayeredAlpha.cpp
    src/capture/pin/PinWindowTextReplace.cpp
    src/capture/pin/PinWindowTranslate.cpp
    src/capture/pin/PinWindowNote.cpp
    src/capture/pin/PinWindowInlineAnnotate.cpp
    src/capture/pin/PinWindowZoom.cpp
)
set(CAPTURE_RECORDER_PLUGIN_SOURCES
    src/capture/recorder/MediaProbeWorker.cpp
)
set(CAPTURE_EDITOR_PLUGIN_SOURCES
    src/capture/editor/CaptureInput.cpp
    src/capture/editor/CaptureInputCommands.cpp
    src/capture/editor/CaptureToolbarPanelInput.cpp
    src/capture/editor/CaptureInputKeyboard.cpp
    src/capture/editor/CaptureInputMouse.cpp
    src/capture/editor/CaptureInputBeautyAndPopovers.cpp
    src/capture/editor/CaptureCollageInput.cpp
    src/capture/editor/CaptureOverlay.cpp
    src/capture/editor/CaptureOverlayMultiMonitor.cpp
    src/capture/editor/CaptureRenderer.cpp
    src/capture/editor/CaptureRendererMultiMonitor.cpp
    src/capture/editor/CaptureRendererHud.cpp
    src/capture/editor/CaptureCollageRenderer.cpp
    src/capture/editor/CollageEditorWindow.cpp
    src/capture/editor/CaptureRendererMarkup.cpp
    src/capture/editor/CaptureRendererToolbar.cpp
    src/capture/editor/CaptureRendererPopovers.cpp
    src/capture/editor/CaptureRendererBeautyPreview.cpp
    src/capture/editor/CaptureRendererSizeHud.cpp
    src/capture/editor/CaptureRendererAvoidance.cpp
    src/capture/editor/ScreenCapture.cpp
)
set(CAPTURE_SHELL_SOURCES
    src/capture/CaptureDelayLoadHook.cpp
    src/capture/CaptureWorkerEntry.cpp
    src/capture/PluginEntry.cpp
    src/capture/PluginTranslateBridge.cpp
    src/capture/CaptureCoreRegistrar.cpp
    src/capture/CapturePinRegistrar.cpp
    src/capture/CaptureRecorderRegistrar.cpp
    src/capture/CaptureEditorRegistrar.cpp
    src/capture/CaptureOcrRegistrar.cpp
)
add_library(Plugin_Capture SHARED
    ${CAPTURE_CORE_PLUGIN_SOURCES}
    ${CAPTURE_PIN_PLUGIN_SOURCES}
    ${CAPTURE_RECORDER_PLUGIN_SOURCES}
    ${CAPTURE_EDITOR_PLUGIN_SOURCES}
    ${CAPTURE_SHELL_SOURCES}
    $<TARGET_OBJECTS:capture_core_objects>
    $<TARGET_OBJECTS:capture_pin_objects>
    $<TARGET_OBJECTS:capture_recorder_objects>
    $<TARGET_OBJECTS:capture_editor_objects>
    $<TARGET_OBJECTS:ocr_objects>
)
tools3000_add_version_resource(Plugin_Capture "Tools3000 Capture Plugin" "Plugin_Capture.dll" VFT_DLL)
tools3000_add_plugin_manifest(Plugin_Capture)
target_compile_definitions(Plugin_Capture PRIVATE PLUGIN_EXPORTS)
target_include_directories(Plugin_Capture PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Plugin_Capture PRIVATE Tools3000Core "${RUST_DISPLAY_LIB}" ${TOOLS3000_RUST_STD_WIN_LIBS}
    opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
    ZXing::ZXing
    ${AVCODEC_LIBRARY} ${AVFORMAT_LIBRARY} ${AVUTIL_LIBRARY} ${SWSCALE_LIBRARY} ${SWRESAMPLE_LIBRARY}
    ${WEBP_LIBRARY} ${WEBPMUX_LIBRARY}
    d2d1 dwrite d3d11 dxgi dxguid dwmapi mfplat mfreadwrite mfuuid bcrypt
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 windowscodecs winhttp windowsapp Shcore imm32 ws2_32 winmm
)
if(MSVC)
    # 冷启动按需延迟加载 12 个重型多媒体/AI DLL（PE 导入表已验证 100% 纯函数导入、0 数据导入、冷启动 0 调用），
    # 配合 CaptureDelayLoadHook.cpp 根目录安全寻址，冷启动直接免映射 ~47 MB DLL 映像。
    target_link_libraries(Plugin_Capture PRIVATE delayimp)
    target_link_options(Plugin_Capture PRIVATE
        /DELAYLOAD:avcodec-62.dll
        /DELAYLOAD:avformat-62.dll
        /DELAYLOAD:avutil-60.dll
        /DELAYLOAD:swscale-9.dll
        /DELAYLOAD:swresample-6.dll
        /DELAYLOAD:libwebp.dll
        /DELAYLOAD:libwebpmux.dll
        /DELAYLOAD:mfplat.dll
        /DELAYLOAD:mfreadwrite.dll
        $<$<NOT:$<CONFIG:Debug>>:/DELAYLOAD:opencv_imgproc4.dll>
        $<$<NOT:$<CONFIG:Debug>>:/DELAYLOAD:opencv_imgcodecs4.dll>
        $<$<NOT:$<CONFIG:Debug>>:/DELAYLOAD:opencv_photo4.dll>
        $<$<NOT:$<CONFIG:Debug>>:/DELAYLOAD:opencv_dnn4.dll>
        $<$<NOT:$<CONFIG:Debug>>:/DELAYLOAD:opencv_objdetect4.dll>
        $<$<CONFIG:Debug>:/DELAYLOAD:opencv_imgproc4d.dll>
        $<$<CONFIG:Debug>:/DELAYLOAD:opencv_imgcodecs4d.dll>
        $<$<CONFIG:Debug>:/DELAYLOAD:opencv_photo4d.dll>
        $<$<CONFIG:Debug>:/DELAYLOAD:opencv_dnn4d.dll>
        $<$<CONFIG:Debug>:/DELAYLOAD:opencv_objdetect4d.dll>
    )
endif()
if(FFMPEG_INCLUDE_DIR)
    target_include_directories(Plugin_Capture PRIVATE ${FFMPEG_INCLUDE_DIR})
endif()
if(WEBP_INCLUDE_DIR)
    target_include_directories(Plugin_Capture PRIVATE ${WEBP_INCLUDE_DIR})
endif()
if(OpenCV_FOUND)
    target_include_directories(Plugin_Capture PRIVATE ${OpenCV_INCLUDE_DIRS})
endif()
set_target_properties(Plugin_Capture PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin/plugins")

# ── 3.5. Plugin_Keycast (动态库) ────────────────────────────────────────────────
add_library(Plugin_Keycast SHARED src/keycast/PluginEntry.cpp $<TARGET_OBJECTS:keycast_objects>)
tools3000_add_version_resource(Plugin_Keycast "Tools3000 Keycast Plugin" "Plugin_Keycast.dll" VFT_DLL)
tools3000_add_plugin_manifest(Plugin_Keycast)
target_compile_definitions(Plugin_Keycast PRIVATE PLUGIN_EXPORTS)
target_include_directories(Plugin_Keycast PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Plugin_Keycast PRIVATE Tools3000Core
    d2d1 dwrite msimg32 user32 shell32 shcore dwmapi
)
set_target_properties(Plugin_Keycast PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin/plugins")

# ── 3.6. Plugin_Search (动态库) ────────────────────────────────────────────────
set(SEARCH_PLUGIN_OTHER_SOURCES
    src/search/SearchPlugin.cpp
    src/search/SearchFolderIndexBridge.cpp
    src/search/SearchInteractionHandlers.cpp
)
add_library(Plugin_Search SHARED ${SEARCH_PLUGIN_OTHER_SOURCES} $<TARGET_OBJECTS:search_objects>)
tools3000_add_version_resource(Plugin_Search "Tools3000 Search Plugin" "Plugin_Search.dll" VFT_DLL)
tools3000_add_plugin_manifest(Plugin_Search)
target_compile_definitions(Plugin_Search PRIVATE PLUGIN_EXPORTS)
target_include_directories(Plugin_Search PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Plugin_Search PRIVATE Tools3000Core nlohmann_json::nlohmann_json spdlog::spdlog advapi32 shell32 bcrypt version windowscodecs propsys ole32 oleaut32)
set_target_properties(Plugin_Search PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin/plugins")

# ── 3.7. Plugin_DialogEnhancer (动态库) ────────────────────────────────────────
set(DIALOG_OTHER_SOURCES
    src/dialog/DialogEngine.cpp
    src/dialog/DialogRibbonOverlay.cpp
    src/dialog/PluginEntry.cpp
)
add_library(Plugin_DialogEnhancer SHARED ${DIALOG_OTHER_SOURCES} $<TARGET_OBJECTS:dialog_objects>)
tools3000_add_version_resource(Plugin_DialogEnhancer "Tools3000 Dialog Enhancer Plugin" "Plugin_DialogEnhancer.dll" VFT_DLL)
tools3000_add_plugin_manifest(Plugin_DialogEnhancer)
target_compile_definitions(Plugin_DialogEnhancer PRIVATE PLUGIN_EXPORTS)
target_include_directories(Plugin_DialogEnhancer PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Plugin_DialogEnhancer PRIVATE Tools3000Core
    d2d1 dwrite msimg32 user32 shell32 shcore ole32 oleaut32 shlwapi
)
set_target_properties(Plugin_DialogEnhancer PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin/plugins")

# ── 4. Tools3000 Host (可执行文件) ─────────────────────────────────────────────
set(HOST_OTHER_SOURCES
    src/main.cpp
    src/ui/SlintClipboardWindow.cpp
    src/ui/ClipboardHoverPreviewWindow.cpp
    src/ui/FileLocksmithWindow.cpp
    src/ui/QuickLookWindow.cpp
    src/ui/ToastOverlay.cpp
    src/Tools3000.rc
    src/Tools3000.manifest
)
add_executable(Tools3000 WIN32 ${HOST_OTHER_SOURCES} $<TARGET_OBJECTS:ui_objects> $<TARGET_OBJECTS:host_core_objects> $<TARGET_OBJECTS:host_app_objects>)
add_dependencies(Tools3000 tools3000_clipboard_rs_target tools3000_kbd_remap_rs_target)
set_target_properties(Tools3000 PROPERTIES OUTPUT_NAME "Tools3000")
tools3000_add_version_resource(Tools3000 "Tools3000 Desktop Productivity Toolkit" "Tools3000.exe" VFT_APP)
target_include_directories(Tools3000 PRIVATE ${CMAKE_SOURCE_DIR}/src)
target_link_libraries(Tools3000 PRIVATE "${RUST_CLIPBOARD_LIB}" "${RUST_KBD_REMAP_LIB}" Tools3000Core
    shlwapi shell32 user32 gdi32 ole32 oleaut32 advapi32 comctl32 comdlg32 shcore d2d1 dwrite wtsapi32 dwmapi windowscodecs version propsys ${TOOLS3000_RUST_STD_WIN_LIBS}
)

# A runnable host build must contain the same validated plugin bundle that the
# installer ships. Depending on every plugin also prevents stale DLLs from a
# previous build being paired with missing or outdated manifests.
add_dependencies(Tools3000 Plugin_Gesture Plugin_Capture Plugin_Keycast Plugin_Search Plugin_DialogEnhancer)

add_custom_command(TARGET Tools3000 POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:Tools3000>/plugins"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:Plugin_Gesture>" "$<TARGET_FILE_DIR:Tools3000>/plugins/$<TARGET_FILE_NAME:Plugin_Gesture>"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE_DIR:Plugin_Gesture>/Plugin_Gesture.plugin.json" "$<TARGET_FILE_DIR:Tools3000>/plugins/Plugin_Gesture.plugin.json"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:Plugin_Capture>" "$<TARGET_FILE_DIR:Tools3000>/plugins/$<TARGET_FILE_NAME:Plugin_Capture>"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE_DIR:Plugin_Capture>/Plugin_Capture.plugin.json" "$<TARGET_FILE_DIR:Tools3000>/plugins/Plugin_Capture.plugin.json"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:Plugin_Keycast>" "$<TARGET_FILE_DIR:Tools3000>/plugins/$<TARGET_FILE_NAME:Plugin_Keycast>"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE_DIR:Plugin_Keycast>/Plugin_Keycast.plugin.json" "$<TARGET_FILE_DIR:Tools3000>/plugins/Plugin_Keycast.plugin.json"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:Plugin_Search>" "$<TARGET_FILE_DIR:Tools3000>/plugins/$<TARGET_FILE_NAME:Plugin_Search>"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE_DIR:Plugin_Search>/Plugin_Search.plugin.json" "$<TARGET_FILE_DIR:Tools3000>/plugins/Plugin_Search.plugin.json"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE:Plugin_DialogEnhancer>" "$<TARGET_FILE_DIR:Tools3000>/plugins/$<TARGET_FILE_NAME:Plugin_DialogEnhancer>"
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
        "$<TARGET_FILE_DIR:Plugin_DialogEnhancer>/Plugin_DialogEnhancer.plugin.json" "$<TARGET_FILE_DIR:Tools3000>/plugins/Plugin_DialogEnhancer.plugin.json"
    COMMAND powershell -NoProfile -ExecutionPolicy Bypass -File "${CMAKE_SOURCE_DIR}/scripts/sync-delayed-dlls.ps1"
        -TargetDir "$<TARGET_FILE_DIR:Tools3000>"
        -SearchDirs "${CMAKE_SOURCE_DIR}/vcpkg_installed/${VCPKG_TARGET_TRIPLET}/$<$<CONFIG:Debug>:debug/>bin;${CMAKE_BINARY_DIR}/vcpkg_installed/${VCPKG_TARGET_TRIPLET}/$<$<CONFIG:Debug>:debug/>bin;$<TARGET_FILE_DIR:Plugin_Capture>"
    COMMENT "Deploying validated plugin bundle and delayed DLL dependencies beside Tools3000..."
)

# ── 5. Tools3000_Service (后台高权限服务) ─────────────────────────────────────────────
add_executable(Tools3000_Service src/service/main.cpp $<TARGET_OBJECTS:service_objects>)
add_dependencies(Tools3000_Service tools3000_content_rs_target)
set_target_properties(Tools3000_Service PROPERTIES OUTPUT_NAME "Tools3000_Service")
tools3000_add_version_resource(Tools3000_Service "Tools3000 File Index Service" "Tools3000_Service.exe" VFT_APP)
target_compile_definitions(Tools3000_Service PRIVATE UNICODE _UNICODE)
target_link_libraries(Tools3000_Service PRIVATE "${RUST_CONTENT_LIB}" spdlog::spdlog fmt::fmt nlohmann_json::nlohmann_json ZLIB::ZLIB advapi32 user32 shell32 ole32 wtsapi32 dbghelp ${TOOLS3000_RUST_STD_WIN_LIBS})

if(MSVC AND TOOLS3000_ENABLE_MSVC_ANALYSIS)
    foreach(ANALYSIS_TARGET Tools3000Core Plugin_Search Tools3000_Service service_objects)
        target_compile_options(${ANALYSIS_TARGET} PRIVATE /analyze /analyze:external-)
    endforeach()
endif()

# ── PCH 预编译头配置 (仅在真正支持 sccache 的非 MSBuild 生成器下自动关闭 PCH) ───
set(_TOOLS3000_DEFAULT_PCH ON)
if("${CMAKE_CXX_COMPILER_LAUNCHER}" MATCHES "sccache" AND NOT MSVC_IDE)
    set(_TOOLS3000_DEFAULT_PCH OFF)
endif()
option(TOOLS3000_ENABLE_PCH "Enable MSVC precompiled headers (disable when using sccache on non-IDE generators)" ${_TOOLS3000_DEFAULT_PCH})

set(CORE_PCH_HEADER "${CMAKE_SOURCE_DIR}/src/core/CorePch.h")
if(TOOLS3000_ENABLE_PCH)
    set(PCH_TARGETS
        Tools3000Core
        gesture_objects
        capture_core_objects
        capture_pin_objects
        capture_recorder_objects
        capture_editor_objects
        ocr_objects
        search_objects
        keycast_objects
        service_objects
        dialog_objects
        ui_objects
        host_core_objects
        host_app_objects
        Plugin_Gesture
        Plugin_Capture
        Plugin_Keycast
        Plugin_Search
        Plugin_DialogEnhancer
        Tools3000
        Tools3000_Service
    )
    foreach(PCH_TARGET ${PCH_TARGETS})
        if(TARGET ${PCH_TARGET})
            target_precompile_headers(${PCH_TARGET} PRIVATE "${CORE_PCH_HEADER}")
        endif()
    endforeach()
endif()

# ── 6. 自动化测试 (多领域高内聚测试矩阵 + CAT-TIA 自发现注册表) ───────────────
include(CTest)
if(BUILD_TESTING)
    find_package(GTest CONFIG REQUIRED)

    # 共享极薄测试主入口对象库 (DIP 退出钩子，零重型模块硬依赖)
    add_library(Tools3000TestMain OBJECT
        tests/unit/test_harness_main.cpp
    )
    target_include_directories(Tools3000TestMain PUBLIC ${CMAKE_SOURCE_DIR}/tests/unit ${CMAKE_SOURCE_DIR}/src)
    target_link_libraries(Tools3000TestMain PUBLIC GTest::gtest GTest::gmock user32)

    if(TOOLS3000_ENABLE_PCH)
        target_precompile_headers(Tools3000TestMain PRIVATE "${CORE_PCH_HEADER}")
    endif()

    set(TOOLS3000_UNIT_TEST_TARGETS "")
    set(TOOLS3000_UNIT_TEST_REGISTRY_ENTRIES "")

    function(_tools3000_json_string_array OUT_VAR)
        set(_items "")
        foreach(_val IN LISTS ARGN)
            string(REPLACE "\\" "\\\\" _esc "${_val}")
            string(REPLACE "\"" "\\\"" _esc "${_esc}")
            list(APPEND _items "\"${_esc}\"")
        endforeach()
        string(JOIN ", " _joined ${_items})
        set(${OUT_VAR} "[${_joined}]" PARENT_SCOPE)
    endfunction()

    # 开放封闭测试套件注册宏：
    # 以后增删任意业务领域测试，只需增删 1 处 tools3000_add_unit_test_suite(...)，
    # CTest、聚合成目标 Tools3000Tests 与 CAT-TIA 自发现注册表自动同步，零硬编码漂移！
    function(tools3000_add_unit_test_suite)
        cmake_parse_arguments(SUITE
            "DESKTOP_EXCLUSIVE;USES_OCR_MODELS;BIGOBJ"
            "DOMAIN;TARGET;TIER;RESOURCE_POOL"
            "SOURCES;OBJECT_LIBS;LINK_LIBS;CMAKE_DEPS;INCLUDE_DIRS;OWNED_DIRS;TEST_SOURCES;FALLBACK_DIRS;FIXTURE_DIRS"
            ${ARGN}
        )
        if(NOT SUITE_TIER)
            set(SUITE_TIER "standard")
        endif()
        if(NOT SUITE_RESOURCE_POOL)
            if(SUITE_DESKTOP_EXCLUSIVE)
                set(SUITE_RESOURCE_POOL "desktop-exclusive")
            else()
                set(SUITE_RESOURCE_POOL "cpu-parallel")
            endif()
        endif()

        set(_obj_exprs "$<TARGET_OBJECTS:Tools3000TestMain>")
        foreach(_olib IN LISTS SUITE_OBJECT_LIBS)
            list(APPEND _obj_exprs "$<TARGET_OBJECTS:${_olib}>")
        endforeach()

        add_executable(${SUITE_TARGET} ${SUITE_SOURCES} ${_obj_exprs})
        if(TOOLS3000_ENABLE_PCH)
            target_precompile_headers(${SUITE_TARGET} PRIVATE "${CORE_PCH_HEADER}")
        endif()
        target_include_directories(${SUITE_TARGET} PRIVATE
            ${CMAKE_SOURCE_DIR}/src
            ${CMAKE_SOURCE_DIR}/tests/unit
            ${SUITE_INCLUDE_DIRS}
        )
        if(MSVC AND SUITE_BIGOBJ)
            target_compile_options(${SUITE_TARGET} PRIVATE /bigobj)
        endif()
        target_link_libraries(${SUITE_TARGET} PRIVATE
            Tools3000Core
            GTest::gtest
            GTest::gmock
            ${SUITE_LINK_LIBS}
        )
        if(SUITE_CMAKE_DEPS)
            add_dependencies(${SUITE_TARGET} ${SUITE_CMAKE_DEPS})
        endif()

        add_test(NAME "Tools3000.Unit.${SUITE_DOMAIN}" COMMAND ${SUITE_TARGET})

        set(_all_deps ${SUITE_OBJECT_LIBS} ${SUITE_CMAKE_DEPS} Tools3000Core Tools3000TestMain)
        list(REMOVE_DUPLICATES _all_deps)

        _tools3000_json_string_array(_deps_json ${_all_deps})
        _tools3000_json_string_array(_owned_json ${SUITE_OWNED_DIRS})
        _tools3000_json_string_array(_tests_json ${SUITE_SOURCES} ${SUITE_TEST_SOURCES})
        _tools3000_json_string_array(_fallback_json ${SUITE_FALLBACK_DIRS})
        _tools3000_json_string_array(_fixtures_json ${SUITE_FIXTURE_DIRS})

        if(SUITE_DESKTOP_EXCLUSIVE)
            set(_de_bool "true")
        else()
            set(_de_bool "false")
        endif()
        if(SUITE_USES_OCR_MODELS)
            set(_ocr_bool "true")
        else()
            set(_ocr_bool "false")
        endif()

        set(_entry "    {\n      \"domain\": \"${SUITE_DOMAIN}\",\n      \"target\": \"${SUITE_TARGET}\",\n      \"tier\": \"${SUITE_TIER}\",\n      \"resourcePool\": \"${SUITE_RESOURCE_POOL}\",\n      \"desktopExclusive\": ${_de_bool},\n      \"usesOcrModels\": ${_ocr_bool},\n      \"cmakeDeps\": ${_deps_json},\n      \"ownedDirs\": ${_owned_json},\n      \"testSources\": ${_tests_json},\n      \"fallbackDirs\": ${_fallback_json},\n      \"fixtureDirs\": ${_fixtures_json}\n    }")

        set(_targets_list ${TOOLS3000_UNIT_TEST_TARGETS})
        list(APPEND _targets_list ${SUITE_TARGET})
        set(TOOLS3000_UNIT_TEST_TARGETS "${_targets_list}" PARENT_SCOPE)

        set(_entries_list ${TOOLS3000_UNIT_TEST_REGISTRY_ENTRIES})
        list(APPEND _entries_list "${_entry}")
        set(TOOLS3000_UNIT_TEST_REGISTRY_ENTRIES "${_entries_list}" PARENT_SCOPE)
    endfunction()

    # 1. Core + IndustryPreview (0 FFmpeg / 0 OpenCV / 0 ONNX)
    tools3000_add_unit_test_suite(
        DOMAIN core
        TARGET Tools3000Tests_Core
        TIER standard
        DESKTOP_EXCLUSIVE
        BIGOBJ
        SOURCES
            tests/unit/test_core_suite.cpp
            tests/unit/test_industry_preview_suite.cpp
        OBJECT_LIBS ui_objects gesture_objects service_objects dialog_objects
        CMAKE_DEPS tools3000_content_rs_target tools3000_clipboard_rs_target tools3000_kbd_remap_rs_target
        LINK_LIBS
            "${RUST_CONTENT_LIB}" "${RUST_CLIPBOARD_LIB}" "${RUST_KBD_REMAP_LIB}"
            ZLIB::ZLIB user32 shell32 gdi32 msimg32 dwmapi dcomp windowscodecs d3d11 dxgi
            ole32 oleaut32 wbemuuid shcore advapi32 shlwapi d2d1 dwrite winmm winhttp
            windowsapp dbghelp version propsys uiautomationcore ${TOOLS3000_RUST_STD_WIN_LIBS}
        OWNED_DIRS src/core src/common src/clipboard src/keyboard_remapper src/text_expander
        TEST_SOURCES tests/unit/test_core.inc tests/unit/test_backup_v2.inc tests/unit/test_config_domain_sync.inc tests/unit/test_industry_preview.inc tests/unit/test_shell_integration_manager.inc tests/unit/test_quicklook_file_dialog.inc tests/unit/test_data_dir_migration.inc tests/unit/test_process_shutdown.inc tests/unit/test_i18n_overlay_v1722.inc tests/unit/test_auto_theme_v1722.inc tests/unit/test_seasonal_decorations_v1722.inc tests/unit/test_remapper_fullscreen_v1722.inc tests/unit/test_hotkey_conflict_v1722.inc tests/unit/test_safe_path_probe.inc tests/unit/test_runtime_capabilities.inc tests/unit/test_virtual_desktop_compat.inc
        FALLBACK_DIRS src/core src/common src/ui src/clipboard src/keyboard_remapper src/gesture src/service
    )

    # 2. Gesture + HotCorners (0 FFmpeg / 0 OpenCV / 0 ONNX)
    tools3000_add_unit_test_suite(
        DOMAIN gesture
        TARGET Tools3000Tests_Gesture
        TIER fast
        DESKTOP_EXCLUSIVE
        BIGOBJ
        SOURCES
            tests/unit/test_gesture_suite.cpp
        OBJECT_LIBS gesture_objects ui_objects
        CMAKE_DEPS tools3000_clipboard_rs_target tools3000_kbd_remap_rs_target Plugin_Gesture
        LINK_LIBS
            "${RUST_CLIPBOARD_LIB}" "${RUST_KBD_REMAP_LIB}"
            user32 shell32 gdi32 dwmapi dcomp windowscodecs d3d11 dxgi
            ole32 oleaut32 wbemuuid shcore advapi32 shlwapi d2d1 dwrite winmm
            windowsapp version ${TOOLS3000_RUST_STD_WIN_LIBS}
        OWNED_DIRS src/gesture
        TEST_SOURCES tests/unit/test_gesture.inc tests/unit/test_gesture_tiers.inc
        FALLBACK_DIRS src/gesture src/tray
    )

    # 3. Search + Service + ContentSearch (纯并发 cpu-parallel，0 FFmpeg / 0 OpenCV / 0 ONNX)
    tools3000_add_unit_test_suite(
        DOMAIN search
        TARGET Tools3000Tests_Search
        TIER fast
        BIGOBJ
        RESOURCE_POOL cpu-parallel
        SOURCES
            tests/unit/test_search_suite.cpp
        OBJECT_LIBS service_objects search_objects
        CMAKE_DEPS tools3000_content_rs_target Plugin_Search
        LINK_LIBS
            "${RUST_CONTENT_LIB}"
            ZLIB::ZLIB user32 shell32 ole32 oleaut32 advapi32 shlwapi
            windowscodecs propsys version dbghelp ${TOOLS3000_RUST_STD_WIN_LIBS}
        OWNED_DIRS src/search src/service
        TEST_SOURCES tests/unit/test_search.inc tests/unit/test_search_folder_index.inc tests/unit/test_search_ifilter_isolation.inc
        FALLBACK_DIRS src/search src/service
    )

    # 4. Dialog Enhancer (最轻目标，纯并发 cpu-parallel)
    tools3000_add_unit_test_suite(
        DOMAIN dialog
        TARGET Tools3000Tests_Dialog
        TIER fast
        RESOURCE_POOL cpu-parallel
        SOURCES
            tests/unit/test_dialog_suite.cpp
        OBJECT_LIBS dialog_objects
        CMAKE_DEPS Plugin_DialogEnhancer
        LINK_LIBS
            d2d1 dwrite msimg32 user32 shell32 shcore ole32 oleaut32 shlwapi UIAutomationCore
        OWNED_DIRS src/dialog
        TEST_SOURCES tests/unit/test_dialog.inc tests/unit/test_dialog_system_recent.inc
        FALLBACK_DIRS src/dialog
    )

    # 5. UI Lifecycle + Keycast + Remote + TextExpander (4 路并发编译，0 FFmpeg / 0 OpenCV / 0 ONNX)
    tools3000_add_unit_test_suite(
        DOMAIN ui
        TARGET Tools3000Tests_Ui
        TIER fast
        DESKTOP_EXCLUSIVE
        BIGOBJ
        SOURCES
            tests/unit/test_ui_lifecycle_suite.cpp
            tests/unit/test_remote_suite.cpp
            tests/unit/test_keycast_translator_suite.cpp
            tests/unit/test_text_expander_suite.cpp
        OBJECT_LIBS ui_objects keycast_objects host_core_objects
        CMAKE_DEPS tools3000_clipboard_rs_target tools3000_kbd_remap_rs_target Plugin_Keycast
        LINK_LIBS
            "${RUST_CLIPBOARD_LIB}" "${RUST_KBD_REMAP_LIB}"
            user32 shell32 gdi32 msimg32 dwmapi windowscodecs d2d1 dwrite
            ole32 oleaut32 shcore advapi32 shlwapi comdlg32 wtsapi32 version propsys uiautomationcore ${TOOLS3000_RUST_STD_WIN_LIBS}
        OWNED_DIRS src/ui src/tray src/keycast src/text_expander src/core/remote src/keyboard_remapper src/host
        TEST_SOURCES
            tests/unit/test_ui_lifecycle.inc
            tests/unit/test_screen_annotator.inc
            tests/unit/test_remote.inc
            tests/unit/test_keycast_translator.inc
            tests/unit/test_text_expander.inc
            tests/unit/test_capture_transient_overlay.inc
        FALLBACK_DIRS src/ui src/tray src/keycast src/text_expander src/core/remote src/keyboard_remapper
    )

    # 6. Capture + Pin + Markup + Studio Recorder
    tools3000_add_unit_test_suite(
        DOMAIN capture
        TARGET Tools3000Tests_Capture
        TIER standard
        DESKTOP_EXCLUSIVE
        BIGOBJ
        SOURCES
            tests/unit/test_capture_suite.cpp
        OBJECT_LIBS capture_core_objects capture_pin_objects capture_recorder_objects capture_editor_objects ocr_objects
        CMAKE_DEPS Plugin_Capture Tools3000
        INCLUDE_DIRS ${FFMPEG_INCLUDE_DIR} ${WEBP_INCLUDE_DIR} ${OpenCV_INCLUDE_DIRS}
        LINK_LIBS
            "${RUST_DISPLAY_LIB}"
            ZLIB::ZLIB user32 shell32 gdi32 msimg32 dwmapi dcomp windowscodecs d3d11 dxgi
            ole32 oleaut32 wbemuuid shcore advapi32 mfplat mfreadwrite mfuuid shlwapi
            d2d1 dwrite winmm winhttp windowsapp dbghelp version
            propsys uiautomationcore ${TOOLS3000_RUST_STD_WIN_LIBS}
            ${AVCODEC_LIBRARY} ${AVFORMAT_LIBRARY} ${AVUTIL_LIBRARY}
            ${SWSCALE_LIBRARY} ${SWRESAMPLE_LIBRARY} ${WEBP_LIBRARY} ${WEBPMUX_LIBRARY} ${OpenCV_LIBS} ZXing::ZXing
        OWNED_DIRS src/capture
        TEST_SOURCES tests/unit/test_capture.inc tests/unit/test_capture_bindings.inc tests/unit/test_capture_collage.inc tests/unit/test_capture_detection_stability.inc tests/unit/test_scroll_pan.inc tests/unit/test_studio_recorder.inc tests/unit/test_capture_feedback_sound.inc tests/unit/test_hud_avoidance_h1.inc tests/unit/test_scroll_capture_v2.inc tests/unit/test_beauty_shell_443.inc tests/unit/test_pin_fold_drag.inc tests/unit/test_capture_multi_monitor.inc tests/unit/test_capture_window_frame_snap.inc tests/unit/test_pin_auto_fit.inc tests/unit/test_recorder_hw_v1722.inc tests/unit/test_markup_sidecar_v1722.inc tests/unit/test_color_a11y_compat.inc
        FALLBACK_DIRS src/capture src/ocr
        FIXTURE_DIRS tests/visual/shortcut_hint_preview.cpp
    )

    # 7. Heavy ONNX DeepOcr & LiveOCR (独立剥离：未动 OCR/Capture 时 0 秒跳过重型模型推理！)
    tools3000_add_unit_test_suite(
        DOMAIN ocr
        TARGET Tools3000Tests_Ocr
        TIER heavy
        DESKTOP_EXCLUSIVE
        USES_OCR_MODELS
        SOURCES
            tests/unit/test_live_ocr_suite.cpp
        OBJECT_LIBS capture_core_objects capture_pin_objects capture_recorder_objects capture_editor_objects ocr_objects
        CMAKE_DEPS Plugin_Capture Tools3000
        INCLUDE_DIRS ${FFMPEG_INCLUDE_DIR} ${WEBP_INCLUDE_DIR} ${OpenCV_INCLUDE_DIRS}
        LINK_LIBS
            "${RUST_DISPLAY_LIB}"
            ZLIB::ZLIB user32 shell32 gdi32 msimg32 dwmapi dcomp windowscodecs d3d11 dxgi
            ole32 oleaut32 shcore advapi32 mfplat mfreadwrite mfuuid shlwapi
            d2d1 dwrite winmm winhttp windowsapp version ${TOOLS3000_RUST_STD_WIN_LIBS}
            ${AVCODEC_LIBRARY} ${AVFORMAT_LIBRARY} ${AVUTIL_LIBRARY}
            ${SWSCALE_LIBRARY} ${SWRESAMPLE_LIBRARY} ${WEBP_LIBRARY} ${WEBPMUX_LIBRARY} ${OpenCV_LIBS} ZXing::ZXing
        OWNED_DIRS src/ocr
        TEST_SOURCES tests/unit/test_live_ocr.inc tests/unit/test_ocr_homoglyph.inc
        FALLBACK_DIRS src/ocr src/capture
        FIXTURE_DIRS tests/fixtures/ocr
    )

    # 聚合元目标 Tools3000Tests：保持 cmake --build build --target Tools3000Tests 100% 向后兼容
    add_custom_target(Tools3000Tests DEPENDS ${TOOLS3000_UNIT_TEST_TARGETS})

    # 幂等生成 CAT-TIA 测试自发现注册表（内容未变时不写盘，保护增量时间戳）
    string(JOIN ",\n" _registry_suites_json ${TOOLS3000_UNIT_TEST_REGISTRY_ENTRIES})
    set(_registry_json "{\n  \"schemaVersion\": 1,\n  \"generatedBy\": \"CMakeLists.txt\",\n  \"suites\": [\n${_registry_suites_json}\n  ]\n}\n")
    set(_registry_path "${CMAKE_BINARY_DIR}/tools3000_test_registry.json")
    set(_existing_registry "")
    if(EXISTS "${_registry_path}")
        file(READ "${_registry_path}" _existing_registry)
    endif()
    if(NOT "${_existing_registry}" STREQUAL "${_registry_json}")
        file(WRITE "${_registry_path}" "${_registry_json}")
    endif()

    # Manual visual QA helper. It uses the production Direct2D renderer, writes
    # a bitmap preview, and verifies repeated show/hide does not leak GDI/USER
    # objects. EXCLUDE_FROM_ALL keeps it out of normal builds and installers.
    add_executable(Tools3000ShortcutHintPreview EXCLUDE_FROM_ALL
        tests/visual/shortcut_hint_preview.cpp
        src/capture/core/FloatingGlassBar.cpp
        src/capture/core/ShortcutHintOverlay.cpp
        src/capture/core/CaptureBindings.cpp
    )
    add_dependencies(Tools3000ShortcutHintPreview tools3000_display_rs_target)
    target_include_directories(Tools3000ShortcutHintPreview PRIVATE ${CMAKE_SOURCE_DIR}/src)
    if(OpenCV_FOUND)
        target_include_directories(Tools3000ShortcutHintPreview PRIVATE ${OpenCV_INCLUDE_DIRS})
    endif()
    target_link_libraries(Tools3000ShortcutHintPreview PRIVATE Tools3000Core
        "${RUST_DISPLAY_LIB}" ${TOOLS3000_RUST_STD_WIN_LIBS}
        opencv_core opencv_imgproc
        d2d1 dwrite shcore user32 gdi32 dwmapi)

    add_executable(Tools3000NativeOverlayPreview EXCLUDE_FROM_ALL
        tests/visual/native_overlay_preview.cpp
        src/keycast/KeycastOverlay.cpp
        src/ocr/OcrTableReconstructor.cpp
        src/ocr/OcrParagraphMergePolicy.cpp
        src/ocr/OcrWorkbenchDocument.cpp
        src/ocr/OcrResultWindow.cpp
        src/ocr/OcrResultWindowWorkbench.cpp
        src/ui/ToastOverlay.cpp
    )
    target_include_directories(Tools3000NativeOverlayPreview PRIVATE ${CMAKE_SOURCE_DIR}/src)
    if(OpenCV_FOUND)
        target_include_directories(Tools3000NativeOverlayPreview PRIVATE ${OpenCV_INCLUDE_DIRS})
    endif()
    target_link_libraries(Tools3000NativeOverlayPreview PRIVATE Tools3000Core
        opencv_core opencv_imgproc
        d2d1 dwrite shcore user32 gdi32 dwmapi msimg32)

    # Cross-process IFileDialog integration gate. It is intentionally
    # excluded from normal builds because it briefly opens a real native dialog.
    add_executable(Tools3000DialogNavigatorIntegration EXCLUDE_FROM_ALL
        tests/integration/dialog_navigator_integration.cpp
        src/dialog/DialogNavigator.cpp
    )
    target_include_directories(Tools3000DialogNavigatorIntegration PRIVATE ${CMAKE_SOURCE_DIR}/src)
    target_link_libraries(Tools3000DialogNavigatorIntegration PRIVATE Tools3000Core
        user32 shell32 shlwapi ole32 UIAutomationCore)

    # Native DeepOcrEngine cross-version benchmark harness (PP-OCRv4/v5/v6).
    # Excluded from normal builds and installers.
    add_executable(Tools3000OcrBench EXCLUDE_FROM_ALL
        tests/benchmark/ocr_engine_bench.cpp
        src/ocr/OcrEngine.cpp
        src/ocr/OcrParagraphMergePolicy.cpp
        src/ocr/DeepOcrEngine.cpp
        src/ocr/DeepOcrEngineCanary.cpp
        src/ocr/DeepOcrEngineModel.cpp
        src/ocr/DeepOcrEnginePostprocess.cpp
        src/ocr/DeepOcrTileDetector.cpp
        src/ocr/OcrWorkerClient.cpp
        src/ocr/OcrWorkerHost.cpp
        src/ocr/OcrTableReconstructor.cpp
    )
    target_include_directories(Tools3000OcrBench PRIVATE ${CMAKE_SOURCE_DIR}/src ${OpenCV_INCLUDE_DIRS})
    target_link_libraries(Tools3000OcrBench PRIVATE Tools3000Core nlohmann_json::nlohmann_json
        opencv_core opencv_imgproc opencv_imgcodecs opencv_photo opencv_dnn opencv_objdetect
        ZXing::ZXing
        d3d11 dxgi dxguid ole32 oleaut32 winhttp windowsapp psapi user32 gdi32 shell32 shlwapi advapi32
    )
endif()

if(EXISTS "${CMAKE_SOURCE_DIR}/resources/locales")
    add_custom_command(TARGET Tools3000 POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:Tools3000>/resources/locales"
        COMMAND ${CMAKE_COMMAND} -E copy_directory
            "${CMAKE_SOURCE_DIR}/resources/locales"
            "$<TARGET_FILE_DIR:Tools3000>/resources/locales"
        COMMENT "Syncing native i18n locale catalogs..."
    )
endif()

if(EXISTS "${CMAKE_SOURCE_DIR}/resources/opencc/t3k_opencc.bin")
    add_custom_command(TARGET Tools3000Core POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:Tools3000Core>/resources/opencc"
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${CMAKE_SOURCE_DIR}/resources/opencc/t3k_opencc.bin"
            "$<TARGET_FILE_DIR:Tools3000Core>/resources/opencc/t3k_opencc.bin"
        COMMENT "Deploying bundled OpenCC dictionary pack beside Tools3000Core..."
    )
endif()

if(EXISTS "${CMAKE_SOURCE_DIR}/resources/fonts/noto-sans-sc-500.woff2")
    add_custom_command(TARGET Tools3000 POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E make_directory "$<TARGET_FILE_DIR:Tools3000>/resources/fonts"
        COMMAND ${CMAKE_COMMAND} -E copy_if_different
            "${CMAKE_SOURCE_DIR}/resources/fonts/noto-sans-sc-500.woff2"
            "$<TARGET_FILE_DIR:Tools3000>/resources/fonts/noto-sans-sc-500.woff2"
        COMMENT "Deploying bundled Noto Sans SC font beside Tools3000..."
    )
endif()

# ── 安装规则 ──────────────────────────────────────────────────────────────────
install(TARGETS Tools3000 Tools3000_Service Tools3000Core RUNTIME DESTINATION bin)
install(TARGETS Plugin_Gesture Plugin_Capture Plugin_Keycast Plugin_Search Plugin_DialogEnhancer RUNTIME DESTINATION bin/plugins)
install(DIRECTORY "${CMAKE_SOURCE_DIR}/resources/" DESTINATION bin/resources
    PATTERN "*.py" EXCLUDE
    PATTERN "*.ps1" EXCLUDE
    PATTERN "installer" EXCLUDE
    PATTERN "svg" EXCLUDE
)
