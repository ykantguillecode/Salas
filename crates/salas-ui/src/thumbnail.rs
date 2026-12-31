//! Miniatura PNG del mapa sin ventana ni GPU (`salas thumbnail`).

use std::path::Path;

use resvg::{tiny_skia, usvg};

use crate::ui::seqview::Document;
use crate::{formats, session};

/// Lado máximo: un `-s` desmesurado no debe agotar la memoria.
const MAX_SIZE: u32 = 4096;

/// Renderiza el mapa del primer documento de `input` como PNG cuadrado de `size` px.
/// Acepta .grsx y cualquier formato de `formats::openable_extensions()`.
pub fn thumbnail_png(input: &Path, size: u32) -> Result<Vec<u8>, String> {
    if !(1..=MAX_SIZE).contains(&size) {
        return Err(trf!(
            "The size must be between 1 and {MAX_SIZE}.",
            "El tamaño debe estar entre 1 y {MAX_SIZE}."
        ));
    }

    let empty = || {
        tr!(
            "There is no sequence to draw.",
            "No hay ninguna secuencia que dibujar."
        )
        .to_owned()
    };
    let document = if formats::lowercase_extension(input) == session::SESSION_EXTENSION {
        let loaded = session::load_session(input).map_err(|e| e.to_string())?;
        loaded
            .documents
            .into_iter()
            .next()
            .map(Document::from_stored)
    } else {
        formats::read_imported_path(input)
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .map(|imported| Document::from_import(imported, input.to_owned()))
    }
    .ok_or_else(empty)?;

    let svg =
        crate::ui::map_export::map_svg(&document.view, &document.derived).ok_or_else(empty)?;
    let tree = usvg::Tree::from_str(&svg, &crate::ui::map_export::svg_options())
        .map_err(|e| e.to_string())?;

    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or_else(empty)?;
    pixmap.fill(tiny_skia::Color::WHITE);
    // Encaja y centra el mapa en el cuadrado.
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / width.max(height);
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (size as f32 - width * scale) / 2.0,
        (size as f32 - height * scale) / 2.0,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str, text: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("salas-thumb-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    const GENBANK: &str = "LOCUS       thumb   12 bp    DNA     circular SYN 01-JAN-2020\nFEATURES             Location/Qualifiers\n     gene            1..9\n                     /label=abc\nORIGIN\n        1 atggaattct ag\n//\n";

    #[test]
    fn a_genbank_file_renders_a_non_empty_png() {
        let path = temp_file("map.gb", GENBANK);
        let png = thumbnail_png(&path, 128).unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert!(image.pixels().any(|p| p.0 != [255, 255, 255, 255]));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_png_is_the_requested_size() {
        let path = temp_file("size.gb", GENBANK);
        let png = thumbnail_png(&path, 256).unwrap();
        let image = image::load_from_memory(&png).unwrap();
        assert_eq!((image.width(), image.height()), (256, 256));
        assert!(thumbnail_png(&path, 0).is_err());
        assert!(thumbnail_png(&path, u32::MAX).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_unreadable_file_is_an_error_not_a_panic() {
        let path = temp_file("broken.grsx", "not a zip");
        assert!(thumbnail_png(&path, 64).is_err());
        assert!(thumbnail_png(Path::new("/nonexistent/x.gb"), 64).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
