# Tools3000 测试资产与 CAT-TIA 索引

本目录存放 Tools3000 的仓库级测试调度验证套件、性能/内存基准注册表及受控测试样本：

- `tests/cat-tia/`：CAT-TIA 内容寻址增量测试引擎与资源卫生静态门禁单元测试（`engine.test.mjs`、`resource-hygiene.test.mjs`），通过 `node --test tests/cat-tia/*.test.mjs` 执行。
- `tests/benchmark/`：L2 声明式性能/内存基准注册表（`scenarios_registry.json`）、OCR Web 语料清单与采样脚本；竞品功能调研归档已统一收敛至 `docs/research/feature_matrix/`。
- `tests/fixtures/`：受控存量 OCR 识别样本（`tests/fixtures/ocr/`，受 `scripts/gates/check-asset-boundaries.mjs` 体积与文件数棘轮守护）与滚动长截图 HTML 夹具（`scroll-pan.html`）。

> 版权声明：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License
