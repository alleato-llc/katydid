//! The libjxl encoder, found and loaded while the program runs.
//!
//! katydid does not link libjxl. Linking would make the library a condition
//! of starting at all, for every format; instead it is looked for the first
//! time a JPEG XL image has to be written, and if it is not there (or is a
//! version these declarations were not checked against) the caller gets an
//! ordinary error and JPEG XL writing is simply unavailable.
//!
//! Everything unsafe about that is in this file, behind two safe functions:
//! [`status`] and [`encode`].
//!
//! # Why this is sound
//!
//! Calling a C function through a pointer found by name is only as correct
//! as the declaration written here, and the compiler cannot check that. So:
//!
//! - only versions in [`SUPPORTED`] are used; anything else is refused
//!   before any other call is made;
//! - the one structure whose fields are written here, `BasicInfo`, is
//!   checked after the library initialises it: the defaults must be where
//!   these declarations say they are, or the library is refused;
//! - the color description is never interpreted here, only handed from one
//!   library call to the next in a buffer far larger than it needs;
//! - both structures carry spare room after the declared fields, so a
//!   library that writes a little more than expected writes into memory
//!   this code owns.

use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

use libloading::Library;

/// Set to a file to load that library and no other. Set to a path that does
/// not exist to turn JPEG XL writing off, which is how the tests do it.
pub const OVERRIDE: &str = "KATYDID_LIBJXL";

/// The libjxl versions these declarations hold for, as `major * 1_000_000 +
/// minor * 1000 + patch`: from 0.7.0, where the encoder interface used here
/// settled, up to but not including 0.14. The declarations were compared
/// with the 0.13.0 headers and the tests run against that release; the
/// structures and functions used have not changed since 0.7, and the layout
/// check in `bind` is the guard for the releases not run here.
const SUPPORTED: std::ops::Range<u32> = 7_000..14_000;

/// How to encode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fidelity {
    /// Decoding returns exactly the samples given.
    Lossless,
    /// Lossy, at a Butteraugli distance: 1.0 is visually lossless, larger
    /// is smaller and worse.
    Distance(f32),
}

/// The library version in use, or why there is none.
pub fn status() -> Result<String, String> {
    encoder().map(|e| {
        let v = e.version;
        format!("libjxl {}.{}.{}", v / 1_000_000, v / 1000 % 1000, v % 1000)
    })
}

/// Encode 8-bit sRGB samples: `channels` is 3 (RGB) or 4 (RGBA, straight
/// alpha), rows top to bottom with no padding. Returns a bare JPEG XL
/// codestream.
pub fn encode(
    samples: &[u8],
    width: u32,
    height: u32,
    channels: u32,
    fidelity: Fidelity,
) -> Result<Vec<u8>, String> {
    let encoder = encoder()?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels as usize));
    if !(channels == 3 || channels == 4)
        || width == 0
        || height == 0
        || expected != Some(samples.len())
    {
        return Err("the image does not match its stated size".into());
    }
    encoder.encode(samples, width, height, channels, fidelity)
}

fn encoder() -> Result<&'static Encoder, String> {
    static ENCODER: OnceLock<Result<Encoder, String>> = OnceLock::new();
    ENCODER
        .get_or_init(Encoder::load)
        .as_ref()
        .map_err(Clone::clone)
}

/// Where libjxl is usually found. A bare name is resolved by the system's
/// own search; the full paths are Homebrew's, which that search does not
/// cover on macOS.
fn candidates() -> Vec<String> {
    if let Some(path) = std::env::var_os(OVERRIDE) {
        return vec![path.to_string_lossy().into_owned()];
    }
    let names: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/opt/homebrew/lib/libjxl.dylib",
            "/usr/local/lib/libjxl.dylib",
            "libjxl.dylib",
        ]
    } else if cfg!(windows) {
        &["jxl.dll", "libjxl.dll"]
    } else {
        &[
            "libjxl.so.0.13",
            "libjxl.so.0.12",
            "libjxl.so.0.11",
            "libjxl.so.0.10",
            "libjxl.so.0.9",
            "libjxl.so.0.8",
            "libjxl.so.0.7",
            "libjxl.so",
        ]
    };
    names.iter().map(|s| s.to_string()).collect()
}

// --- the C interface, as declared in jxl/encode.h and friends ---------------

