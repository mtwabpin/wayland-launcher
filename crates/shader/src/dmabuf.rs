//! Pictures that stay on the graphics card and that another program can open: one draws, the other shows, and nothing is copied
//! through main memory. The memory comes from GBM. Textures made by GL itself are exported by Mesa without a layout ("modifier" is
//! invalid), and Vulkan can't open those.
use crate::egl::Egl;
use crate::{Canvas, Renderer};
use glow::HasContext;
use khronos_egl as egl;
use std::ffi::{CStr, c_char, c_void};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// DRM_FORMAT_ABGR8888: red first in memory, like GL's RGBA8.
pub const FOURCC: u32 = 0x3432_4241;

// Numbers of EGL's extensions, which the crate `khronos-egl` doesn't have. In the header `EGL/eglext.h` each name begins with `EGL_`.
const DEVICE_EXT: i32 = 0x322C;
const DRM_RENDER_NODE_FILE_EXT: i32 = 0x3377;
const LINUX_DMA_BUF_EXT: u32 = 0x3270;
const LINUX_DRM_FOURCC_EXT: i32 = 0x3271;
const DMA_BUF_PLANE0_FD_EXT: i32 = 0x3272;
const DMA_BUF_PLANE0_OFFSET_EXT: i32 = 0x3273;
const DMA_BUF_PLANE0_PITCH_EXT: i32 = 0x3274;
const DMA_BUF_PLANE0_MODIFIER_LO_EXT: i32 = 0x3443;
const DMA_BUF_PLANE0_MODIFIER_HI_EXT: i32 = 0x3444;

// How a modifier is put together, from the header `drm_fourcc.h` of libdrm: its highest 8 bits say who made the layout. For AMD, bit 13
// says that it is compressed (DCC).
const MOD_VENDOR_AMD: u64 = 0x02; // DRM_FORMAT_MOD_VENDOR_AMD
const AMD_DCC_SHIFT: u64 = 13; // AMD_FMT_MOD_DCC_SHIFT

