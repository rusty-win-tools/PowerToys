use crate::engine::{Format, MAX_SIDE, Settings, Size};
use pulse_ui::{Palette, egui::*, small};

pub const TITLE: &str = "Convert images";
pub const PICKER: &str = "Still images";
pub const ICON: &str = "\u{eb9f}";
pub const DROP: &str = "Drop images here";
pub const INPUTS: &str = "PNG, JPEG, WebP, BMP, TIFF and still GIF";
pub const HELP: &[(&str, &str)] = &[
    (
        "Choose a format",
        "PNG and WebP use lossless compression. TIFF is useful for other desktop tools. JPEG trades detail for size; higher quality normally means a larger file. BMP is uncompressed.",
    ),
    (
        "Size and orientation",
        "The converter applies EXIF orientation before measuring. Set a maximum long edge or a width × height box in pixels. Images keep their aspect ratio and are never cropped or enlarged.",
    ),
    (
        "Transparency and color",
        "PNG, WebP and TIFF can keep alpha. For opaque copies choose white or black, including for JPEG and BMP. A checkerboard means transparent areas. The preview shows the source against the selected background, not JPEG artifacts. Output is 8 bits per channel; embedded profiles, GPS and other original metadata are not copied.",
    ),
    (
        "Limits",
        "Still images only. Animated PNG, GIF and WebP and multi-page TIFF are rejected. Each source is limited to 48 megapixels, 16,384 px per side, 256 MiB on disk and 256 MiB of decoded pixels. Cancel takes effect between codec operations.",
    ),
];

pub fn background(settings: &Settings, _: Palette) -> Option<Color32> {
    settings.matte().map(Color32::from_gray)
}

pub fn show(ui: &mut Ui, t: Palette, settings: &mut Settings) {
    ComboBox::from_id_salt("format")
        .width(ui.available_width())
        .selected_text(settings.format.label())
        .show_ui(ui, |ui| {
            for format in [
                Format::Png,
                Format::Jpeg,
                Format::WebP,
                Format::Bmp,
                Format::Tiff,
            ] {
                ui.selectable_value(&mut settings.format, format, format.label());
            }
        });
    match settings.format {
        Format::Png => {
            ui.checkbox(&mut settings.compress_png, "Stronger compression")
                .on_hover_text("Spend more time compressing the PNG without losing detail.");
        }
        Format::Jpeg => {
            ui.label(small(t, "JPEG quality"));
            ui.spacing_mut().slider_width = (ui.available_width() - 70.).max(80.);
            ui.add(Slider::new(&mut settings.quality, 1..=100));
        }
        Format::WebP => {
            ui.label(small(t, "Lossless WebP · still image"));
        }
        Format::Tiff => {
            ui.label(small(t, "Single page · uncompressed"));
        }
        Format::Bmp => {
            ui.label(small(t, "Uncompressed · opaque RGB"));
        }
    }
    ui.separator();
    ui.label(small(t, "Dimensions"));
    ComboBox::from_id_salt("size")
        .width(ui.available_width())
        .selected_text(settings.size.label())
        .show_ui(ui, |ui| {
            for size in [Size::Original, Size::Edge, Size::Box] {
                ui.selectable_value(&mut settings.size, size, size.label());
            }
        });
    if settings.size != Size::Original {
        let pixels = |n| DragValue::new(n).speed(4).range(1..=MAX_SIDE).suffix(" px");
        ui.horizontal(|ui| {
            if settings.size == Size::Box {
                ui.add(pixels(&mut settings.width))
                    .on_hover_text("Maximum width");
                ui.label("×");
                ui.add(pixels(&mut settings.height))
                    .on_hover_text("Maximum height");
            } else {
                ui.label("Maximum");
                ui.add(pixels(&mut settings.width))
                    .on_hover_text("Maximum long edge");
            }
        });
        ui.label(small(t, "Keep aspect ratio · shrink only"));
    }
    ui.separator();
    if settings.format.supports_alpha() {
        ui.checkbox(&mut settings.keep_alpha, "Keep transparency");
    }
    if settings.matte().is_some() {
        ui.label(small(t, "Fill transparent areas"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut settings.black, false, "White");
            ui.selectable_value(&mut settings.black, true, "Black");
        });
    }
    ui.label(small(t, "8-bit channels · EXIF orientation applied"));
}
