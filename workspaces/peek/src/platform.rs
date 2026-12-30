use anyhow::{Result, ensure};
use pulse_ui::egui::ColorImage;
use std::path::{Path, PathBuf};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::{
        StorageFile,
        Streams::{Buffer, DataReader, InMemoryRandomAccessStream, InputStreamOptions},
    },
    Win32::{
        System::{Com::*, Ole::IOleWindow, Variant::VARIANT, WinRT::*},
        UI::{Shell::*, WindowsAndMessaging::IsWindowVisible},
    },
    core::{HSTRING, Interface},
};

pub struct Apartment;
impl Apartment {
    pub fn start() -> windows::core::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub fn selected(foreground: isize) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        for i in 0..windows.Count()? {
            let Ok(item) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(browser) = item.cast::<IWebBrowserApp>() else {
                continue;
            };
            if !browser.HWND().is_ok_and(|h| h.0 == foreground) {
                continue;
            }
            let service: IServiceProvider = item.cast()?;
            let shell: IShellBrowser = service.QueryService(&SID_STopLevelBrowser)?;
            let view = shell.QueryActiveShellView()?;
            if let Ok(hwnd) = view.cast::<IOleWindow>()?.GetWindow()
                && !IsWindowVisible(hwnd).as_bool()
            {
                continue;
            }
            let items = view.cast::<IFolderView2>()?.GetSelection(false)?;
            for index in 0..items.GetCount()?.min(256) {
                let Ok(path) = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH) else {
                    continue;
                };
                if !path.is_null() {
                    let value = path.to_string();
                    CoTaskMemFree(Some(path.as_ptr().cast()));
                    if let Ok(path) = value {
                        paths.push(PathBuf::from(path));
                    }
                }
            }
            break;
        }
    }
    ensure!(
        !paths.is_empty(),
        "Select files in the active File Explorer tab, or drag files into Peek."
    );
    Ok(paths)
}

pub struct Pdf {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    bytes: u64,
    document: PdfDocument,
}

pub fn pdf(
    path: &Path,
    index: u32,
    meta: &std::fs::Metadata,
    cache: &mut Option<Pdf>,
) -> Result<(ColorImage, u32, u32)> {
    let modified = meta.modified().ok();
    if cache.as_ref().is_none_or(|old| {
        old.path != path
            || old.bytes != meta.len()
            || modified.is_none()
            || old.modified != modified
    }) {
        *cache = None;
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
        *cache = Some(Pdf {
            path: path.to_owned(),
            bytes: meta.len(),
            modified,
            document: PdfDocument::LoadFromFileAsync(&file)?.get()?,
        });
    }
    let doc = &cache.as_ref().unwrap().document;
    let count = doc.PageCount()?;
    ensure!(count > 0, "This PDF has no pages.");
    let index = index.min(count - 1);
    let page = doc.GetPage(index)?;
    let size = page.Size()?;
    ensure!(
        size.Width.is_finite() && size.Height.is_finite() && size.Width > 0. && size.Height > 0.,
        "Invalid PDF page size."
    );
    let factor = 2200. / size.Width.max(size.Height);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(((size.Width * factor).round() as u32).max(1))?;
    options.SetDestinationHeight(((size.Height * factor).round() as u32).max(1))?;
    let stream = InMemoryRandomAccessStream::new()?;
    let render = page
        .RenderWithOptionsToStreamAsync(&stream, &options)?
        .get();
    page.Close()?;
    render?;
    let size = stream.Size()?;
    ensure!(
        (1..=32 << 20).contains(&size),
        "PDF page exceeds preview limits."
    );
    let size = size as u32;
    let data = stream
        .GetInputStreamAt(0)?
        .ReadAsync(&Buffer::Create(size)?, size, InputStreamOptions::None)?
        .get()?;
    let reader = DataReader::FromBuffer(&data)?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok((crate::formats::raster(&bytes, None)?.0, index, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn winrt_renders_the_requested_pdf_page() {
        use std::fmt::Write;
        let _apartment = Apartment::start().unwrap();
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 100 200] >>",
            "<< /Type /Page /Parent 2 0 R /Resources << >> /MediaBox [0 0 200 100] >>",
        ];
        let mut doc = "%PDF-1.4\n".to_owned();
        let mut xref = "xref\n0 5\n0000000000 65535 f \n".to_owned();
        for (i, obj) in objects.iter().enumerate() {
            writeln!(xref, "{:010} 00000 n ", doc.len()).unwrap();
            writeln!(doc, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
        }
        let offset = doc.len();
        writeln!(
            doc,
            "{xref}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
        )
        .unwrap();
        let path = std::env::temp_dir().join(format!(
            "peek-{}-{}.pdf",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        std::fs::write(&path, doc).unwrap();
        let mut cache = None;
        let meta = std::fs::metadata(&path).unwrap();
        let first = pdf(&path, 0, &meta, &mut cache);
        let second = pdf(&path, 1, &meta, &mut cache);
        drop(cache);
        std::fs::remove_file(path).unwrap();
        let (image, page, count) = first.unwrap();
        assert_eq!((page, count), (0, 2));
        assert!(image.size[0] < image.size[1]);
        let (image, page, count) = second.unwrap();
        assert_eq!((page, count), (1, 2));
        assert!(image.size[0] > image.size[1]);
    }
}
