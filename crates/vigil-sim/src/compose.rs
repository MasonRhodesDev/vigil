use vigil_core::{Rect, scene_to_panel};

use crate::draw::{GLYPH, draw_text};
use crate::outputs::{OutputSpec, Outputs, VirtualOutput};
use crate::{HEIGHT, WIDTH, board};

const MARGIN: u32 = 24;
const BEZEL: u32 = 2;
const LINE: u32 = 11;
const LABEL_LINES: u32 = 3;
const AVERAGE_ONE: u32 = 1 << 24;

const STAGE: u32 = 0x00_080706;
const LABEL: u32 = 0x00_b7ada6;
const FOCUSED_LABEL: u32 = 0x00_ffb77a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Full,
    BesideBoard,
}

impl Stage {
    fn area(self) -> Rect {
        match self {
            Self::Full => Rect::new(0, 0, WIDTH, HEIGHT),
            Self::BesideBoard => Rect::new(board::WIDTH, 0, WIDTH - board::WIDTH, HEIGHT),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub index: usize,
    pub scene: (f64, f64),
}

pub fn arrange(specs: &[OutputSpec], stage: Stage) -> Vec<Rect> {
    let spans = |axis: fn((i32, i32)) -> i32| {
        let start = |spec: &OutputSpec| axis(spec.position);
        let end = |spec: &OutputSpec| axis(spec.position) + axis(spec.logical());
        let low = specs.iter().map(start).min().unwrap_or(0);
        let high = specs.iter().map(end).max().unwrap_or(0);
        (low, f64::from((high - low).max(1)))
    };
    let (left, width) = spans(|(x, _)| x);
    let (top, height) = spans(|(_, y)| y);
    let alone = specs.len() == 1;
    let area = stage.area();
    let room = if alone {
        area
    } else {
        Rect::new(
            area.x + MARGIN,
            area.y + MARGIN,
            area.w - 2 * MARGIN,
            area.h - 2 * MARGIN - LINE * LABEL_LINES,
        )
    };
    let fit = (f64::from(room.w) / width)
        .min(f64::from(room.h) / height)
        .min(1.0);
    let across = f64::from(room.x) + (f64::from(room.w) - width * fit) / 2.0;
    let down = f64::from(room.y) + (f64::from(room.h) - height * fit) / 2.0;
    let edge = |start: f64, offset: i32| (start + f64::from(offset) * fit).round() as u32;
    let bezel = if alone { 0 } else { BEZEL };
    specs
        .iter()
        .map(|spec| {
            let (x, y) = (spec.position.0 - left, spec.position.1 - top);
            let (w, h) = spec.logical();
            let (from_x, to_x) = (edge(across, x), edge(across, x + w));
            let (from_y, to_y) = (edge(down, y), edge(down, y + h));
            Rect::new(
                from_x + bezel,
                from_y + bezel,
                to_x - from_x - 2 * bezel,
                to_y - from_y - 2 * bezel,
            )
        })
        .collect()
}

pub fn locate(specs: &[OutputSpec], stage: Stage, (x, y): (f64, f64)) -> Option<Hit> {
    let areas = arrange(specs, stage);
    let index = areas.iter().position(|area| {
        (f64::from(area.x)..f64::from(area.right())).contains(&x)
            && (f64::from(area.y)..f64::from(area.bottom())).contains(&y)
    })?;
    let area = areas[index];
    let (width, height) = specs[index].scene();
    Some(Hit {
        index,
        scene: (
            (x - f64::from(area.x)) * f64::from(width) / f64::from(area.w),
            (y - f64::from(area.y)) * f64::from(height) / f64::from(area.h),
        ),
    })
}

pub fn compose(canvas: &mut [u32], outputs: &Outputs, stage: Stage) {
    canvas.fill(STAGE);
    let connected = outputs.connected();
    if connected.is_empty() {
        let area = stage.area();
        let text = "NO OUTPUTS";
        let width = text.len() as u32 * GLYPH * 2;
        let at = (area.x + (area.w - width) / 2, area.h / 2);
        draw_text(canvas, at, text, LABEL, 2);
        return;
    }
    let areas = arrange(&outputs.specs(), stage);
    for (index, (output, area)) in connected.iter().zip(&areas).enumerate() {
        blit(canvas, *area, output);
        if connected.len() > 1 {
            let focused = outputs.focused() == Some(index);
            let origin = outputs.origin() == Some(index);
            draw_label(canvas, *area, &output.spec, origin, focused);
        }
    }
}

fn draw_label(canvas: &mut [u32], area: Rect, spec: &OutputSpec, origin: bool, focused: bool) {
    let mut words = vec![
        spec.connector.to_owned(),
        format!("{}x{}", spec.panel.0, spec.panel.1),
        format!("{:.2}x", spec.scale),
        format!("{}deg", u32::from(spec.transform) * 90),
    ];
    words.extend(origin.then(|| "ORIGIN".to_owned()));
    words.extend(focused.then(|| "FOCUS".to_owned()));
    let columns = (area.w / GLYPH) as usize;
    let mut lines: Vec<String> = Vec::new();
    for word in words {
        match lines.last_mut() {
            Some(line) if line.len() + 1 + word.len() <= columns => {
                line.push(' ');
                line.push_str(&word);
            }
            _ => lines.push(word),
        }
    }
    let color = if focused { FOCUSED_LABEL } else { LABEL };
    for (row, line) in (0..).zip(&lines) {
        let at = (area.x, area.bottom() + BEZEL * 3 + row * LINE);
        draw_text(canvas, at, line, color, 1);
    }
}

fn blit(canvas: &mut [u32], area: Rect, output: &VirtualOutput) {
    let transform = output.spec.transform;
    let (width, height) = (area.w as usize, area.h as usize);
    let turned = if transform % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    };
    let panel = reduce(&output.pixels, output.spec.panel, turned);
    let (rows, _) = canvas.as_chunks_mut::<{ WIDTH as usize }>();
    for (y, row) in rows[area.y as usize..][..height].iter_mut().enumerate() {
        for (x, out) in row[area.x as usize..][..width].iter_mut().enumerate() {
            let (panel_x, panel_y) = scene_to_panel(transform, width, height, x, y);
            *out = panel[panel_y * turned.0 + panel_x];
        }
    }
}

fn reduce(panel: &[u8], (width, height): (u32, u32), target: (usize, usize)) -> Vec<u32> {
    let (width, height) = (width as usize, height as usize);
    let xrgb = |[blue, green, red, _]: [u8; 4]| u32::from_be_bytes([0, red, green, blue]);
    if target == (width, height) {
        return panel.as_chunks::<4>().0.iter().copied().map(xrgb).collect();
    }
    let columns = spans(width, target.0);
    let mut reduced = Vec::with_capacity(target.0 * target.1);
    let mut sums = vec![0_u16; width * 4];
    for (top, bottom) in spans(height, target.1) {
        sums.fill(0);
        for row in panel[top * width * 4..bottom * width * 4].chunks_exact(width * 4) {
            for (sum, byte) in sums.iter_mut().zip(row) {
                *sum = sum.wrapping_add(u16::from(*byte));
            }
        }
        let sums = sums.as_chunks::<4>().0;
        reduced.extend(columns.iter().map(|&(left, right)| {
            let count = ((right - left) * (bottom - top)) as u32;
            let inverse = u64::from(AVERAGE_ONE / count + 1);
            let mut total = [0_u32; 4];
            for sum in &sums[left..right] {
                for (total, sum) in total.iter_mut().zip(sum) {
                    *total = total.wrapping_add(u32::from(*sum));
                }
            }
            xrgb(total.map(|total| {
                (u64::from(total + count / 2) * inverse / u64::from(AVERAGE_ONE)) as u8
            }))
        }));
    }
    reduced
}

fn spans(source: usize, target: usize) -> Vec<(usize, usize)> {
    (0..target)
        .map(|at| {
            let start = at * source / target;
            (start, ((at + 1) * source / target).max(start + 1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_averages_every_pixel_once() {
        let (width, height) = (61_usize, 37_usize);
        let level = |x: usize, y: usize, channel: usize| (x * 7 + y * 13 + channel * 91) % 256;
        let panel: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [0, 1, 2, 3].map(|c| level(x, y, c) as u8)))
            .collect();
        for target in [(61, 37), (60, 37), (30, 18), (17, 5), (1, 1)] {
            let reduced = reduce(&panel, (width as u32, height as u32), target);
            assert_eq!(reduced.len(), target.0 * target.1);
            for (at, got) in reduced.iter().enumerate() {
                let (left, top) = (at % target.0, at / target.0);
                let columns = left * width / target.0..(left + 1) * width / target.0;
                let rows = top * height / target.1..(top + 1) * height / target.1;
                let count = columns.len() * rows.len();
                for (channel, shift) in [(0, 0), (1, 8), (2, 16)] {
                    let sum: usize = rows
                        .clone()
                        .flat_map(|y| columns.clone().map(move |x| (x, y)))
                        .map(|(x, y)| level(x, y, channel))
                        .sum();
                    let want = (sum + count / 2) / count;
                    let got = (got >> shift & 0xff) as usize;
                    assert_eq!(got, want, "pixel {at} channel {channel} at {target:?}");
                }
            }
        }
    }
}