type Status = c_int;
const SUCCESS: Status = 0;
const NEED_MORE_OUTPUT: Status = 2;
/// `JXL_TYPE_UINT8`.
const TYPE_UINT8: u32 = 2;
/// `JXL_NATIVE_ENDIAN`.
const NATIVE_ENDIAN: u32 = 0;
/// `JXL_ORIENT_IDENTITY`, the default orientation.
const ORIENT_IDENTITY: u32 = 1;

/// `JxlBasicInfo`. `JXL_BOOL` is an `int`; the enums are 32 bits.
#[repr(C)]
struct BasicInfo {
    have_container: c_int,
    xsize: u32,
    ysize: u32,
    bits_per_sample: u32,
    exponent_bits_per_sample: u32,
    intensity_target: f32,
    min_nits: f32,
    relative_to_max_display: c_int,
    linear_below: f32,
    uses_original_profile: c_int,
    have_preview: c_int,
    have_animation: c_int,
    orientation: u32,
    num_color_channels: u32,
    num_extra_channels: u32,
    alpha_bits: u32,
    alpha_exponent_bits: u32,
    alpha_premultiplied: c_int,
    preview: [u32; 2],
    animation: [u32; 4],
    intrinsic_xsize: u32,
    intrinsic_ysize: u32,
    padding: [u8; 100],
    /// Not part of the C structure: room to spare, should it ever grow.
    spare: [u8; 256],
}

/// `JxlPixelFormat`.
#[repr(C)]
struct PixelFormat {
    num_channels: u32,
    data_type: u32,
    endianness: u32,
    align: usize,
}

/// `JxlColorEncoding`, never read here: far more room than it needs, at the
/// strictest alignment its fields have.
#[repr(C, align(8))]
struct ColorEncoding([u8; 512]);

type Enc = *mut c_void;
type Settings = *mut c_void;

struct Encoder {
    version: u32,
    create: unsafe extern "C" fn(*const c_void) -> Enc,
    destroy: unsafe extern "C" fn(Enc),
    init_basic_info: unsafe extern "C" fn(*mut BasicInfo),
    set_basic_info: unsafe extern "C" fn(Enc, *const BasicInfo) -> Status,
    srgb: unsafe extern "C" fn(*mut ColorEncoding, c_int),
    set_color: unsafe extern "C" fn(Enc, *const ColorEncoding) -> Status,
    settings: unsafe extern "C" fn(Enc, *const c_void) -> Settings,
    set_lossless: unsafe extern "C" fn(Settings, c_int) -> Status,
    set_distance: unsafe extern "C" fn(Settings, f32) -> Status,
    add_frame: unsafe extern "C" fn(Settings, *const PixelFormat, *const c_void, usize) -> Status,
    close_input: unsafe extern "C" fn(Enc),
    process_output: unsafe extern "C" fn(Enc, *mut *mut u8, *mut usize) -> Status,
    /// The function pointers above point into this; it is never unloaded.
    _library: Library,
}

/// Destroys the C encoder on every way out of [`Encoder::encode`].
struct Handle<'a>(Enc, &'a Encoder);

impl Drop for Handle<'_> {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `JxlEncoderCreate`, was checked to
        // be non-null, and is destroyed exactly once, here.
        unsafe { (self.1.destroy)(self.0) }
    }
}

