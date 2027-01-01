// ─────────────────────────────────────────────────────────────────────────────
// panorama.rs — 独立看图器世界级 360° 全景引擎（等距柱状球面投影 + 硬件 D3D11 Shader）
//
// 核心架构特性：
//   1. 零新增第三方依赖、零包体膨胀：动态加载系统内置 d3dcompiler_47.dll，仅在进入
//      360° 全景模式时懒编译 HLSL SM 4.0 全屏三角形着色器，常规 2D 看图 0ms 启动损耗；
//   2. 零额外 CPU 内存与零重复解码：直接对已上传的 GPU 主纹理执行 GPU-to-GPU
//      CopySubresourceRegion + GenerateMips（8x 各向异性滤波），退出全景即释放 Mip 副本；
//   3. 100% 无缝 360° 经度接缝消除：Pixel Shader 使用双相位 u / frac(u+0.5) 最小导数
//      SampleGrad，彻底消灭 u=0/1 接缝处 1px 模糊/黑线伪影；
//   4. 帧率无关指数物理惯性相机：拖拽灵敏度与当前 FOV 精确联动（1:1 跟随指尖），
//      松手丝滑惯性滑行，滚轮平滑缩放 FOV（20°~122°），支持一键平滑回正水平中心。
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::{c_void, CString};
use std::io::Read;
use std::path::{Path, PathBuf};

