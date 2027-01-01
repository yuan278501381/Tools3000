# Tools3000 Module & Extension Contract (Pure Rust 2024)

> **Historical Note**: Prior to the pure-Rust migration, Tools3000 loaded C++ dynamic plugins as `plugins/Plugin_*.dll` alongside `*.plugin.json` sidecar manifests. Those C++ dynamic plugin binaries and `.plugin.json.in` templates have been retired.

Today, all built-in Tools3000 capability domains are implemented as workspace crates under `crates/t3k-*` implementing the `t3k-extension-sdk` module contract (`FeatureModule` trait + typed RPC registration + `crates/t3k-app/src/rpc_domains/`).

## Built-in Workspace Module Rules

1. **Zero Reverse Dependencies**: Foundation crates (`t3k-isolation`, `t3k-extension-sdk`, `t3k-logging`, `t3k-system`, `t3k-color`, `t3k-i18n`, `t3k-config`, `t3k-protocol`) must never depend on domain or host crates.
2. **Client-Thin Split for Visual Crates**: Visual domains (`t3k-overlays`, `t3k-capture-{grab,markup,pin,scroll,record}`) expose a graphics-free `client` feature for `t3k-app` so `Tools3000.exe` stays free of `t3k-graphics`, D2D/D3D11, and heavy rendering dependencies (`default = ["full"]` remains enabled for `t3k-overlay-host` and `t3k-media-worker`).
3. **Deterministic Lifecycle & Shutdown**: Modules must join background workers, unregister hotkeys/hooks, and release IPC/SHM handles cleanly on disable/shutdown, keeping disabled modules at zero background hooks and zero active worker RAM.
4. **16-Language & Settings Contract Compliance**: Every built-in module registered in `crates/t3k-app/src/rpc_domains/system_ops.rs` must provide matching `plugins.items.<id>.{name,description}` entries across all 16 files in `i18n/locales/` and pass `node scripts/gates/run-static-gates.mjs`.
