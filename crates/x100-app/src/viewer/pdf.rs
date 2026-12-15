use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::picture::Picture;

const RENDER_SCALE: f32 = 1.5;

pub fn pages(name: &str, bytes: Vec<u8>) -> Result<Vec<Picture>, String> {
    let pdf = Pdf::new(bytes).map_err(|e| format!("could not read {name} as a PDF: {e:?}"))?;
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();
    let pixmap = PixmapSettings {
        x_scale: RENDER_SCALE,
        y_scale: RENDER_SCALE,
        bg_color: WHITE,
    };
    pdf.pages()
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let drawn = hayro::render(page, &cache, &settings, &RenderSettings::default(), &pixmap);
            let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
            let rgba = drawn.data_as_u8_slice().to_vec();
            Picture::from_rgba(name.to_owned(), width, height, rgba)
                .ok_or_else(|| format!("page {} of {name} has no pixels", i + 1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const SAMPLE: &[u8] = include_bytes!("../../tests/data/sample.pdf");

    #[test]
    fn a_pdf_gives_its_page_count_and_a_first_page_that_is_not_blank() {
        let drawn = pages("sample.pdf", SAMPLE.to_vec()).unwrap();
        assert_eq!(drawn.len(), 2);
        let first = &drawn[0];
        assert!(first.width > 100 && first.height > 100);
        let frame = first.image.as_bytes(0).unwrap();
        let ink = frame
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] < 200 || p[1] < 200 || p[2] < 200)
            .count();
        assert!(
            ink > 200,
            "text, a drawing and an image put ink on the page: {ink}"
        );
        let coloured = frame
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].abs_diff(p[2]) > 80)
            .count();
        assert!(
            coloured > 50,
            "the drawing and the image are in colour: {coloured}"
        );
        assert!(pages("x.pdf", b"%PDF-1.4 broken".to_vec()).is_err());
    }
}
