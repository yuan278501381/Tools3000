# Everything 索引复用（零重复索引）

> 目标：本机已经运行 Everything 时，Tools3000 **不再建立自研的 NTFS MFT/USN 索引**，
> 文件名检索、全盘浏览视口、全文检索候选集全部改为查询 Everything，避免两套索引
> 重复占用内存、磁盘与 USN 日志读取。

## 1. 何时生效

搜索服务启动时按顺序探测，全部满足才进入 Everything 模式：

1. 环境变量 `TOOLS3000_DISABLE_EVERYTHING` 未设置（或为 `0`）——设置即强制回到自研索引；
2. 本机存在 Everything 服务或 `Everything.exe` 进程；
3. Everything 的 IPC 窗口（类名 `EVERYTHING_TASKBAR_NOTIFICATION`，且**归属进程映像必须是
   `Everything.exe`**，因此 Tools3000 自己的 Everything 兼容桥窗口绝不会被误认）可达；
4. Everything 报告数据库已加载（`WM_USER 401`）。

探测失败则完全走原有 MFT/USN 流程，行为零变化。运行期若连续 3 次查询失败，
后端会被停用并让服务退出；下次启动重新探测，Everything 仍不可用就回到自研索引。

### 启动形态：Everything 可用时优先便携进程

主程序在 `ensureSearchServiceRunning()`（用户唤起搜索窗口的 warmup 或首次搜索时）
先探测一次 Everything IPC（`src/search/EverythingIpcProbe`）：可用就跳过 `StartServiceW`，
直接拉起便携进程——便携进程与 Everything 同处用户会话，可以**直连 IPC**；Everything 模式下
服务也不需要 SYSTEM 权限（不再读 MFT/USN）。

没有中继进程：Everything 的 IPC 窗口只存在于**用户会话**的 GUI 进程里，会话 0 的 SCM
服务探测不到它。所以 SCM 服务若正在运行，主程序会**尽力把它停掉**再拉便携进程；
停不掉（标准用户通常没有 `SERVICE_STOP` 权限）就保持原策略等待它的端点，那种情况下
SCM 服务会继续维护自研索引（Everything 复用不生效）。
判定是纯函数 `shouldPreferPortableForEverything()`（`src/search/ServiceStartupPolicy.h`），
有单测覆盖。

## 2. 代码结构

| 文件 | 职责 |
|---|---|
| `src/common/search_protocol/EverythingIpcProtocol.h` | IPC 协议常量与二进制结构（QUERY2 / LIST2），服务与主程序共用 |
| `src/service/everything/EverythingIpcClient.{h,cpp}` | 服务侧 IPC 客户端：窗口归属校验、查询发送、LIST2 解析、状态探测 |
| `src/service/everything/EverythingQueryTranslator.{h,cpp}` | `SearchExpression` → Everything 搜索串（纯函数，有单测） |
| `src/service/everything/EverythingSearchBackend.{h,cpp}` | 探测/代次、文件名检索、全文候选、视口会话 |
| `src/service/everything/EverythingServiceActions.{h,cpp}` | 服务门面：动作接管、启动探测、检索入口、内容候选过滤 |
| `src/search/EverythingIpcProbe.{h,cpp}` | 主程序侧 Everything 可用性探测与启动形态决策（搜索域内实现，不依赖服务域头文件） |

`src/service/main.cpp` 只保留极少量接线（启动探测、动作拦截、检索/候选入口、内容扫描前过滤），
其余差异全部收敛在服务门面内；`src/search/SearchPlugin.cpp` 只在尝试 SCM 之前多一次决策调用。

## 3. 语义保证：Everything 粗筛 + 本地精确复核

Everything 只负责**生成候选**，每个候选都会重建 `FileRecord`（含拼音视图）并跑
`SearchExpression::matches()` + `calculateRank()`，因此大小写、拼音、正则方言、
排除规则与排序语义与自研索引保持一致。

翻译器基于 Everything 1.4.1 真机实测：

