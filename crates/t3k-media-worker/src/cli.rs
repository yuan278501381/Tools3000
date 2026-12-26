//! `Tools3000_MediaWorker.exe` 命令行参数解析器与 5 大隔离工作模式路由定义。

use std::path::PathBuf;

/// 方案 A+ 域 4 独立高危隔离进程支持的 5 大工作模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkerMode {
    /// `--worker=record-encode`: 录屏音视频硬编/软编短命隔离进程 (`T3RE v1` + SHM)。
    RecordEncode,
    /// `--worker=studio-export`: 演播室多格式导出隔离进程 (`--job` + 实时进度管道 + 毫秒取消事件)。
    StudioExport,
    /// `--worker=media-probe`: QuickLook 媒体元数据与缩略图短命探测进程。
    MediaProbe,
    /// `--worker=ocr`: 预留给后续 `t3k-ocr` 的高危推理隔离扩展槽。
    Ocr,
    /// `--worker=inpaint`: 预留给后续 `t3k-capture-markup` 的图像修复/消除隔离扩展槽。
    Inpaint,
}

impl WorkerMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "record-encode" => Some(Self::RecordEncode),
            "studio-export" => Some(Self::StudioExport),
            "media-probe" => Some(Self::MediaProbe),
            "ocr" => Some(Self::Ocr),
            "inpaint" => Some(Self::Inpaint),
            _ => None,
        }
    }

    pub const fn as_cli_value(self) -> &'static str {
        match self {
            Self::RecordEncode => "record-encode",
            Self::StudioExport => "studio-export",
            Self::MediaProbe => "media-probe",
            Self::Ocr => "ocr",
            Self::Inpaint => "inpaint",
        }
    }
}

/// 标准化 Worker 启动参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerCliArgs {
    pub mode: WorkerMode,
    pub pipe_name: Option<String>,
    pub parent_pid: Option<u32>,
    pub job_file: Option<PathBuf>,
    pub cancel_event_name: Option<String>,
    pub idle_seconds: Option<u32>,
    pub trace_id: Option<String>,
}

/// CLI 解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliParseError {
    MissingWorkerMode,
    UnknownWorkerMode(String),
    InvalidParentPid(String),
    InvalidIdleSeconds(String),
    MissingOptionValue(String),
}

impl std::fmt::Display for CliParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingWorkerMode => write!(f, "missing required --worker=<mode> argument"),
            Self::UnknownWorkerMode(m) => write!(f, "unknown worker mode: {m}"),
            Self::InvalidParentPid(v) => write!(f, "invalid --parent-pid value: {v}"),
            Self::InvalidIdleSeconds(v) => write!(f, "invalid --idle-sec value: {v}"),
            Self::MissingOptionValue(flag) => write!(f, "missing value for option: {flag}"),
        }
    }
}

impl std::error::Error for CliParseError {}

impl WorkerCliArgs {
    /// 解析进程命令行参数（跳过 `argv[0]` 程序名；同时支持 `--key=val` 与 `--key val` 两种形式）。
    pub fn parse_from_iter<I, S>(iter: I) -> Result<Self, CliParseError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let raw_args: Vec<String> = iter.into_iter().map(|s| s.as_ref().to_string()).collect();
        let mut mode: Option<WorkerMode> = None;
        let mut pipe_name: Option<String> = None;
        let mut parent_pid: Option<u32> = None;
        let mut job_file: Option<PathBuf> = None;
        let mut cancel_event_name: Option<String> = None;
        let mut idle_seconds: Option<u32> = None;
        let mut trace_id: Option<String> = None;

        let mut i = 0usize;
        while i < raw_args.len() {
            let arg = raw_args[i].as_str();
            let (flag, inline_val) = match arg.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (arg, None),
            };

            let take_value = |idx: &mut usize, flag_name: &str| -> Result<String, CliParseError> {
                if let Some(v) = inline_val {
                    return Ok(v.to_string());
                }
                if *idx + 1 < raw_args.len() {
                    *idx += 1;
                    return Ok(raw_args[*idx].clone());
                }
                Err(CliParseError::MissingOptionValue(flag_name.to_string()))
            };

            match flag {
                "--worker" => {
                    let val = take_value(&mut i, "--worker")?;
                    mode = Some(
                        WorkerMode::parse(&val).ok_or(CliParseError::UnknownWorkerMode(val))?,
                    );
                }
                "--pipe" => {
                    let val = take_value(&mut i, "--pipe")?;
                    if !val.trim().is_empty() {
                        pipe_name = Some(val);
                    }
                }
                "--parent-pid" => {
                    let val = take_value(&mut i, "--parent-pid")?;
                    let parsed = val
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| CliParseError::InvalidParentPid(val))?;
                    parent_pid = Some(parsed);
                }
                "--job" => {
                    let val = take_value(&mut i, "--job")?;
                    if !val.trim().is_empty() {
                        job_file = Some(PathBuf::from(val));
                    }
                }
                "--cancel-event" => {
                    let val = take_value(&mut i, "--cancel-event")?;
                    if !val.trim().is_empty() {
                        cancel_event_name = Some(val);
                    }
                }
                "--idle-sec" => {
                    let val = take_value(&mut i, "--idle-sec")?;
                    let parsed = val
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| CliParseError::InvalidIdleSeconds(val))?;
                    idle_seconds = Some(parsed);
                }
                "--trace-id" => {
                    let val = take_value(&mut i, "--trace-id")?;
                    if !val.trim().is_empty() {
                        trace_id = Some(val);
                    }
                }
                _ => {}
            }
            i += 1;
        }

        let Some(mode) = mode else {
            return Err(CliParseError::MissingWorkerMode);
        };

        Ok(Self {
            mode,
            pipe_name,
            parent_pid,
            job_file,
            cancel_event_name,
            idle_seconds,
            trace_id,
        })
    }

    /// 序列化为可传递给 `CreateProcessW` / `Command::args` 的标准 `--flag=value` 参数列表。
    pub fn to_argv(&self) -> Vec<String> {
        let mut out = vec![format!("--worker={}", self.mode.as_cli_value())];
        if let Some(p) = &self.pipe_name {
            out.push(format!("--pipe={p}"));
        }
        if let Some(pid) = self.parent_pid {
            out.push(format!("--parent-pid={pid}"));
        }
        if let Some(job) = &self.job_file {
            out.push(format!("--job={}", job.display()));
        }
        if let Some(ev) = &self.cancel_event_name {
            out.push(format!("--cancel-event={ev}"));
        }
        if let Some(sec) = self.idle_seconds {
            out.push(format!("--idle-sec={sec}"));
        }
        if let Some(tid) = &self.trace_id {
            out.push(format!("--trace-id={tid}"));
        }
        out
    }
}
