//! PDF files, one page at a time.
use super::{Shown, worker::Book};
use crate::state::{State, sentence};
use eframe::egui::{ColorImage, TextureHandle, TextureOptions, Vec2, vec2};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{DecryptionError, LoadPdfError, Pdf},
    render,
    vello_cpu::color::palette::css::WHITE,
};
use std::sync::Arc;

/// The longest side of a drawn page, for very long ones.
const MOST: f32 = 6000.0;

pub struct Pages {
    book: Arc<Book>,
    /// How high each page is, for a width of 1.
    heights: Vec<f32>,
    /// From 0.
    pub page: usize,
    pub count: usize,
    pub texture: Option<TextureHandle>,
    /// The page and the width in pixels that the texture shows, or that failed.
    have: Option<(usize, usize)>,
    busy: bool,
    pub error: Option<String>,
}

impl Pages {
    pub fn new((book, heights): (Book, Vec<f32>)) -> Self {
        Self {
            book: Arc::new(book),
            page: 0,
            count: heights.len(),
            heights,
            texture: None,
            have: None,
            busy: false,
            error: None,
        }
    }

    pub fn turn_by(&mut self, by: isize) {
        self.page = self.page.saturating_add_signed(by).min(self.count - 1);
    }

    /// How large the page is at this width.
    pub fn size(&self, width: f32) -> Vec2 {
        vec2(width, width * self.heights[self.page])
    }
    /// The texture shows the page that is wanted, even if not as sharp as it could be.
    pub fn is_current(&self) -> bool {
        self.have.is_some_and(|(page, _)| page == self.page)
    }
}

// For the helper

pub fn open(bytes: Vec<u8>) -> Result<Pdf, String> {
    let pdf = Pdf::new(bytes).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            "this PDF is protected with a password"
        }
        LoadPdfError::Decryption(_) => "this PDF is protected in a way that is not known",
        LoadPdfError::Invalid => "the PDF is damaged",
    })?;
    match pdf.pages().is_empty() {
        true => Err("the PDF has no pages".into()),
        false => Ok(pdf),
    }
}

pub fn heights(pdf: &Pdf) -> Vec<f32> {
    let one = |(w, h): (f32, f32)| if w > 0.0 && h > 0.0 { h / w } else { 1.0 };
    let pages = pdf.pages().iter();
    pages.map(|p| one(p.render_dimensions())).collect()
}

/// Draws one page this many pixels wide.
pub fn draw(pdf: &Pdf, page: usize, width: usize) -> Result<ColorImage, String> {
    let page = pdf.pages().get(page).ok_or("there is no such page")?;
    let (w, h) = page.render_dimensions();
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
        return Err("the page has no size".into());
    }
    let scale = (width as f32 / w).min(MOST / w.max(h));
    let how = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let (cache, reading) = (RenderCache::new(), InterpreterSettings::default());
    let map = render(page, &cache, &reading, &RenderSettings::default(), &how);
    let size = [map.width().into(), map.height().into()];
    if size.contains(&0) {
        return Err("the page has no size".into());
    }
    let pixels = map.data_as_u8_slice();
    Ok(ColorImage::from_rgba_premultiplied(size, pixels))
}

impl State {
    /// Draws the page that is wanted, one after the other.
    pub(super) fn draw_page(&mut self, width: usize) {
        let Some(p) = &mut self.peek else { return };
        let ticket = p.ticket;
        let Shown::Pages(d) = &mut p.shown else {
            return;
        };
        let want = (d.page, width);
        if d.busy || d.have == Some(want) {
            return;
        }
        d.busy = true;
        let book = d.book.clone();
        let work = self.tasks.run(async move {
            let r = book.draw(want.0, want.1).await;
            move |s: &mut Self| {
                let ctx = s.tasks.context().clone();
                let Some(p) = s.peek_for(ticket) else { return };
                let Shown::Pages(d) = &mut p.shown else {
                    return;
                };
                (d.busy, d.have, d.error) = (false, Some(want), None);
                match r {
                    Ok(i) => {
                        let new = ctx.load_texture("page", i, TextureOptions::LINEAR);
                        d.texture = Some(new);
                    }
                    Err(e) => (d.texture, d.error) = (None, Some(sentence(&e))),
                }
            }
        });
        // Closing the preview ends the helper, whatever it is busy with.
        p.work = Some(work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pages: one upright with a red square at the top left, one lying down.
    pub fn sample() -> Vec<u8> {
        let objects = [
            "<</Type/Catalog/Pages 2 0 R>>",
            "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>",
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 5 0 R>>",
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]>>",
            "<</Length 31>>stream\n1 0 0 rg 0 200 100 100 re f     \nendstream",
        ];
        let mut out = "%PDF-1.4\n".to_owned();
        let mut at = vec![];
        for (i, o) in objects.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let start = out.len();
        out += "xref\n0 6\n0000000000 65535 f \n";
        at.iter()
            .for_each(|n| out += &format!("{n:010} 00000 n \n"));
        out += &format!("trailer<</Size 6/Root 1 0 R>>\nstartxref\n{start}\n%%EOF");
        out.into_bytes()
    }

    #[test]
    fn pages_are_drawn_the_right_way_up() {
        let pdf = open(sample()).unwrap();
        assert_eq!(heights(&pdf), [1.5, 200.0 / 300.0]);
        let i = draw(&pdf, 0, 400).unwrap();
        assert_eq!(i.resolution(), [400, 600]);
        use eframe::egui::Color32;
        assert_eq!(i[(50, 50)], Color32::RED);
        assert_eq!(i[(350, 50)], Color32::WHITE);
        assert_eq!(i[(50, 550)], Color32::WHITE);
        assert!(draw(&pdf, 2, 400).is_err());
    }

    #[test]
    fn damaged_files_say_so() {
        assert!(open(b"no pdf".to_vec()).is_err());
        let whole = sample();
        for n in 0..whole.len() {
            if let Ok(pdf) = open(whole[..n].to_vec()) {
                let _ = draw(&pdf, 0, 40);
            }
        }
    }
}