type CreateImage = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
type DestroyImage = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type QueryModifiers = unsafe extern "system" fn(*mut c_void, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
type ImageTarget = unsafe extern "system" fn(u32, *mut c_void);
type DisplayAttribute = unsafe extern "system" fn(*mut c_void, i32, *mut isize) -> u32;
type DeviceString = unsafe extern "system" fn(*mut c_void, i32) -> *const c_char;

/// One picture in the graphics card's memory, 8 bits each of red, green, blue and alpha.
#[derive(Debug)]
pub struct Buffer {
    pub fd: OwnedFd,
    /// How the pixels are laid out, in the numbers of `drm_fourcc.h`.
    pub modifier: u64,
    pub stride: u32,
    pub offset: u32,
}

/// Makes such pictures. Needs the EGL extensions that every Mesa driver has.
pub struct Maker {
    gbm: libloading::Library,
    device: *mut c_void,
    modifiers: Vec<u64>,
    _node: File,
}

fn find<F: Copy>(e: &Egl, name: &str) -> Result<F, String> {
    let f = e.api.get_proc_address(name).ok_or_else(|| format!("The graphics driver has no {name}"))?;
    // SAFETY: callers name a function pointer type with the signature from the extension.
    Ok(unsafe { std::mem::transmute_copy::<extern "system" fn(), F>(&f) })
}

/// The file of the graphics card that EGL draws with. There can be several cards.
fn node(e: &Egl) -> Result<File, String> {
    let attribute: DisplayAttribute = find(e, "eglQueryDisplayAttribEXT")?;
    let string: DeviceString = find(e, "eglQueryDeviceStringEXT")?;
    let mut device = 0isize;
    // SAFETY: EGL_DEVICE_EXT gives a device that lives as long as the display, and the string belongs to it.
    let path = unsafe {
        if attribute(e.display.as_ptr(), DEVICE_EXT, &mut device) == 0 {
            return Err("The graphics driver doesn't say which card it uses".into());
        }
        let path = string(device as *mut c_void, DRM_RENDER_NODE_FILE_EXT);
        if path.is_null() {
            return Err("There is no graphics card, only software".into());
        }
        CStr::from_ptr(path).to_string_lossy().into_owned()
    };
    File::options().read(true).write(true).open(&path).map_err(|e| format!("Can't open {path}: {e}"))
}

impl Maker {
    pub fn new(e: &Egl) -> Result<Maker, String> {
        let node = node(e)?;
        let query: QueryModifiers = find(e, "eglQueryDmaBufModifiersEXT")?;
        let (mut all, mut external, mut count) = ([0u64; 64], [0u32; 64], 0);
        // SAFETY: both arrays have room for 64.
        unsafe { query(e.display.as_ptr(), FOURCC as i32, 64, all.as_mut_ptr(), external.as_mut_ptr(), &mut count) };
        // AMD's compressed layouts need more than one plane, which wgpu can't open.
        let compressed = |m: u64| m >> 56 == MOD_VENDOR_AMD && m >> AMD_DCC_SHIFT & 1 == 1;
        let modifiers = (0..count.clamp(0, 64) as usize).filter(|&i| external[i] == 0 && !compressed(all[i])).map(|i| all[i]).collect();
        // SAFETY: the signature is the one in gbm.h. The device uses the file, which lives as long as it does.
        unsafe {
            let gbm = libloading::Library::new("libgbm.so.1").map_err(|e| format!("Can't load libgbm: {e}"))?;
            let create = gbm.get::<unsafe extern "C" fn(i32) -> *mut c_void>(b"gbm_create_device").map_err(|e| e.to_string())?;
            let device = create(node.as_raw_fd());
            if device.is_null() {
                return Err("libgbm can't use this graphics card".into());
            }
            Ok(Maker { gbm, device, modifiers, _node: node })
        }
    }

    pub fn make(&self, width: u32, height: u32) -> Result<Buffer, String> {
        type Create = unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u64, u32) -> *mut c_void;
        // SAFETY: the signatures are those in gbm.h. The memory lives on in the file descriptor after the buffer object is gone.
        unsafe {
            let call = |e: libloading::Error| e.to_string();
            let int = |name: &str| self.gbm.get::<unsafe extern "C" fn(*mut c_void) -> i32>(name.as_bytes()).map_err(call);
            let (fd, stride) = (int("gbm_bo_get_fd")?, int("gbm_bo_get_stride")?);
            let modifier = self.gbm.get::<unsafe extern "C" fn(*mut c_void) -> u64>(b"gbm_bo_get_modifier").map_err(call)?;
            let destroy = self.gbm.get::<unsafe extern "C" fn(*mut c_void)>(b"gbm_bo_destroy").map_err(call)?;
            let create = self.gbm.get::<Create>(b"gbm_bo_create_with_modifiers").map_err(call)?;
            let bo = create(self.device, width, height, FOURCC, self.modifiers.as_ptr(), self.modifiers.len() as u32);
            if bo.is_null() {
                return Err(format!("The graphics card has no room for a {width}x{height} picture to share"));
            }
            let (fd, stride, modifier) = (fd(bo), stride(bo) as u32, modifier(bo));
            destroy(bo);
            if fd < 0 {
                return Err("The graphics card can't share pictures".into());
            }
            Ok(Buffer { fd: OwnedFd::from_raw_fd(fd), modifier, stride, offset: 0 })
        }
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        // SAFETY: made by `gbm_create_device`, and every buffer object is gone already.
        unsafe {
            if let Ok(destroy) = self.gbm.get::<unsafe extern "C" fn(*mut c_void)>(b"gbm_device_destroy") {
                destroy(self.device);
            }
        }
    }
}

/// Opens such a picture to draw into, or to read.
pub fn open(e: &Egl, r: &Renderer, b: &Buffer, width: u32, height: u32) -> Result<Canvas, String> {
    let create: CreateImage = find(e, "eglCreateImageKHR")?;
    let destroy: DestroyImage = find(e, "eglDestroyImageKHR")?;
    let bind: ImageTarget = find(e, "glEGLImageTargetTexture2DOES")?;
    // Pairs of a name and its value. The picture has one plane, number 0. Its layout has 64 bits, and a value only 32.
    #[rustfmt::skip]
    let attributes = [
        egl::WIDTH, width as i32,
        egl::HEIGHT, height as i32,
        LINUX_DRM_FOURCC_EXT, FOURCC as i32,
        DMA_BUF_PLANE0_FD_EXT, b.fd.as_raw_fd(),
        DMA_BUF_PLANE0_OFFSET_EXT, b.offset as i32,
        DMA_BUF_PLANE0_PITCH_EXT, b.stride as i32,
        DMA_BUF_PLANE0_MODIFIER_LO_EXT, b.modifier as u32 as i32,
        DMA_BUF_PLANE0_MODIFIER_HI_EXT, (b.modifier >> 32) as i32,
        egl::NONE,
    ];
    // SAFETY: the context is current, and the texture keeps the image's memory after the image is gone.
    unsafe {
        let none = std::ptr::null_mut();
        let image = create(e.display.as_ptr(), none, LINUX_DMA_BUF_EXT, none, attributes.as_ptr());
        if image.is_null() {
            return Err(format!("The graphics driver can't open a shared picture: {:?}", e.api.get_error()));
        }
        let texture = r.gl.create_texture()?;
        r.gl.active_texture(glow::TEXTURE2);
        r.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        bind(glow::TEXTURE_2D, image);
        r.gl.active_texture(glow::TEXTURE0);
        destroy(e.display.as_ptr(), image);
        Canvas::around(r, texture, width, height)
    }
}
