//! Write canonical PNG bytes to the system clipboard as a real image.
//!
//! GPUI 0.2.2 can carry `ClipboardEntry::Image`, but Windows only publishes its
//! registered `PNG` format there, so apps that paste through `CF_DIB` (Word,
//! WeChat) see nothing. macOS publishes the PNG pasteboard type, which every
//! app understands. Writing through the platform APIs keeps a portable image
//! format on the clipboard and leaves the exact bytes this app reads back.
use anyhow::{Result, ensure};

/// Copy one PNG image to the system clipboard.
pub fn write_png(png: &[u8]) -> Result<()> {
    ensure!(!png.is_empty(), "图片为空");
    platform::write_png(png)
}

#[cfg(target_os = "macos")]
mod platform {
    use anyhow::{Result, ensure};

    pub(super) fn write_png(png: &[u8]) -> Result<()> {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypePNG};
        use objc2_foundation::NSData;

        let data = unsafe { NSData::dataWithBytes_length(png.as_ptr().cast(), png.len()) };
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        // `public.png` is the pasteboard type Preview, Notes, browsers and chat
        // apps paste from; the app's own reader checks it first as well.
        ensure!(
            board.setData_forType(Some(&data), unsafe { NSPasteboardTypePNG }),
            "无法写入系统剪贴板"
        );
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use anyhow::{Context as _, Result, ensure};
    use windows_sys::Win32::System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    };

    /// `CF_DIB`; the constant lives in a Win32 module this crate does not
    /// otherwise enable, but the value is fixed by the Windows API.
    const CF_DIB: u32 = 8;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    pub(super) fn write_png(png: &[u8]) -> Result<()> {
        let dib = png_to_dib(png)?;
        ensure!(
            unsafe { OpenClipboard(std::ptr::null_mut()) } != 0,
            "无法打开系统剪贴板"
        );
        let _guard = ClipboardGuard;
        ensure!(unsafe { EmptyClipboard() } != 0, "无法清空系统剪贴板");
        let png_format = unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) };
        ensure!(png_format != 0, "无法注册剪贴板图片格式");
        // Callers that paste an image on Windows (Word, WeChat, Explorer) read
        // `CF_DIB`; the registered `PNG` format keeps GPUI's own reader working.
        set_bytes(&dib, CF_DIB)?;
        set_bytes(png, png_format)?;
        Ok(())
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn set_bytes(bytes: &[u8], format: u32) -> Result<()> {
        let global = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
        ensure!(!global.is_null(), "无法分配剪贴板内存");
        let pointer = unsafe { GlobalLock(global) };
        ensure!(!pointer.is_null(), "无法写入剪贴板内存");
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len()) };
        unsafe { GlobalUnlock(global) };
        ensure!(
            !unsafe { SetClipboardData(format, global) }.is_null(),
            "无法写入系统剪贴板"
        );
        Ok(())
    }

    /// Build a 32-bit bottom-up `BITMAPINFOHEADER` DIB from PNG pixels.
    fn png_to_dib(png: &[u8]) -> Result<Vec<u8>> {
        let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .context("无法读取图片")?
            .into_rgba8();
        let width = i32::try_from(image.width()).context("图片过宽")?;
        let height = i32::try_from(image.height()).context("图片过高")?;
        let stride = (image.width() as usize)
            .checked_mul(4)
            .context("图片过大")?;
        let pixels = stride
            .checked_mul(image.height() as usize)
            .context("图片过大")?;
        let mut dib = Vec::with_capacity(40 + pixels);
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&width.to_le_bytes());
        dib.extend_from_slice(&height.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&(pixels as u32).to_le_bytes());
        dib.extend_from_slice(&[0; 16]);
        let raw = image.as_raw();
        for row in raw.chunks_exact(stride).rev() {
            for pixel in row.as_chunks::<4>().0 {
                dib.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        Ok(dib)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use anyhow::{Result, bail};

    pub(super) fn write_png(_png: &[u8]) -> Result<()> {
        bail!("当前平台暂不支持复制图片")
    }
}
