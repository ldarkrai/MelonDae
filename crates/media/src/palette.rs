use image::RgbaImage;

use crate::{Dither, GifOptions};

const BINS: usize = 32 * 32 * 32;

const BAYER: [[i16; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[derive(Clone, Copy, Default)]
struct Bin {
    count: u32,
    sums: [u32; 3],
}

impl Bin {
    fn color(self) -> [u8; 3] {
        self.sums.map(|sum| (sum.div_ceil(self.count)) as u8)
    }
}

pub struct Histogram {
    bins: Vec<Bin>,
}

impl Histogram {
    pub fn new() -> Self {
        Self {
            bins: vec![Bin::default(); BINS],
        }
    }

    pub fn add(&mut self, pixels: &RgbaImage, options: GifOptions) {
        const SAMPLE_PER_FRAME: f64 = 1024.0;
        let step = ((f64::from(pixels.width()) * f64::from(pixels.height()) / SAMPLE_PER_FRAME)
            .sqrt()
            .ceil() as usize)
            .max(1);
        for y in (0..pixels.height()).step_by(step) {
            for x in (0..pixels.width()).step_by(step) {
                if let Some(rgb) = visible_rgb(pixels.get_pixel(x, y).0, options) {
                    let bucket = &mut self.bins[index(rgb)];
                    bucket.count += 1;
                    for (sum, channel) in bucket.sums.iter_mut().zip(rgb) {
                        *sum += u32::from(channel);
                    }
                }
            }
        }
    }

    pub fn palette(self, limit: u16, border: Option<[u8; 3]>, transparency: bool) -> Palette {
        let visible = usize::from(limit) - usize::from(transparency);
        let bins = self
            .bins
            .into_iter()
            .filter(|bin| bin.count > 0)
            .collect::<Vec<_>>();
        let mut boxes = vec![bins];
        while boxes.len() < visible - usize::from(border.is_some()) {
            let Some((at, _, channel)) = boxes
                .iter()
                .enumerate()
                .filter(|(_, colors)| colors.len() > 1)
                .map(|(at, colors)| {
                    let (distance, channel) = longest_axis(colors);
                    let count: u64 = colors.iter().map(|bin| u64::from(bin.count)).sum();
                    (at, u64::from(distance) * count, channel)
                })
                .max_by_key(|&(_, weight, _)| weight)
            else {
                break;
            };
            let entries = &mut boxes[at];
            entries.sort_unstable_by_key(|bin| bin.color()[channel]);
            let sum: u64 = entries.iter().map(|bin| u64::from(bin.count)).sum();
            let mut count = 0;
            let cut = entries
                .iter()
                .position(|bin| {
                    count += u64::from(bin.count);
                    count >= sum.div_ceil(2)
                })
                .map_or(1, |cut| (cut + 1).min(entries.len() - 1));
            let second = entries.split_off(cut);
            boxes.push(second);
        }
        let transparent_index = transparency.then_some(0);
        let mut colors = Vec::new();
        if transparency {
            colors.push([0; 3]);
        }
        let border_index = border.map(|rgb| {
            let index = colors.len() as u8;
            colors.push(rgb);
            (index, rgb)
        });
        for region in boxes.iter().filter(|region| !region.is_empty()) {
            let mut count = 0u64;
            let mut sums = [0u64; 3];
            for bin in region {
                count += u64::from(bin.count);
                for (sum, sample) in sums.iter_mut().zip(bin.sums) {
                    *sum += u64::from(sample);
                }
            }
            colors.push(sums.map(|sum| ((sum + count / 2) / count) as u8));
        }
        if colors.len() <= usize::from(transparency) {
            colors.push([0; 3]);
        }
        let table = (0..BINS)
            .map(|bin| {
                let rgb = [((bin >> 10) & 31), ((bin >> 5) & 31), (bin & 31)]
                    .map(|value| (value * 8 + 4) as u8);
                colors
                    .iter()
                    .enumerate()
                    .skip(usize::from(transparency))
                    .min_by_key(|(_, color)| {
                        rgb.iter()
                            .zip(*color)
                            .map(|(x, y)| (i32::from(*x) - i32::from(*y)).pow(2))
                            .sum::<i32>()
                    })
                    .map_or(0, |(ind, _)| ind as u8)
            })
            .collect();
        Palette {
            colors,
            border_index,
            transparent_index,
            table,
        }
    }
}

fn longest_axis(region: &[Bin]) -> (u8, usize) {
    let mut min = [255u8; 3];
    let mut max = [0u8; 3];
    for bin in region {
        for (i, value) in bin.color().into_iter().enumerate() {
            min[i] = min[i].min(value);
            max[i] = max[i].max(value);
        }
    }
    (0..3)
        .map(|i| (max[i] - min[i], i))
        .max()
        .unwrap_or_default()
}

pub fn visible_rgb([r, g, b, a]: [u8; 4], options: GifOptions) -> Option<[u8; 3]> {
    if let Some(background) = options.background {
        let alpha = u16::from(a);
        return Some(std::array::from_fn(|i| {
            ((u16::from([r, g, b][i]) * alpha + u16::from(background[i]) * (255 - alpha) + 127)
                / 255) as u8
        }));
    }
    (a >= options.alpha_threshold.max(1)).then_some([r, g, b])
}

fn index([r, g, b]: [u8; 3]) -> usize {
    (usize::from(r >> 3) << 10) | (usize::from(g >> 3) << 5) | usize::from(b >> 3)
}

pub struct Palette {
    colors: Vec<[u8; 3]>,
    border_index: Option<(u8, [u8; 3])>,
    pub transparent_index: Option<u8>,
    table: Vec<u8>,
}

impl Palette {
    pub fn color_count(&self) -> u16 {
        self.colors.len() as u16
    }

    pub fn rgb(&self) -> Vec<u8> {
        self.colors.iter().flatten().copied().collect()
    }

    pub fn index_frame(&self, pixels: &RgbaImage, options: GifOptions) -> Vec<u8> {
        let mut indices = Vec::with_capacity(pixels.as_raw().len() / 4);
        let diffuse = options.dither == Dither::Diffusion;
        let row = if diffuse {
            pixels.width() as usize + 2
        } else {
            0
        };
        let mut current = vec![[0i32; 3]; row];
        let mut next = vec![[0i32; 3]; row];
        for y in 0..pixels.height() {
            for x in 0..pixels.width() {
                let Some(rgb) = visible_rgb(pixels.get_pixel(x, y).0, options) else {
                    indices.push(self.transparent_index.unwrap_or_default());
                    continue;
                };
                if let Some((index, border)) = self.border_index
                    && rgb == border
                {
                    indices.push(index);
                    continue;
                }
                let at = x as usize + 1;
                let adjusted = match options.dither {
                    Dither::None => rgb,
                    Dither::Ordered => {
                        let amount = (BAYER[y as usize % 4][x as usize % 4] - 8) * 2;
                        rgb.map(|channel| (i16::from(channel) + amount).clamp(0, 255) as u8)
                    }
                    Dither::Diffusion => std::array::from_fn(|i| {
                        (i32::from(rgb[i]) + current[at][i] / 16).clamp(0, 255) as u8
                    }),
                };
                let index = self.table[index(adjusted)];
                indices.push(index);
                if diffuse {
                    for (i, (value, color)) in adjusted
                        .into_iter()
                        .zip(self.colors[usize::from(index)])
                        .enumerate()
                    {
                        let error = i32::from(value) - i32::from(color);
                        current[at + 1][i] += 7 * error;
                        next[at - 1][i] += 3 * error;
                        next[at][i] += 5 * error;
                        next[at + 1][i] += error;
                    }
                }
            }
            if diffuse {
                std::mem::swap(&mut current, &mut next);
                next.fill([0; 3]);
            }
        }
        indices
    }
}
