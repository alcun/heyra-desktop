//! The orb on Windows: the same shader in HLSL, drawn off screen by Direct3D and shown in
//! a small see-through window that takes no clicks and never takes focus.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, HBITMAP, HDC, HMONITOR, MONITORINFO, SelectObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCSTR, s, w};

use crate::gpu_orb::Uniforms;

fn why(e: windows::core::Error) -> String {
    e.message()
}

/// Both halves of the shader, compiled once.
fn shaders() -> Result<&'static (Vec<u8>, Vec<u8>), String> {
    static BUILT: OnceLock<Result<(Vec<u8>, Vec<u8>), String>> = OnceLock::new();
    BUILT
        .get_or_init(|| Ok((compile(s!("vs"), s!("vs_5_0"))?, compile(s!("ps"), s!("ps_5_0"))?)))
        .as_ref()
        .map_err(Clone::clone)
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, String> {
    const SOURCE: &str = include_str!("orb.hlsl");
    let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }.to_vec();
    let (mut code, mut errors) = (None, None);
    let done = unsafe {
        D3DCompile(SOURCE.as_ptr() as _, SOURCE.len(), None, None, None, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut errors))
    };
    match (done, code) {
        (Ok(()), Some(code)) => Ok(bytes(&code)),
        (e, _) => Err(format!("orb shader: {e:?} {}", errors.map(|e| String::from_utf8_lossy(&bytes(&e)).into_owned()).unwrap_or_default())),
    }
}

pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    uniforms: ID3D11Buffer,
    /// What it draws into, remade when the size changes.
    target: RefCell<Option<Target>>,
}

struct Target {
    size: u32,
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    /// The same, where the CPU can read it.
    copy: ID3D11Texture2D,
}

impl Gpu {
    pub fn new() -> Result<Self, String> {
        let (vs_code, ps_code) = shaders()?;
        // With no usable graphics card, Windows can do it on the processor.
        let (device, context) = make_device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| make_device(D3D_DRIVER_TYPE_WARP))?;
        let (mut vs, mut ps, mut uniforms) = (None, None, None);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Uniforms>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        unsafe {
            device.CreateVertexShader(vs_code, None, Some(&mut vs)).map_err(why)?;
            device.CreatePixelShader(ps_code, None, Some(&mut ps)).map_err(why)?;
            device.CreateBuffer(&desc, None, Some(&mut uniforms)).map_err(why)?;
        }
        let missing = "Direct3D made nothing";
        Ok(Self { device, context, vs: vs.ok_or(missing)?, ps: ps.ok_or(missing)?, uniforms: uniforms.ok_or(missing)?, target: RefCell::new(None) })
    }

    fn make_target(&self, size: u32) -> windows::core::Result<Target> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size,
            Height: size,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let readable = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc };
        let (mut texture, mut view, mut copy) = (None, None, None);
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            self.device.CreateTexture2D(&readable, None, Some(&mut copy))?;
            let texture = texture.ok_or_else(windows::core::Error::empty)?;
            self.device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
            Ok(Target { size, texture, view: view.ok_or_else(windows::core::Error::empty)?, copy: copy.ok_or_else(windows::core::Error::empty)? })
        }
    }

    /// Render one frame off screen and return BGRA bytes, premultiplied. Clear if the
    /// graphics card has gone away.
    pub fn snapshot(&self, size: u64, u: &Uniforms) -> Vec<u8> {
        self.render(size as u32, u).unwrap_or_else(|_| {
            self.target.replace(None);
            vec![0; (size * size * 4) as usize]
        })
    }

    fn render(&self, size: u32, u: &Uniforms) -> windows::core::Result<Vec<u8>> {
        let mut slot = self.target.borrow_mut();
        if slot.as_ref().is_none_or(|t| t.size != size) {
            *slot = Some(self.make_target(size)?);
        }
        let target = slot.as_ref().unwrap();
        let c = &self.context;
        unsafe {
            c.UpdateSubresource(&self.uniforms, 0, None, u as *const _ as _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(target.view.clone())]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: size as f32, Height: size as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.uniforms.clone())]));
            // One triangle over the whole square: every pixel is written, so nothing to clear.
            c.Draw(3, 0);
            c.CopyResource(&target.copy, &target.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&target.copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let row = size as usize * 4;
            let mut out = Vec::with_capacity(row * size as usize);
            for y in 0..size as usize {
                out.extend_from_slice(std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), row));
            }
            c.Unmap(&target.copy, 0);
            Ok(out)
        }
    }
}

fn make_device(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))
            .map_err(why)?;
    }
    device.zip(context).ok_or_else(|| "no Direct3D device".into())
}

/// The window's side, in points.
const SIDE: f64 = 120.0;

/// A picture of that many pixels a side, which the window is drawn from.
fn canvas(dc: HDC, side: i32) -> Result<(HBITMAP, *mut u8), String> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side, // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    unsafe {
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).map_err(why)?;
        SelectObject(dc, bitmap.into());
        Ok((bitmap, bits as *mut u8))
    }
}