use windows::core::{HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER,
    D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_ANISOTROPIC,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_TEX2D_SRV, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

// ── 常量定义（单一事实源） ───────────────────────────────────────────────────

pub const PANO_DEFAULT_FOV_DEG: f32 = 75.0;
pub const PANO_MIN_FOV_DEG: f32 = 20.0;
pub const PANO_MAX_FOV_DEG: f32 = 122.0;
pub const PANO_MAX_PITCH_DEG: f32 = 85.0;
const PANO_FOV_DAMPING: f32 = 10.5;
const PANO_RESET_DAMPING: f32 = 9.5;
const PANO_INERTIA_DAMPING: f32 = 6.2;
const PANO_WHEEL_STEP_FACTOR: f32 = 0.87;
const PANO_BUTTON_FOV_STEP: f32 = 1.6;
const PANO_XMP_SCAN_MAX_BYTES: usize = 128 * 1024;

// ── 全景元数据与几何探测 ─────────────────────────────────────────────────────

/// 图像 360° 全景识别结果
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PanoramaKind {
    #[default]
    None,
    /// 通过文件头 XMP GPano 元数据权威识别的 360° 等距柱状全景图
    EquirectangularXmp,
    /// 通过标准 2:1 宽高比（且分辨率 >= 1024x512）启发式识别的 360° 全景图 / HDRI 天空盒
    EquirectangularAspect,
}

impl PanoramaKind {
    #[inline]
    pub const fn is_panorama(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// 快速无分配检测字节切片是否包含 XMP GPano 360° 等距柱状全景标记
pub fn has_xmp_gpano_equirectangular_marker(bytes: &[u8]) -> bool {
    if bytes.len() < 24 {
        return false;
    }
    let contains_ascii_ci = |haystack: &[u8], needle: &[u8]| -> bool {
        if needle.is_empty() || haystack.len() < needle.len() {
            return false;
        }
        haystack
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
    };

    if contains_ascii_ci(bytes, b"gpano:projectiontype")
        && contains_ascii_ci(bytes, b"equirectangular")
    {
        return true;
    }
    if contains_ascii_ci(bytes, b"gpano:usepanoramaviewer")
        && (contains_ascii_ci(bytes, b"usepanoramaviewer=\"true\"")
            || contains_ascii_ci(bytes, b"usepanoramaviewer='true'")
            || contains_ascii_ci(bytes, b"usepanoramaviewer>true<")
            || contains_ascii_ci(bytes, b"usepanoramaviewer=\"1\"")
            || contains_ascii_ci(bytes, b"usepanoramaviewer>1<"))
    {
        return true;
    }
    false
}

/// 综合文件头 XMP GPano 元数据与标准 2:1 等距柱状宽高比识别 360° 全景图
pub fn detect_panorama_from_file(path: &Path, width: u32, height: u32) -> PanoramaKind {
    if width == 0 || height == 0 {
        return PanoramaKind::None;
    }

    // 1. 优先嗅探前 128KB 字节中的 XMP GPano 权威标记（JPEG APP1 / PNG iTXt / WebP XMP / TIFF）
    if let Ok(mut file) = std::fs::File::open(path) {
        let mut buf = vec![0u8; PANO_XMP_SCAN_MAX_BYTES];
        let mut total = 0usize;
        while total < buf.len() {
            match file.read(&mut buf[total..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => total += n,
            }
        }
        if total > 0 && has_xmp_gpano_equirectangular_marker(&buf[..total]) {
            return PanoramaKind::EquirectangularXmp;
        }
    }

    // 2. 标准 2:1 等距柱状宽高比启发式（覆盖未写 XMP 的全景图与 3D HDRI/天空盒）
    if width >= 1024 && height >= 512 {
        let ratio = width as f32 / height as f32;
        if (ratio - 2.0).abs() <= 0.04 {
            return PanoramaKind::EquirectangularAspect;
        }
    }

    PanoramaKind::None
}

// ── 帧率无关指数阻尼 360° 球面相机 ──────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct PanoramaCamera {
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    pub fov_deg: f32,
    pub target_fov_deg: f32,
    vel_yaw_dps: f32,
    vel_pitch_dps: f32,
    dragging: bool,
    resetting: bool,
    reset_target_yaw: f32,
}

impl Default for PanoramaCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl PanoramaCamera {
    pub fn new() -> Self {
        Self {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            fov_deg: PANO_DEFAULT_FOV_DEG,
            target_fov_deg: PANO_DEFAULT_FOV_DEG,
            vel_yaw_dps: 0.0,
            vel_pitch_dps: 0.0,
            dragging: false,
            resetting: false,
            reset_target_yaw: 0.0,
        }
    }

    pub fn reset_immediate(&mut self) {
        self.yaw_deg = 0.0;
        self.pitch_deg = 0.0;
        self.fov_deg = PANO_DEFAULT_FOV_DEG;
        self.target_fov_deg = PANO_DEFAULT_FOV_DEG;
        self.vel_yaw_dps = 0.0;
        self.vel_pitch_dps = 0.0;
        self.dragging = false;
        self.resetting = false;
        self.reset_target_yaw = 0.0;
    }

    /// 平滑动画回正到水平正面初始视角（沿最短水平弧旋转，绝不绕远路转整圈）
    pub fn animate_reset(&mut self) {
        self.dragging = false;
        self.vel_yaw_dps = 0.0;
        self.vel_pitch_dps = 0.0;
        self.yaw_deg = wrap_signed_180(self.yaw_deg);
        self.reset_target_yaw = 0.0;
        self.target_fov_deg = PANO_DEFAULT_FOV_DEG;
        self.resetting = true;
    }

    pub fn begin_drag(&mut self) {
        self.dragging = true;
        self.resetting = false;
        self.vel_yaw_dps = 0.0;
        self.vel_pitch_dps = 0.0;
    }

    /// 自然抓拖旋转：灵敏度自动耦合当前 FOV，拉近细看时像素级精准跟手
    pub fn drag_by(&mut self, dx_dip: f32, dy_dip: f32, dt_sec: f32, view_h_dip: f32) {
        let safe_h = view_h_dip.max(240.0);
        let deg_per_dip = self.fov_deg / safe_h;
        // 自然抓取语义：向右拖鼠标将左侧景物拉向视野中央（相机左转），向下拖将上方景物拉下来（相机抬头）
        let d_yaw = -dx_dip * deg_per_dip;
        let d_pitch = dy_dip * deg_per_dip;

        self.yaw_deg = wrap_signed_180(self.yaw_deg + d_yaw);
        self.pitch_deg = (self.pitch_deg + d_pitch).clamp(-PANO_MAX_PITCH_DEG, PANO_MAX_PITCH_DEG);
        self.resetting = false;

        let safe_dt = dt_sec.clamp(0.004, 0.06);
        let inst_yaw = (d_yaw / safe_dt).clamp(-540.0, 540.0);
        let inst_pitch = (d_pitch / safe_dt).clamp(-360.0, 360.0);
        self.vel_yaw_dps = self.vel_yaw_dps * 0.45 + inst_yaw * 0.55;
        self.vel_pitch_dps = self.vel_pitch_dps * 0.45 + inst_pitch * 0.55;
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
        if self.vel_yaw_dps.hypot(self.vel_pitch_dps) < 12.0 {
            self.vel_yaw_dps = 0.0;
            self.vel_pitch_dps = 0.0;
        }
    }

    /// 鼠标滚轮平滑调节视场角 FOV（向上滚动拉近细看，向下滚动拉远广角）
    pub fn zoom_by_wheel(&mut self, wheel_delta: f32) {
        if !wheel_delta.is_finite() || wheel_delta.abs() < 1e-4 {
            return;
        }
        let next = self.target_fov_deg * PANO_WHEEL_STEP_FACTOR.powf(wheel_delta);
        self.target_fov_deg = next.clamp(PANO_MIN_FOV_DEG, PANO_MAX_FOV_DEG);
    }

    /// 工具栏 +/- 按钮与键盘步进缩放 FOV
    pub fn step_fov(&mut self, zoom_in: bool) {
        self.zoom_by_wheel(if zoom_in {
            PANO_BUTTON_FOV_STEP
        } else {
            -PANO_BUTTON_FOV_STEP
        });
    }

    /// 键盘精细调整观察角度（Shift + 方向键等）
    pub fn nudge_angles(&mut self, d_yaw_deg: f32, d_pitch_deg: f32) {
        self.resetting = false;
        self.vel_yaw_dps = 0.0;
        self.vel_pitch_dps = 0.0;
        self.yaw_deg = wrap_signed_180(self.yaw_deg + d_yaw_deg);
        self.pitch_deg =
            (self.pitch_deg + d_pitch_deg).clamp(-PANO_MAX_PITCH_DEG, PANO_MAX_PITCH_DEG);
    }

    /// 帧率无关指数物理推进，返回是否仍需下一帧继续动画
    pub fn tick(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0005, 0.05);
        let mut active = false;

        // 1. FOV 平滑指数阻尼收敛
        let fov_diff = self.target_fov_deg - self.fov_deg;
        if fov_diff.abs() > 0.03 {
            let k = 1.0 - (-PANO_FOV_DAMPING * dt).exp();
            self.fov_deg += fov_diff * k;
            active = true;
        } else {
            self.fov_deg = self.target_fov_deg;
        }

        // 2. 一键平滑回正动画 vs 松手惯性滑行
        if self.resetting {
            let k = 1.0 - (-PANO_RESET_DAMPING * dt).exp();
            let dy = self.reset_target_yaw - self.yaw_deg;
            let dp = -self.pitch_deg;
            if dy.abs() > 0.08 || dp.abs() > 0.08 {
                self.yaw_deg += dy * k;
                self.pitch_deg += dp * k;
                active = true;
            } else {
                self.yaw_deg = 0.0;
                self.pitch_deg = 0.0;
                self.resetting = false;
            }
        } else if !self.dragging {
            let speed = self.vel_yaw_dps.hypot(self.vel_pitch_dps);
            if speed > 1.2 {
                self.yaw_deg = wrap_signed_180(self.yaw_deg + self.vel_yaw_dps * dt);
                let next_pitch = self.pitch_deg + self.vel_pitch_dps * dt;
                if next_pitch.abs() >= PANO_MAX_PITCH_DEG {
                    self.pitch_deg = next_pitch.clamp(-PANO_MAX_PITCH_DEG, PANO_MAX_PITCH_DEG);
                    self.vel_pitch_dps = 0.0;
                } else {
                    self.pitch_deg = next_pitch;
                }
                let decay = (-PANO_INERTIA_DAMPING * dt).exp();
                self.vel_yaw_dps *= decay;
                self.vel_pitch_dps *= decay;
                active = true;
            } else {
                self.vel_yaw_dps = 0.0;
                self.vel_pitch_dps = 0.0;
            }
        }

        active
    }

    #[cfg(test)]
    pub fn is_animating(&self) -> bool {
        self.resetting
            || (!self.dragging && self.vel_yaw_dps.hypot(self.vel_pitch_dps) > 1.2)
            || (self.target_fov_deg - self.fov_deg).abs() > 0.03
    }

    /// 规范化航向角 [0°, 360°) 供罗盘 HUD 展示
    pub fn heading_deg(&self) -> f32 {
        let mut h = self.yaw_deg % 360.0;
        if h < 0.0 {
            h += 360.0;
        }
        h
    }
}

#[inline]
fn wrap_signed_180(deg: f32) -> f32 {
    let mut a = (deg + 180.0) % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    a - 180.0
}

/// 纯数学针孔透视 -> 等距柱状球面 UV 投影（与 HLSL Pixel Shader 1:1 同源，供单测与校验共享）
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn project_screen_to_equirect_uv(
    ndc_x: f32,
    ndc_y: f32,
    aspect: f32,
    yaw_deg: f32,
    pitch_deg: f32,
    fov_deg: f32,
    rot_deg: f32,
    flip_x: f32,
    flip_y: f32,
) -> (f32, f32) {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.to_radians();
    let tan_half_fov = (fov_deg.clamp(PANO_MIN_FOV_DEG, PANO_MAX_FOV_DEG) * 0.5)
        .to_radians()
        .tan();

    // 构造与 HLSL 100% 一致的左手相机基底（+Z 正前方, +X 右方, +Y 上方）
    let cy = yaw.cos();
    let sy = yaw.sin();
    let cp = pitch.cos();
    let sp = pitch.sin();

    let fwd = [sy * cp, sp, cy * cp];
    let right = [cy, 0.0, -sy];
    let up = [-sy * sp, cp, -cy * sp];

    let sx = ndc_x * aspect * tan_half_fov;
    let sy_cam = ndc_y * tan_half_fov;

    let rx = fwd[0] + sx * right[0] + sy_cam * up[0];
    let ry = fwd[1] + sx * right[1] + sy_cam * up[1];
    let rz = fwd[2] + sx * right[2] + sy_cam * up[2];
    let len = (rx * rx + ry * ry + rz * rz).sqrt().max(1e-6);
    let dx = rx / len;
    let dy = (ry / len).clamp(-1.0, 1.0);
    let dz = rz / len;

    let lon = dx.atan2(dz); // [-PI, PI]
    let lat = dy.asin(); // [-PI/2, PI/2]

    let mut u = 0.5 + lon / std::f32::consts::TAU;
    let mut v = 0.5 - lat / std::f32::consts::PI;

    // 兼容旋转 / 水平翻转 / 垂直翻转
    if flip_x < 0.0 {
        u = 1.0 - u;
    }
    if flip_y < 0.0 {
        v = 1.0 - v;
    }
    let rot_norm = ((rot_deg % 360.0) + 360.0) % 360.0;
    if (rot_norm - 90.0).abs() < 1.0 {
        let nu = v;
        let nv = 1.0 - u;
        u = nu;
        v = nv;
    } else if (rot_norm - 180.0).abs() < 1.0 {
        u = 1.0 - u;
        v = 1.0 - v;
    } else if (rot_norm - 270.0).abs() < 1.0 {
        let nu = 1.0 - v;
        let nv = u;
        u = nu;
        v = nv;
    }

    (u.rem_euclid(1.0), v.clamp(0.0, 1.0))
}

// ── HLSL SM 4.0 无缝 360° 球面投影着色器（零外部文件，动态编译 < 2ms） ──────

const PANO_HLSL_SOURCE: &str = r#"
cbuffer PanoConstants : register(b0) {
    float4 gCam;      // x=yaw_rad, y=pitch_rad, z=tan_half_fov, w=aspect
    float4 gXform;    // x=rot_quarter (0/1/2/3), y=flip_x (+1/-1), z=flip_y (+1/-1), w=opacity
    float4 gBackdrop; // premultiplied rgba backdrop
};

Texture2D gPanoTex : register(t0);
SamplerState gSampler : register(s0);

struct VSOut {
    float4 pos : SV_POSITION;
    float2 ndc : TEXCOORD0;
};

// 全屏大三角形（零顶点缓冲，0 对角接缝）
VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.ndc = float2(o.pos.x, o.pos.y);
    return o;
}

float4 PSMain(VSOut i) : SV_TARGET {
    const float PI = 3.14159265359;
    const float TAU = 6.28318530718;

    float yaw = gCam.x;
    float pitch = gCam.y;
    float tanHalfFov = gCam.z;
    float aspect = gCam.w;

    float cy = cos(yaw);
    float sy = sin(yaw);
    float cp = cos(pitch);
    float sp = sin(pitch);

    float3 fwd   = float3(sy * cp, sp, cy * cp);
    float3 right = float3(cy, 0.0, -sy);
    float3 up    = float3(-sy * sp, cp, -cy * sp);

    float3 dir = normalize(fwd + (i.ndc.x * aspect * tanHalfFov) * right + (i.ndc.y * tanHalfFov) * up);

    float lon = atan2(dir.x, dir.z);
    float lat = asin(clamp(dir.y, -1.0, 1.0));

    float u = 0.5 + lon / TAU;
    float v = 0.5 - lat / PI;

    // 经度接缝无缝导数修正：通过 u 与 frac(u + 0.5) 双相位取最小梯度，
    // 彻底消除 u=0/1 边界处硬件 Mipmap 导数突变引发的 1px 竖缝伪影
    float u_alt = frac(u + 0.5);
    float du_dx_a = ddx(u);
    float du_dx_b = ddx(u_alt);
    float du_dy_a = ddy(u);
    float du_dy_b = ddy(u_alt);
    float du_dx = (abs(du_dx_a) < abs(du_dx_b)) ? du_dx_a : du_dx_b;
    float du_dy = (abs(du_dy_a) < abs(du_dy_b)) ? du_dy_a : du_dy_b;
    float dv_dx = ddx(v);
    float dv_dy = ddy(v);

    // 应用用户翻转与 90° 步进旋转（同步变换梯度保持各向异性滤波准确）
    if (gXform.y < 0.0) {
        u = 1.0 - u;
        du_dx = -du_dx;
        du_dy = -du_dy;
    }
    if (gXform.z < 0.0) {
        v = 1.0 - v;
        dv_dx = -dv_dx;
        dv_dy = -dv_dy;
    }

    int q = (int)round(gXform.x) & 3;
    float su = u;
    float sv = v;
    float2 gx = float2(du_dx, dv_dx);
    float2 gy = float2(du_dy, dv_dy);
    if (q == 1) {
        su = v;
        sv = 1.0 - u;
        gx = float2(dv_dx, -du_dx);
        gy = float2(dv_dy, -du_dy);
    } else if (q == 2) {
        su = 1.0 - u;
        sv = 1.0 - v;
        gx = float2(-du_dx, -dv_dx);
        gy = float2(-du_dy, -dv_dy);
    } else if (q == 3) {
        su = 1.0 - v;
        sv = u;
        gx = float2(-dv_dx, du_dx);
        gy = float2(-dv_dy, du_dy);
    }

    float4 texel = gPanoTex.SampleGrad(gSampler, float2(su, sv), gx, gy);

    // 图像纹理为预乘 BGRA8，平滑叠合底幕并应用开合淡入淡出透明度（保持 DXGI 预乘 Alpha 契约）
    float3 compRgb = texel.rgb + gBackdrop.rgb * (1.0 - texel.a);
    float compA = saturate(texel.a + gBackdrop.a * (1.0 - texel.a));
    float op = saturate(gXform.w);
    return float4(compRgb * op, compA * op);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct PanoConstantBuffer {
    cam: [f32; 4],
    xform: [f32; 4],
    backdrop: [f32; 4],
}

type D3DCompileFn = unsafe extern "system" fn(
    p_src_data: *const c_void,
    src_data_size: usize,
    p_source_name: PCSTR,
    p_defines: *const c_void,
    p_include: *const c_void,
    p_entry_point: PCSTR,
    p_target: PCSTR,
    flags1: u32,
    flags2: u32,
    pp_code: *mut Option<ID3DBlob>,
    pp_error_msgs: *mut Option<ID3DBlob>,
) -> HRESULT;

fn load_d3d_compile() -> Result<D3DCompileFn, String> {
    let dll_w: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
    unsafe {
        let hmod: HMODULE = LoadLibraryW(PCWSTR(dll_w.as_ptr()))
            .map_err(|e| format!("LoadLibraryW(d3dcompiler_47.dll) failed: {e}"))?;
        let proc = GetProcAddress(hmod, PCSTR(c"D3DCompile".as_ptr().cast::<u8>()))
            .ok_or_else(|| "GetProcAddress(D3DCompile) failed".to_string())?;
        Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, D3DCompileFn>(proc))
    }
}

fn compile_hlsl_bytecode(
    compile_fn: D3DCompileFn,
    entry: &str,
    target: &str,
) -> Result<Vec<u8>, String> {
    let entry_c = CString::new(entry).map_err(|e| e.to_string())?;
    let target_c = CString::new(target).map_err(|e| e.to_string())?;
    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;
    let hr = unsafe {
        compile_fn(
            PANO_HLSL_SOURCE.as_ptr() as *const c_void,
            PANO_HLSL_SOURCE.len(),
            PCSTR::null(),
            std::ptr::null(),
            std::ptr::null(),
            PCSTR(entry_c.as_ptr() as *const u8),
            PCSTR(target_c.as_ptr() as *const u8),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            &mut errs,
        )
    };
    if hr.is_err() {
        let err_msg = errs
            .as_ref()
            .map(|b| unsafe {
                let ptr = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
            })
            .unwrap_or_else(|| format!("{hr:?}"));
        return Err(format!("HLSL compile {entry}/{target} failed: {err_msg}"));
    }
    let blob = code.ok_or_else(|| format!("HLSL blob empty for {entry}"))?;
    let bytes = unsafe {
        let ptr = blob.GetBufferPointer() as *const u8;
        let len = blob.GetBufferSize();
        std::slice::from_raw_parts(ptr, len).to_vec()
    };
    Ok(bytes)
}

// ── 硬件 D3D11 全景渲染器（按需懒初始化、退出即释显存） ─────────────────────

pub struct PanoramaGpuRenderer {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cbuffer: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,

    /// 供 360° 全景各向异性采样使用的 Mipmapped GPU 副本（退出全景立即释放）
    mip_tex: Option<ID3D11Texture2D>,
    mip_srv: Option<ID3D11ShaderResourceView>,
    mip_has_autogen: bool,
    mip_w: u32,
    mip_h: u32,
    synced_key: Option<(PathBuf, usize, u64)>,
}

impl PanoramaGpuRenderer {
    pub fn new(device: &ID3D11Device) -> Result<Self, String> {
        let compile_fn = load_d3d_compile()?;
        let vs_bytes = compile_hlsl_bytecode(compile_fn, "VSMain", "vs_4_0")?;
        let ps_bytes = compile_hlsl_bytecode(compile_fn, "PSMain", "ps_4_0")?;

        unsafe {
            let mut vs_opt = None;
            device
                .CreateVertexShader(&vs_bytes, None, Some(&mut vs_opt))
                .map_err(|e| format!("CreateVertexShader failed: {e}"))?;
            let vs = vs_opt.ok_or_else(|| "CreateVertexShader returned null".to_string())?;

            let mut ps_opt = None;
            device
                .CreatePixelShader(&ps_bytes, None, Some(&mut ps_opt))
                .map_err(|e| format!("CreatePixelShader failed: {e}"))?;
            let ps = ps_opt.ok_or_else(|| "CreatePixelShader returned null".to_string())?;

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<PanoConstantBuffer>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut cb_opt = None;
            device
                .CreateBuffer(&cb_desc, None, Some(&mut cb_opt))
                .map_err(|e| format!("CreateBuffer(PanoConstants) failed: {e}"))?;
            let cbuffer = cb_opt.ok_or_else(|| "CreateBuffer returned null".to_string())?;

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_ANISOTROPIC,
                AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 8,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0, 0.0, 0.0, 0.0],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut samp_opt = None;
            device
                .CreateSamplerState(&samp_desc, Some(&mut samp_opt))
                .map_err(|e| format!("CreateSamplerState failed: {e}"))?;
            let sampler = samp_opt.ok_or_else(|| "CreateSamplerState returned null".to_string())?;

            let rs_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                FrontCounterClockwise: false.into(),
                DepthBias: 0,
                DepthBiasClamp: 0.0,
                SlopeScaledDepthBias: 0.0,
                DepthClipEnable: false.into(),
                ScissorEnable: false.into(),
                MultisampleEnable: false.into(),
                AntialiasedLineEnable: false.into(),
            };
            let mut rs_opt = None;
            device
                .CreateRasterizerState(&rs_desc, Some(&mut rs_opt))
                .map_err(|e| format!("CreateRasterizerState failed: {e}"))?;
            let rasterizer =
                rs_opt.ok_or_else(|| "CreateRasterizerState returned null".to_string())?;

            Ok(Self {
                vs,
                ps,
                cbuffer,
                sampler,
                rasterizer,
                mip_tex: None,
                mip_srv: None,
                mip_has_autogen: false,
                mip_w: 0,
                mip_h: 0,
                synced_key: None,
            })
        }
    }

    /// 退出 360° 模式时主动释放 Mipmapped 纹理副本，保持常规 2D 看图零额外显存占用
    pub fn release_texture(&mut self) {
        self.mip_srv = None;
        self.mip_tex = None;
        self.mip_has_autogen = false;
        self.mip_w = 0;
        self.mip_h = 0;
        self.synced_key = None;
    }

    /// 零 CPU 拷贝：将当前主图 GPU 纹理直接通过 CopySubresourceRegion + GenerateMips 同步至全景采样器
    pub fn sync_from_gpu_texture(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        key: (&Path, usize, u64),
    ) -> Result<(), String> {
        if let Some((ref p, f, rev)) = self.synced_key
            && p.as_path() == key.0 && f == key.1 && rev == key.2 && self.mip_srv.is_some() {
                return Ok(());
            }

        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            src_tex.GetDesc(&mut src_desc);
        }
        let w = src_desc.Width.max(1);
        let h = src_desc.Height.max(1);

        let need_recreate = self.mip_tex.is_none()
            || !self.mip_has_autogen
            || self.mip_w != w
            || self.mip_h != h;
        if need_recreate {
            self.release_texture();
            let mip_desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 0,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            };
            let mut tex_opt = None;
            let created_mip =
                unsafe { device.CreateTexture2D(&mip_desc, None, Some(&mut tex_opt)) };
            if created_mip.is_ok()
                && let Some(tex) = tex_opt {
                    let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_SRV {
                                MostDetailedMip: 0,
                                MipLevels: u32::MAX,
                            },
                        },
                    };
                    let mut srv_opt = None;
                    unsafe {
                        device
                            .CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv_opt))
                            .map_err(|e| format!("CreateShaderResourceView(mip) failed: {e}"))?;
                    }
                    self.mip_tex = Some(tex);
                    self.mip_srv = srv_opt;
                    self.mip_has_autogen = true;
                    self.mip_w = w;
                    self.mip_h = h;
                }

            // 极端驱动不支持 Mip Autogen 时的无损单级回退
            if self.mip_srv.is_none() {
                let mut srv_opt = None;
                unsafe {
                    device
                        .CreateShaderResourceView(src_tex, None, Some(&mut srv_opt))
                        .map_err(|e| format!("CreateShaderResourceView(fallback) failed: {e}"))?;
                }
                self.mip_srv = srv_opt;
                self.mip_has_autogen = false;
                self.mip_w = w;
                self.mip_h = h;
            }
        }

        if let Some(dst_tex) = self.mip_tex.as_ref() {
            unsafe {
                ctx.CopySubresourceRegion(dst_tex, 0, 0, 0, 0, src_tex, 0, None);
                if self.mip_has_autogen
                    && let Some(srv) = self.mip_srv.as_ref() {
                        ctx.GenerateMips(srv);
                    }
            }
        } else {
            // fallback 绑定的是 src_tex 本身的 SRV，纹理已就位
        }

        self.synced_key = Some((key.0.to_path_buf(), key.1, key.2));
        Ok(())
    }

    /// 直接在主渲染目标纹理上执行硬件 360° 全景 Pass（在 Direct2D BeginDraw 之前调用并严格解绑全部状态）
    #[allow(clippy::too_many_arguments)]
    pub fn render_to_target(
        &self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        target_tex: &ID3D11Texture2D,
        phys_w: u32,
        phys_h: u32,
        camera: &PanoramaCamera,
        rot_quarter: u32,
        flip_x: f32,
        flip_y: f32,
        opacity: f32,
        backdrop_premul: [f32; 4],
    ) -> Result<(), String> {
        let Some(srv) = self.mip_srv.as_ref() else {
            return Err("Panorama SRV not initialized".to_string());
        };
        let w = phys_w.max(1);
        let h = phys_h.max(1);
        let aspect = (w as f32) / (h as f32);
        let tan_half_fov = (camera
            .fov_deg
            .clamp(PANO_MIN_FOV_DEG, PANO_MAX_FOV_DEG)
            * 0.5)
            .to_radians()
            .tan();

        let cb_data = PanoConstantBuffer {
            cam: [
                camera.yaw_deg.to_radians(),
                camera.pitch_deg.to_radians(),
                tan_half_fov,
                aspect,
            ],
            xform: [
                (rot_quarter & 3) as f32,
                if flip_x < 0.0 { -1.0 } else { 1.0 },
                if flip_y < 0.0 { -1.0 } else { 1.0 },
                opacity.clamp(0.0, 1.0),
            ],
            backdrop: backdrop_premul,
        };

        unsafe {
            let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
            device
                .CreateRenderTargetView(target_tex, None, Some(&mut rtv_opt))
                .map_err(|e| format!("CreateRenderTargetView failed: {e}"))?;
            let rtv = rtv_opt.ok_or_else(|| "CreateRenderTargetView returned null".to_string())?;

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .map_err(|e| format!("Map(PanoConstants) failed: {e}"))?;
            std::ptr::copy_nonoverlapping(
                &cb_data as *const PanoConstantBuffer,
                mapped.pData as *mut PanoConstantBuffer,
                1,
            );
            ctx.Unmap(&self.cbuffer, 0);

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };

            let rtvs = [Some(rtv.clone())];
            let cbs = [Some(self.cbuffer.clone())];
            let srvs = [Some(srv.clone())];
            let samps = [Some(self.sampler.clone())];

            ctx.OMSetRenderTargets(Some(&rtvs), None);
            ctx.OMSetBlendState(None, None, 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.RSSetState(&self.rasterizer);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&cbs));
            ctx.PSSetShaderResources(0, Some(&srvs));
            ctx.PSSetSamplers(0, Some(&samps));

            ctx.Draw(3, 0);

            // 严格解除全部资源绑定，确保后续 Direct2D BeginDraw 与 ResizeBuffers 零冲突
            let empty_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];
            ctx.PSSetShaderResources(0, Some(&empty_srvs));
            ctx.OMSetRenderTargets(None, None);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_gpano_detector_recognizes_standard_markers_and_rejects_regular_bytes() {
        assert!(has_xmp_gpano_equirectangular_marker(
            br#"<rdf:Description GPano:ProjectionType="equirectangular" GPano:UsePanoramaViewer="True"/>"#
        ));
        assert!(has_xmp_gpano_equirectangular_marker(
            b"<GPano:UsePanoramaViewer>true</GPano:UsePanoramaViewer>"
        ));
        assert!(!has_xmp_gpano_equirectangular_marker(
            b"<rdf:Description exif:Make=\"Sony\" exif:Model=\"A7M4\"/>"
        ));
        assert!(!has_xmp_gpano_equirectangular_marker(
            b"<GPano:UsePanoramaViewer>False</GPano:UsePanoramaViewer>"
        ));
    }

    #[test]
    fn panorama_aspect_ratio_heuristic_detects_2to1_and_ignores_normal_photos() {
        let missing = Path::new("nonexistent_test_pano.jpg");
        assert_eq!(
            detect_panorama_from_file(missing, 4096, 2048),
            PanoramaKind::EquirectangularAspect
        );
        assert_eq!(
            detect_panorama_from_file(missing, 2000, 1000),
            PanoramaKind::EquirectangularAspect
        );
        // 普通 16:9 / 4:3 / 竖图 / 超小图不被误判为全景
        assert_eq!(detect_panorama_from_file(missing, 1920, 1080), PanoramaKind::None);
        assert_eq!(detect_panorama_from_file(missing, 4000, 3000), PanoramaKind::None);
        assert_eq!(detect_panorama_from_file(missing, 256, 128), PanoramaKind::None);
    }

    #[test]
    fn camera_drag_clamps_pitch_wraps_yaw_and_decays_inertia() {
        let mut cam = PanoramaCamera::new();
        cam.begin_drag();
        // 向下大距离拖曳抬头，严格钳制在 +85° 避免万向节死锁
        cam.drag_by(0.0, 4000.0, 0.016, 1000.0);
        assert!((cam.pitch_deg - PANO_MAX_PITCH_DEG).abs() < 1e-4);

        // 水平绕整圈无缝循环
        cam.drag_by(-3000.0, 0.0, 0.016, 1000.0);
        assert!(cam.yaw_deg >= -180.0 && cam.yaw_deg <= 180.0);
        cam.end_drag();
        assert!(cam.is_animating());

        for _ in 0..240 {
            cam.tick(0.016);
        }
        assert!(!cam.is_animating());
    }

    #[test]
    fn camera_fov_zoom_and_smooth_reset_converge_accurately() {
        let mut cam = PanoramaCamera::new();
        cam.zoom_by_wheel(6.0);
        assert!(cam.target_fov_deg < PANO_DEFAULT_FOV_DEG);
        for _ in 0..80 {
            cam.tick(0.016);
        }
        assert!((cam.fov_deg - cam.target_fov_deg).abs() < 0.1);

        // 极小与极大边界钳制
        cam.zoom_by_wheel(100.0);
        assert!((cam.target_fov_deg - PANO_MIN_FOV_DEG).abs() < 1e-4);
        cam.zoom_by_wheel(-100.0);
        assert!((cam.target_fov_deg - PANO_MAX_FOV_DEG).abs() < 1e-4);

        cam.nudge_angles(135.0, -35.0);
        cam.animate_reset();
        for _ in 0..120 {
            cam.tick(0.016);
        }
        assert!(cam.yaw_deg.abs() < 0.2);
        assert!(cam.pitch_deg.abs() < 0.2);
        assert!((cam.fov_deg - PANO_DEFAULT_FOV_DEG).abs() < 0.2);
    }

    #[test]
    fn equirectangular_projection_maps_cardinal_directions_accurately() {
        // 正前方 (yaw=0, pitch=0) 屏幕中心 -> (u=0.5, v=0.5)
        let (u0, v0) = project_screen_to_equirect_uv(0.0, 0.0, 16.0 / 9.0, 0.0, 0.0, 75.0, 0.0, 1.0, 1.0);
        assert!((u0 - 0.5).abs() < 1e-4);
        assert!((v0 - 0.5).abs() < 1e-4);

        // 向右转 90° (yaw=90) -> u = 0.75
        let (u90, v90) = project_screen_to_equirect_uv(0.0, 0.0, 1.0, 90.0, 0.0, 75.0, 0.0, 1.0, 1.0);
        assert!((u90 - 0.75).abs() < 1e-4);
        assert!((v90 - 0.5).abs() < 1e-4);

        // 向上抬头 45° (pitch=+45) -> v = 0.25
        let (u_up, v_up) = project_screen_to_equirect_uv(0.0, 0.0, 1.0, 0.0, 45.0, 75.0, 0.0, 1.0, 1.0);
        assert!((u_up - 0.5).abs() < 1e-4);
        assert!((v_up - 0.25).abs() < 1e-4);
    }
}
