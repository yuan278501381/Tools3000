# 界面颜色

GPUI 和截图插件在构建时共用两个 Rust 源文件，各自运行，不需要启动另一端。

- `accents.rs` 定义六组预设、深浅色阶和历史别名。这里的颜色均为 sRGB，不能写入已经校正过的值。
- `display.rs` 按 Windows 显示设备名检查高级颜色状态并解析显示器的 RGB 矩阵与传输曲线。检测到系统接管、标准 sRGB、找不到配置或配置不支持时直通。
- `native.rs` 是原生调用接口。CMake 用项目现有的 Rust 工具链编译静态库。GPUI 直接引入前两个模块。
- `src/capture/CaptureDisplayPalette.cpp` 在后台批量转换界面 RGB。输入来自未校正的主题调色板。透明度、标注色值、取色结果、截图和导出内容均不传入此接口。

## 新增原生界面

在绘制前确定目标显示器，按显示器、主题和配置版本缓存结果。显示配置变化时使缓存失效。切勿在每帧读取 ICC，或将校正结果存回用户配置。跨屏控件整块使用覆盖面积最大的显示器。后台结果尚未到达时绘制原始 sRGB 颜色。

## 验证

在 Windows 的仓库根目录执行以下命令。`build` 为已有构建目录。

```powershell
rustc --edition 2021 --test src/color/native.rs -o build/display-tests.exe
.\build\display-tests.exe
cargo test --manifest-path src/ui_gpui/gpui_host/Cargo.toml --locked color_management
cmake --build build --config Release --target Tools3000Tests_Capture
.\build\bin\Release\Tools3000Tests_Capture.exe --gtest_filter=CaptureToolbarTest.DisplayPaletteWorkerPublishesAndPreservesOpacity
```

实机比较时先固定相同的主题、材质、背景和亮度，在 sRGB 和广色域显示器上分别检查纯色控件。切换 HDR 或自动色彩管理后重新打开窗口复测。混合 DPI 桌面还需让选区和工具栏分别跨屏，确认布局与颜色都刷新。软件测试只验证转换结果，不能衡量面板的实际色差。