const MONITORINFOF_PRIMARY: u32 = 1;

/// A see-through, click-through window at the bottom centre, above the taskbar.
pub struct Overlay {
    window: HWND,
    /// Centre of the orb in top-left screen points (GPUI's coordinates).
    pub centre: (f64, f64),
    /// Its top left corner, in pixels.
    corner: POINT,
    side: i32,
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    gpu: Gpu,
    visible: bool,
}

/// Pixels to a point on the orb's screen, as an f64's bits. Kept, as it's asked for each frame.
static SCALE: AtomicU64 = AtomicU64::new(1f64.to_bits());

pub fn scale() -> f64 {
    f64::from_bits(SCALE.load(Ordering::Relaxed))
}

/// Every screen, the main one first.
fn monitors() -> Vec<(HMONITOR, MONITORINFO)> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> windows::core::BOOL {
        unsafe { (*(found.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut found: Vec<HMONITOR> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize)) };
    let mut all: Vec<_> = found
        .into_iter()
        .filter_map(|monitor| {
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some((monitor, info))
        })
        .collect();
    all.sort_by_key(|(_, info)| info.dwFlags & MONITORINFOF_PRIMARY == 0);
    all
}

fn areas(monitors: &[(HMONITOR, MONITORINFO)]) -> Vec<crate::screens::Area> {
    let area = |r: RECT| (r.left as f64, r.top as f64, (r.right - r.left) as f64, (r.bottom - r.top) as f64);
    monitors.iter().map(|(_, info)| area(info.rcMonitor)).collect()
}

/// The screens the orb can go on.
pub fn screens() -> Vec<String> {
    crate::screens::names(&areas(&monitors()))
}

/// The orb's side and corner in pixels, and its centre in points. None while Windows has no
/// screen to show it on.
fn spot(top: bool) -> Option<(i32, POINT, (f64, f64))> {
    let all = monitors();
    let (monitor, info) = all.get(crate::screens::pick(&areas(&all)))?;
    let (mut dpi, mut same) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(*monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) };
    let scale = dpi as f64 / 96.0;
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
    let work = info.rcWork; // the screen without the taskbar
    let side = (SIDE * scale).round() as i32;
    let gap = |points: f64| (points * scale) as i32;
    let corner = POINT { x: (work.left + work.right - side) / 2, y: if top { work.top + gap(6.0) } else { work.bottom - side - gap(18.0) } };
    let centre = |at: i32| (at + side / 2) as f64 / scale;
    Some((side, corner, (centre(corner.x), centre(corner.y))))
}

impl Overlay {
    /// Must be called on the main thread.
    pub fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        let (side, corner, centre) = spot(crate::gpu_orb::ORB_TOP.load(Ordering::Relaxed)).ok_or("no screen to show it on")?;
        unsafe {
            let look = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
            let window = CreateWindowExW(look, w!("Static"), w!("Heyra orb"), WS_POPUP, corner.x, corner.y, side, side, None, None, None, None).map_err(why)?;
            let dc = CreateCompatibleDC(None);
            let (bitmap, bits) = canvas(dc, side)?;
            Ok(Self { window, centre, corner, side, dc, bitmap, bits, gpu, visible: false })
        }
    }

    /// Go to the top or bottom spot, wherever that is now: the taskbar, the screens or their
    /// scale may have changed. True if it moved, and needs drawing again.
    pub fn place(&mut self, top: bool) -> bool {
        let Some((side, corner, centre)) = spot(top) else { return false };
        if (side, corner) == (self.side, self.corner) {
            return false;
        }
        if side != self.side {
            let Ok((bitmap, bits)) = canvas(self.dc, side) else { return false };
            let _ = unsafe { DeleteObject(std::mem::replace(&mut self.bitmap, bitmap).into()) };
            (self.side, self.bits) = (side, bits);
        }
        (self.corner, self.centre) = (corner, centre);
        let _ = unsafe { SetWindowPos(self.window, None, corner.x, corner.y, side, side, SWP_NOZORDER | SWP_NOACTIVATE) };
        true
    }

    pub fn show(&mut self) {
        if !self.visible {
            let _ = unsafe { ShowWindow(self.window, SW_SHOWNOACTIVATE) };
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
            self.visible = false;
        }
    }

    pub fn draw(&self, mut u: Uniforms) {
        if !self.visible {
            return;
        }
        u.res = [self.side as f32, self.side as f32];
        let frame = self.gpu.snapshot(self.side as u64, &u);
        let size = SIZE { cx: self.side, cy: self.side };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        unsafe {
            std::ptr::copy_nonoverlapping(frame.as_ptr(), self.bits, frame.len());
            let _ = UpdateLayeredWindow(self.window, None, Some(&self.corner), Some(&size), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// The pointer, in top-left screen points (GPUI's coordinates).
pub fn pointer() -> (f64, f64) {
    let (x, y) = pointer_pixels();
    (x as f64 / scale(), y as f64 / scale())
}

pub fn pointer_pixels() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}
