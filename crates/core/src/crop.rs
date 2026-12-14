#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Dimensions {
    width: u32,
    height: u32,
}

impl Dimensions {
    pub const MAX_OUTPUT_SIDE: u32 = 2048;
    pub const MAX_OUTPUT_PIXELS: u64 = 4_000_000;

    pub const fn new(width: u32, height: u32) -> Option<Self> {
        if width > 0 && height > 0 {
            Some(Self { width, height })
        } else {
            None
        }
    }

    pub const fn width(self) -> u32 {
        self.width
    }

    pub const fn height(self) -> u32 {
        self.height
    }

    pub fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn aspect(self) -> f64 {
        f64::from(self.width) / f64::from(self.height)
    }

    pub fn custom(width: u32, height: u32) -> Option<Self> {
        Self::new(width, height).filter(|size| {
            width.max(height) <= Self::MAX_OUTPUT_SIDE && size.pixels() <= Self::MAX_OUTPUT_PIXELS
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Preset {
    #[default]
    Vertical,
    Horizontal,
    Square,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Vertical, Self::Horizontal, Self::Square];

    pub const fn dimensions(self) -> Dimensions {
        let (width, height) = match self {
            Self::Vertical => (225, 350),
            Self::Horizontal => (350, 225),
            Self::Square => (350, 350),
        };
        Dimensions { width, height }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CropPose {
    pub center_x: f64,
    pub center_y: f64,
    pub zoom: f64,
}

impl Default for CropPose {
    fn default() -> Self {
        Self {
            center_x: 0.5,
            center_y: 0.5,
            zoom: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl CropPose {
    pub const MAX_ZOOM: f64 = 32.0;

    pub fn is_valid(self) -> bool {
        (0.0..=1.0).contains(&self.center_x)
            && (0.0..=1.0).contains(&self.center_y)
            && (1.0..=Self::MAX_ZOOM).contains(&self.zoom)
    }

    pub fn rect(self, source: Dimensions, output: Dimensions) -> CropRect {
        let crop_zoom = finite_or(self.zoom, 1.0).clamp(1.0, Self::MAX_ZOOM);
        let width = f64::from(source.width);
        let height = f64::from(source.height);
        let ratio = output.aspect();
        let crop_width = width.min(height * ratio) / crop_zoom;
        let crop_height = height.min(width / ratio) / crop_zoom;
        let left = (finite_or(self.center_x, 0.5) * width - crop_width / 2.0)
            .clamp(0.0, width - crop_width);
        let top = (finite_or(self.center_y, 0.5) * height - crop_height / 2.0)
            .clamp(0.0, height - crop_height);
        CropRect {
            left,
            top,
            width: crop_width,
            height: crop_height,
        }
    }

    pub fn bounded(self, source: Dimensions, output: Dimensions) -> Self {
        let rect = self.rect(source, output);
        Self {
            center_x: (rect.left + rect.width / 2.0) / f64::from(source.width),
            center_y: (rect.top + rect.height / 2.0) / f64::from(source.height),
            zoom: finite_or(self.zoom, 1.0).clamp(1.0, Self::MAX_ZOOM),
        }
    }

    /// Keep the source point under the cursor stationary until an edge is reached.
    pub fn zoom_about(
        self,
        target_zoom: f64,
        anchor: [f64; 2],
        source: Dimensions,
        output: Dimensions,
    ) -> Self {
        let current = self.bounded(source, output);
        let zoom = finite_or(target_zoom, current.zoom).clamp(1.0, Self::MAX_ZOOM);
        let factor = current.zoom / zoom;
        Self {
            center_x: anchor[0] + (current.center_x - anchor[0]) * factor,
            center_y: anchor[1] + (current.center_y - anchor[1]) * factor,
            zoom,
        }
        .bounded(source, output)
    }
}

fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_vertical_reference() {
        let source = Dimensions::new(1920, 1080).unwrap();
        let output = Preset::Vertical.dimensions();
        let center = CropPose::default();
        let rect = center.rect(source, output);
        assert!((rect.left - 612.857142857).abs() < 1e-8);
        assert!((rect.width - 694.285714286).abs() < 1e-8);
        assert_eq!(rect.height, 1080.0);

        let at_left = CropPose {
            center_x: 0.0,
            ..center
        };
        assert_eq!(at_left.rect(source, output).left, 0.0);
        let at_right = CropPose {
            center_x: 1.0,
            ..center
        };
        let right = at_right.rect(source, output);
        assert!((right.left + right.width - 1920.0).abs() < 1e-8);
    }

    #[test]
    fn exact_ratio_and_containment_over_many_sizes() {
        let mut n = 0x9E37_79B9u32;
        let mut next = || {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            n
        };
        for _ in 0..1024 {
            let source = Dimensions::new(next() % 16384 + 1, next() % 16384 + 1).unwrap();
            let output = Dimensions::new(next() % 2048 + 1, next() % 2048 + 1).unwrap();
            let rect = CropPose {
                center_x: f64::from(next() % 300) / 100.0 - 1.0,
                center_y: f64::from(next() % 300) / 100.0 - 1.0,
                zoom: f64::from(next() % 340) / 10.0,
            }
            .rect(source, output);
            assert!(rect.left >= 0.0 && rect.top >= 0.0);
            assert!(rect.left + rect.width <= f64::from(source.width) + 1e-9);
            assert!(rect.top + rect.height <= f64::from(source.height) + 1e-9);
            assert!((rect.width / rect.height - output.aspect()).abs() < 1e-9);
        }
    }

    #[test]
    fn cursor_anchor_scaling_is_not_center_scaling() {
        let size = Preset::Square.dimensions();
        let pose = CropPose::default().zoom_about(2.0, [0.25, 0.4], size, size);
        assert_eq!(pose.center_x, 0.375);
        assert_eq!(pose.center_y, 0.45);
        assert_eq!(pose.zoom, 2.0);
    }
}
