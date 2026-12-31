use font8x8::{BASIC_FONTS, UnicodeFonts};
use vigil_core::Rect;

use crate::{HEIGHT, WIDTH};

pub const GLYPH: u32 = 9;

pub fn fill_rect(canvas: &mut [u32], rect: Rect, color: u32) {
    let rect = rect.clipped(WIDTH, HEIGHT);
    for row in rect.y..rect.bottom() {
        let start = (row * WIDTH + rect.x) as usize;
        canvas[start..start + rect.w as usize].fill(color);
    }
}

pub fn draw_text(canvas: &mut [u32], (x, y): (u32, u32), text: &str, color: u32, scale: u32) {
    for (column, ch) in (0..).zip(text.chars()) {
        let Some(glyph) = BASIC_FONTS.get(ch) else {
            continue;
        };
        let left = x + column * GLYPH * scale;
        for (row, bits) in (0..).zip(glyph) {
            for bit in (0..8).filter(|bit| bits & (1 << bit) != 0) {
                let dot = Rect::new(left + bit * scale, y + row * scale, scale, scale);
                fill_rect(canvas, dot, color);
            }
        }
    }
}