| Tools3000 子句 | Everything 1.4 | 处理 |
|---|---|---|
| 普通词 / 通配符 | 普通词（`*` `?`） | 直接翻译 |
| `!词` | `!词` | 直接翻译（与其它组 AND） |
| `ext:` `wfn:` `ww:` `startwith:` `endwith:` `regex:` `parent:` `empty:` `size:` `dm:` `len:` `depth:` `file:` `folder:` `case:` | 同名函数 | 直接翻译 |
| 全路径匹配 / 斜杠词 | 普通词 + `MATCHPATH` 标志（`path:` 只匹配目录部分，会漏文件名） | 翻译 + 本地复核 |
| `dc:`（创建日期） | **不支持**（实测返回空负载） | 丢弃 + 本地复核 |
| `attrib:`（隐藏/系统）、拼音 | **不支持** | 丢弃 + 本地复核 / 扫描前 stat |
| 含 `\| < > & ( ) ! " :` 的词 | 加引号也会被当语法解析 | 丢弃 + 本地复核 |
| 组内 OR（`a \| b`） | Everything 1.4 无 OR | 整组丢弃 + 本地复核 |

## 4. 性能事实与由此产生的取舍

Everything 1.4.1 实测（单次 IPC，5000 条）：

| 请求字段 | 耗时 |
|---|---|
| `fullPath` / `+size` / `+dateModified` | 31 ~ 47 ms |
| `+dateCreated` / `+dateAccessed` / `+attributes` | 约 850 ~ 1000 ms（逐条查盘） |

因此：

- 查询阶段**只请求** `fullPath + size + dateModified`；创建/访问时间与属性在候选阶段按需
  本地 stat，最终行统一水合（与原生“按页水合”一致）；
- 候选窗口是**时间预算**而不是固定条数：文件名检索 350 ms、本地排序视口 1.5 s、
  全文候选 2.5 s / 15 万条上限，超时返回已收集的窗口（宽泛查询可能只覆盖部分结果）；
- 视口排序：名称/路径/大小/扩展名/修改时间用 Everything 服务端排序 + offset 分页
  （空查询仍可浏览全盘全部条目）；**相关度、创建时间、访问时间、类型、属性、运行次数**
  改为预取窗口后本地排序；
- 变更感知：没有 USN 监听，改用“条目总数轮询”（每 2 秒至多一次 IPC）推进代次，
  总数变化即代表有新建/删除；仅改名/修改内容不会触发前端重跑。

## 5. 已知限制

- **拼音检索退化**：Everything 不理解拼音，纯拼音词只能命中名称里含该拉丁串的文件；
  候选窗口内仍按拼音精确复核。需要完整拼音体验可设置 `TOOLS3000_DISABLE_EVERYTHING=1`。
- **隐藏/系统/云占位过滤**改在打开文件前 stat，全文扫描每个文件多一次属性查询。
- **必须同会话**：只有便携进程能用 Everything。SCM 服务（会话 0）探测不到窗口会用自研索引；
  主程序会尽力停掉运行中的 SCM 服务，停不掉（无 `SERVICE_STOP` 权限）时 Everything 复用不生效。
- 便携进程是普通用户权限：Everything 中途消失后回到自研索引只能走目录遍历而非 MFT。
- Everything 以管理员身份运行而便携进程是普通用户时，可能被 UIPI 阻断（未实机验证）。

## 6. 验证

- 翻译器与启动策略单测：`tests/unit/test_everything_translator.inc`（纯函数，CI 可跑）。
- 真机验证（Everything 1.4.1，百万级条目）：探测、文件名检索（普通词/`wfn:`/`ext:`/
  引号短语/否定/通配符/`size:`/`dc:` 丢弃后复核/盘符限定/排除规则）、视口三种模式、
  15 万条全文候选（约 1.6 s）、代次轮询全部通过，0 次查询失败。
- 整包构建（CMake Release + Rust 轨道）与仓库静态门禁通过，`Tools3000Tests_Search` 全绿；
  端到端验证：唤起搜索 → 探测到 Everything → 拉起便携服务 → 直连 IPC，
  服务常驻约 13–24 MB，数据目录不产生任何自研索引/快照文件。
