//! `t3k-ipc` — Tools3000 统一全双工通信平面。
//!
//! 集成模块：
//! - `framing`：4 字节小端 `u32` 分帧公共编解码（1MB / 32MB / 36MB / 64MB 四档防越界上限）；
//! - `envelope`：`HostEnvelope` 全双工信封与前台激活权移交策略；
//! - `bridge`：接轨 `t3k-extension-sdk` 的生产级同步/异步 RPC 总线（1MB/36MB 限流、TraceID 透传、事件广播）；
//! - `pipe_server`：基于 `t3k-isolation` 的 SessionID + UserSID + Fail-Closed Medium-IL SDDL 双单向 Named Pipe 全双工服务端；
//! - `search_client`：`KernelAuth -> UserSid -> Token` 优先链与严格 `DEMAND_START` 硬守卫；
//! - `windowkit_ctrl`：默认全关 0 进程、Job Object `KILL_ON_JOB_CLOSE` 与 30s/>2 次崩溃熔断器；
//! - `autostart`：防开发构建目录 (`CMakeCache.txt` / `build-*` / `target`) 覆写正式版自启策略。

pub mod autostart;
pub mod bridge;
pub mod constants;
pub mod duplex_host;
pub mod envelope;
pub mod framing;
pub mod pipe_server;
pub mod search_client;
pub mod shm_ring;
pub mod windowkit_ctrl;

pub use autostart::{AutoStartPolicy, AutoStartTargetDecision};
pub use bridge::{
    AsyncResponder, EventPusher, MessageBridge, resolve_bridge_payload_limit,
    resolve_raw_message_size_limit,
};
pub use duplex_host::{
    CliControlPipeNames, CliControlPipeServer, CliRequestHandler, ControlTransport,
    DuplexPipeHostSession, InboundHostCallback, InboundHostRpcInterceptor, ManualResetEvent,
    OutboundPriority, Win32CliPipeTransport,
};
pub use envelope::{
    HostEnvelope, HostPipeArgs, handoff_foreground_if_own_process_active, parse_host_pipe_args,
    should_handoff_foreground_for_rpc,
};
pub use framing::{
    FrameLimit, FramingError, decode_frame_header, encode_frame, encode_frame_header,
    fits_in_frame, read_exact_handle, read_frame, read_frame_handle, read_utf8_frame,
    write_exact_handle, write_frame, write_frame_handle, write_utf8_frame,
};
pub use pipe_server::{DuplexPipeClient, DuplexPipeNames, DuplexPipeServer};
pub use search_client::{
    DialogPriorityEntry, SearchEndpointCandidate, SearchEndpointKind, SearchFileItem,
    SearchPipeClient, SearchPipeStatus, SearchPipeTransport, SearchQueryResponse,
    Win32SearchPipeTransport, build_effective_query, build_endpoint_discovery_chain,
    is_safe_sid_characters, is_valid_pipe_token, make_kernel_service_sddl, make_token_pipe_name,
    make_user_search_pipe_sddl, make_user_sid_pipe_name, should_allow_auto_start,
};
pub use shm_ring::{
    CacheLineAtomicU32, DEFAULT_GESTURE_TRAIL_CAPACITY, DEFAULT_INPUT_STREAM_CAPACITY,
    FRAME_PIXEL_FORMAT_BGRA8, FRAME_SHM_MAGIC, FRAME_SHM_VERSION, FrameShmHeader,
    GESTURE_TRAIL_RING_MAGIC, GESTURE_TRAIL_RING_VERSION, GestureTrailRingView,
    GestureTrailShmSlot, INPUT_STREAM_RING_MAGIC, INPUT_STREAM_RING_VERSION, IPC_COHERENCE_MAGIC,
    IPC_COHERENCE_VERSION, InputStreamEventKind, InputStreamRingHeader, InputStreamRingView,
    InputStreamSlot, NamedWakeEvent, SharedInputCoherenceBlock, SharedMemoryMapping,
    frame_shm_name, gesture_trail_shm_name, gesture_trail_shm_total_bytes,
    gesture_trail_wake_event_name, input_stream_shm_name, input_stream_shm_total_bytes,
    pin_shm_name,
};
pub use windowkit_ctrl::{
    CrashCircuitBreaker, CrashRecoveryDecision, JobObjectGuard, WindowKitController,
    WindowKitDesiredAction, WindowKitFeatures, has_any_active_feature, resolve_action_code,
};
