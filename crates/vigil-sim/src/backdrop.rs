use std::cell::OnceCell;
use std::collections::HashMap;

type Size = (u32, u32);

const FULL: u16 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blend {
    frost: u16,
    wallpaper: u16,
}

impl Blend {
    pub const LOCKED: Self = Self {
        frost: FULL,
        wallpaper: FULL,
    };

    pub fn new(frost: f32, wallpaper: f32) -> Self {
        let level = |progress: f32| (progress.clamp(0.0, 1.0) * f32::from(FULL)).round() as u16;
        Self {
            frost: level(frost),
            wallpaper: level(wallpaper),
        }
    }

    fn weights(self) -> [u16; 3] {
        let full = u32::from(FULL);
        let clear = FULL - self.wallpaper;
        let blurred = (u32::from(self.frost) * u32::from(clear) + full / 2) / full;
        let blurred = blurred as u16;
        [clear - blurred, blurred, self.wallpaper]
    }
}

#[derive(Default)]
struct Backdrop {
    sharp: OnceCell<Vec<u8>>,
    blurred: OnceCell<Vec<u8>>,
    wallpaper: OnceCell<Vec<u8>>,
    blended: Vec<u8>,
    blend: Option<Blend>,
}

#[derive(Default)]
pub struct Backdrops(HashMap<Size, Backdrop>);

impl Backdrops {
    pub fn frame(&mut self, size: Size, blend: Blend) -> &[u8] {
        let backdrop = self.0.entry(size).or_default();
        let sharp = || backdrop.sharp.get_or_init(|| desktop(size));
        let blurred = || backdrop.blurred.get_or_init(|| blur(sharp(), size));
        let wallpaper = || backdrop.wallpaper.get_or_init(|| lock_wallpaper(size));
        match blend.weights() {
            [FULL, _, _] => sharp(),
            [_, FULL, _] => blurred(),
            [_, _, FULL] => wallpaper(),
            weights => {
                if backdrop.blend != Some(blend) {
                    mix(
                        &mut backdrop.blended,
                        [sharp(), blurred(), wallpaper()],
                        weights,
                    );
                    backdrop.blend = Some(blend);
                }
                &backdrop.blended
            }
        }
    }
}

fn mix(out: &mut Vec<u8>, [sharp, blurred, wallpaper]: [&[u8]; 3], weights: [u16; 3]) {
    out.resize(sharp.len(), 0);
    for (((out, sharp), blurred), wallpaper) in
        out.iter_mut().zip(sharp).zip(blurred).zip(wallpaper)
    {
        let sum = u16::from(*sharp)
            .wrapping_mul(weights[0])
            .wrapping_add(u16::from(*blurred).wrapping_mul(weights[1]))
            .wrapping_add(u16::from(*wallpaper).wrapping_mul(weights[2]))
            .wrapping_add(FULL / 2);
        *out = (sum / FULL) as u8;
    }
}

fn desktop((width, height): Size) -> Vec<u8> {
    let mut rgba = vec![0_u8; (width * height * 4) as usize];
    let mut pixels = rgba.as_chunks_mut::<4>().0.iter_mut();
    for y in 0..height {
        for (x, pixel) in (0..width).zip(&mut pixels) {
            *pixel = [
                (38 + x * 34 / width) as u8,
                (52 + y * 42 / height) as u8,
                (76 + (x + y) * 44 / (width + height)) as u8,
                255,
            ];
        }
    }
    for ((left, top, right, bottom), color) in [
        ((0, 0, 1280, 32), [24, 27, 36, 255]),
        ((90, 105, 810, 575), [238, 235, 226, 255]),
        ((850, 150, 1180, 540), [35, 39, 52, 255]),
        ((120, 140, 780, 184), [66, 91, 135, 255]),
    ] {
        let across = |x: u32| (x * width / 1280) as usize;
        let down = |y: u32| (y * height / 800) as usize;
        for row in down(top)..down(bottom) {
            let row = &mut rgba[row * width as usize * 4..][..width as usize * 4];
            row.as_chunks_mut::<4>().0[across(left)..across(right)].fill(color);
        }
    }
    rgba
}

fn blur(rgba: &[u8], (width, height): Size) -> Vec<u8> {
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .expect("simulator desktop dimensions");
    let small = image::imageops::resize(
        &image,
        (width / 16).max(1),
        (height / 16).max(1),
        image::imageops::FilterType::Triangle,
    );
    image::imageops::resize(
        &small,
        width,
        height,
        image::imageops::FilterType::CatmullRom,
    )
    .into_raw()
}

fn lock_wallpaper((width, height): Size) -> Vec<u8> {
    let row: Vec<u8> = (0..width)
        .flat_map(|x| {
            let glow = ((x as f32 / width as f32 * std::f32::consts::PI).sin() * 30.0) as u8;
            [18 + glow / 3, 28 + glow / 2, 44 + glow, 255]
        })
        .collect();
    row.repeat(height as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARP: [u8; 8] = [0, 10, 20, 255, 255, 0, 128, 255];
    const BLURRED: [u8; 8] = [100, 110, 120, 255, 0, 255, 127, 255];
    const WALLPAPER: [u8; 8] = [200, 210, 220, 255, 1, 254, 3, 255];

    fn blended(frost: f32, wallpaper: f32) -> Vec<u8> {
        let mut out = Vec::new();
        let weights = Blend::new(frost, wallpaper).weights();
        mix(&mut out, [&SHARP, &BLURRED, &WALLPAPER], weights);
        out
    }

    #[test]
    fn warning_blend_has_exact_endpoints() {
        assert_eq!(blended(0.0, 0.0), SHARP);
        assert_eq!(blended(1.0, 0.0), BLURRED);
        for frost in [0.0, 0.3, 1.0] {
            assert_eq!(blended(frost, 1.0), WALLPAPER);
        }
    }

    #[test]
    fn warning_blend_stays_within_two_levels_of_the_ramp_it_stands_for() {
        for (frost, wallpaper) in [(0.25, 0.0), (0.5, 0.0), (1.0, 0.4), (0.6, 0.7), (0.0, 0.9)] {
            let got = blended(frost, wallpaper);
            for (at, got) in got.into_iter().enumerate() {
                let [sharp, blurred, solid] =
                    [SHARP, BLURRED, WALLPAPER].map(|layer| f32::from(layer[at]));
                let frosted = sharp + (blurred - sharp) * frost;
                let want = frosted + (solid - frosted) * wallpaper;
                assert!(
                    (f32::from(got) - want).abs() <= 2.0,
                    "byte {at} at frost {frost}, wallpaper {wallpaper}: {got}, want {want}"
                );
            }
        }
    }

    #[test]
    fn each_size_gets_its_own_opaque_backdrop_and_a_locked_one_is_the_wallpaper() {
        let mut backdrops = Backdrops::default();
        for size in [(128, 80), (108, 192)] {
            let steps =
                [(0.0, 0.0), (1.0, 0.0), (1.0, 0.5), (1.0, 1.0)].map(|(frost, wallpaper)| {
                    backdrops.frame(size, Blend::new(frost, wallpaper)).to_vec()
                });
            for (at, step) in steps.iter().enumerate() {
                assert_eq!(step.len(), (size.0 * size.1 * 4) as usize);
                assert!(step.iter().skip(3).step_by(4).all(|alpha| *alpha == 255));
                assert!(!steps[..at].contains(step), "step {at} repeats at {size:?}");
            }
            assert_eq!(backdrops.frame(size, Blend::LOCKED), steps[3]);
        }
    }
}
