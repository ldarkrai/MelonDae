use image::RgbaImage;
use melondae_core::Adjustments;

pub fn apply_adjustments(pixels: &mut RgbaImage, values: Adjustments) {
    if values.brightness != 0 || values.contrast != 0 || values.saturation != 0 {
        let brightness = f32::from(values.brightness) / 200.0;
        let contrast = (f32::from(values.contrast) / 100.0).exp2();
        let saturation = 1.0 + f32::from(values.saturation) / 100.0;
        for pixel in pixels.pixels_mut().filter(|p| p[3] != 0) {
            let [r, g, b, _] = pixel.0.map(|value| f32::from(value) / 255.0);
            let values = [r, g, b].map(|value| ((value + brightness) - 0.5) * contrast + 0.5);
            let luma = 0.2126 * values[0] + 0.7152 * values[1] + 0.0722 * values[2];
            for (output, value) in pixel.0[..3].iter_mut().zip(values) {
                *output = to_byte(luma + (value - luma) * saturation);
            }
        }
    }
    if values.sharpness > 0 {
        sharpen(pixels, f32::from(values.sharpness) * 0.015);
    }
}

fn sharpen(pixels: &mut RgbaImage, strength: f32) {
    const KERNEL: [(i64, i64, u32); 9] = [
        (-1, -1, 1),
        (0, -1, 2),
        (1, -1, 1),
        (-1, 0, 2),
        (0, 0, 4),
        (1, 0, 2),
        (-1, 1, 1),
        (0, 1, 2),
        (1, 1, 1),
    ];
    let original = pixels.clone();
    for (x, y, output) in pixels.enumerate_pixels_mut() {
        if output[3] == 0 {
            continue;
        }
        let mut weighted_rgb = [0u32; 3];
        let mut weighted_alpha = 0;
        for (dx, dy, weight) in KERNEL {
            let sample_x = (i64::from(x) + dx).clamp(0, i64::from(original.width()) - 1) as u32;
            let sample_y = (i64::from(y) + dy).clamp(0, i64::from(original.height()) - 1) as u32;
            let p = original.get_pixel(sample_x, sample_y);
            let alpha = weight * u32::from(p[3]);
            weighted_alpha += alpha;
            for (sum, value) in weighted_rgb.iter_mut().zip(p.0) {
                *sum += alpha * u32::from(value);
            }
        }
        for (value, blur) in output.0[..3].iter_mut().zip(weighted_rgb) {
            let original = f32::from(*value);
            let blurred = blur as f32 / weighted_alpha as f32;
            *value = (original + strength * (original - blurred))
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    count: u32,
    sums: [u32; 3],
}

pub fn dominant_colors(pixels: &RgbaImage) -> Vec<[u8; 3]> {
    let mut bins = vec![Bucket::default(); 32 * 32 * 32];
    let step = ((f64::from(pixels.width()) * f64::from(pixels.height()) / 65_536.0)
        .sqrt()
        .ceil() as usize)
        .max(1);
    for y in (0..pixels.height()).step_by(step) {
        for x in (0..pixels.width()).step_by(step) {
            let [r, g, b, alpha] = pixels.get_pixel(x, y).0;
            if alpha < 128 {
                continue;
            }
            let index =
                (usize::from(r >> 3) << 10) | (usize::from(g >> 3) << 5) | usize::from(b >> 3);
            let bin = &mut bins[index];
            bin.count += 1;
            for (sum, value) in bin.sums.iter_mut().zip([r, g, b]) {
                *sum += u32::from(value);
            }
        }
    }
    let mut ranked: Vec<_> = bins
        .into_iter()
        .enumerate()
        .filter(|(_, bin)| bin.count > 0)
        .collect();
    ranked.sort_unstable_by_key(|(index, bin)| (std::cmp::Reverse(bin.count), *index));
    ranked
        .iter()
        .take(5)
        .map(|(_, bin)| {
            bin.sums
                .map(|sum| ((sum + bin.count / 2) / bin.count) as u8)
        })
        .collect()
}