impl Encoder {
    fn load() -> Result<Encoder, String> {
        let mut last = String::from("no candidate");
        for name in candidates() {
            // SAFETY: loading a library runs its initialisers. The names
            // are libjxl's, or a path the user set on purpose.
            match unsafe { Library::new(&name) } {
                Ok(library) => {
                    return Encoder::bind(library).map_err(|why| format!("{name}: {why}"))
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("the libjxl library was not found ({last})"))
    }

    fn bind(library: Library) -> Result<Encoder, String> {
        /// Look a function up by name and copy its address out.
        ///
        /// SAFETY (caller): `T` must be the function's real C signature.
        unsafe fn symbol<T: Copy>(library: &Library, name: &str) -> Result<T, String> {
            unsafe { library.get::<T>(name) }
                .map(|s| *s)
                .map_err(|_| format!("it has no {name}"))
        }
        // SAFETY: `JxlEncoderVersion` takes nothing and returns a uint32_t
        // in every libjxl release.
        let version = unsafe {
            let version: unsafe extern "C" fn() -> u32 = symbol(&library, "JxlEncoderVersion")?;
            version()
        };
        if !SUPPORTED.contains(&version) {
            return Err(format!(
                "libjxl {}.{}.{} is not a version katydid has been checked against",
                version / 1_000_000,
                version / 1000 % 1000,
                version % 1000
            ));
        }
        // SAFETY: each type below is the function's signature in the
        // headers of the versions in `SUPPORTED`.
        let encoder = unsafe {
            Encoder {
                version,
                create: symbol(&library, "JxlEncoderCreate")?,
                destroy: symbol(&library, "JxlEncoderDestroy")?,
                init_basic_info: symbol(&library, "JxlEncoderInitBasicInfo")?,
                set_basic_info: symbol(&library, "JxlEncoderSetBasicInfo")?,
                srgb: symbol(&library, "JxlColorEncodingSetToSRGB")?,
                set_color: symbol(&library, "JxlEncoderSetColorEncoding")?,
                settings: symbol(&library, "JxlEncoderFrameSettingsCreate")?,
                set_lossless: symbol(&library, "JxlEncoderSetFrameLossless")?,
                set_distance: symbol(&library, "JxlEncoderSetFrameDistance")?,
                add_frame: symbol(&library, "JxlEncoderAddImageFrame")?,
                close_input: symbol(&library, "JxlEncoderCloseInput")?,
                process_output: symbol(&library, "JxlEncoderProcessOutput")?,
                _library: library,
            }
        };
        // The defaults must be where `BasicInfo` says they are.
        let info = encoder.basic_info();
        if info.bits_per_sample != 8
            || info.num_color_channels != 3
            || info.orientation != ORIENT_IDENTITY
            || info.xsize != 0
            || info.alpha_bits != 0
        {
            return Err("its image description is not laid out as katydid expects".into());
        }
        Ok(encoder)
    }

    fn basic_info(&self) -> BasicInfo {
        // SAFETY: every field of `BasicInfo` is valid when zeroed, and the
        // library is given a pointer to the whole of it to fill in.
        unsafe {
            let mut info: BasicInfo = std::mem::zeroed();
            (self.init_basic_info)(&mut info);
            info
        }
    }

    fn encode(
        &self,
        samples: &[u8],
        width: u32,
        height: u32,
        channels: u32,
        fidelity: Fidelity,
    ) -> Result<Vec<u8>, String> {
        let failed = |what: &str| format!("libjxl could not {what}");
        let mut info = self.basic_info();
        info.xsize = width;
        info.ysize = height;
        info.bits_per_sample = 8;
        // Lossless needs the samples kept in their own color space.
        info.uses_original_profile = c_int::from(fidelity == Fidelity::Lossless);
        if channels == 4 {
            info.num_extra_channels = 1;
            info.alpha_bits = 8;
        }
        let format = PixelFormat {
            num_channels: channels,
            data_type: TYPE_UINT8,
            endianness: NATIVE_ENDIAN,
            align: 0,
        };
        let mut color = ColorEncoding([0; 512]);

        // SAFETY: the calls follow the order libjxl documents for a single
        // still image. Every pointer passed is to a live local or to
        // `samples`, whose length was checked against the stated size by
        // `encode` above and is passed alongside it. The encoder and its
        // settings are owned by `handle` and outlive every use.
        unsafe {
            let enc = (self.create)(std::ptr::null());
            if enc.is_null() {
                return Err(failed("start"));
            }
            let handle = Handle(enc, self);
            if (self.set_basic_info)(handle.0, &info) != SUCCESS {
                return Err(failed("accept the image's size"));
            }
            (self.srgb)(&mut color, 0);
            if (self.set_color)(handle.0, &color) != SUCCESS {
                return Err(failed("accept the color space"));
            }
            let settings = (self.settings)(handle.0, std::ptr::null());
            if settings.is_null() {
                return Err(failed("create its settings"));
            }
            let set = match fidelity {
                Fidelity::Lossless => (self.set_lossless)(settings, 1),
                Fidelity::Distance(distance) => (self.set_distance)(settings, distance),
            };
            if set != SUCCESS {
                return Err(failed("accept the quality"));
            }
            if (self.add_frame)(settings, &format, samples.as_ptr().cast(), samples.len())
                != SUCCESS
            {
                return Err(failed("take the image"));
            }
            (self.close_input)(handle.0);

            let mut out = vec![0u8; 64 * 1024];
            let mut written = 0usize;
            loop {
                let mut next = out.as_mut_ptr().add(written);
                let mut available = out.len() - written;
                let status = (self.process_output)(handle.0, &mut next, &mut available);
                written = out.len() - available;
                match status {
                    SUCCESS => break,
                    NEED_MORE_OUTPUT => out.resize(out.len() * 2, 0),
                    _ => return Err(failed("encode the image")),
                }
            }
            out.truncate(written);
            Ok(out)
        }
    }
}
