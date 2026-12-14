const MAX_REFERENCES: usize = 250_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct FrameRef {
    pub index: u32,
    pub source_time_us: u64,
    pub duration_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Trim {
    pub start_us: u64,
    pub end_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct OutputFrame {
    pub source: FrameRef,
    pub duration_us: u64,
}

pub struct GifTiming {
    pub delays_cs: Vec<u64>,
    pub duration_us: u64,
    pub constrained: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Motion {
    pub reverse: bool,
    pub boomerang: bool,
    pub speed_percent: u16,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            reverse: false,
            boomerang: false,
            speed_percent: 100,
        }
    }
}

impl Motion {
    pub fn apply(self, mut frames: Vec<OutputFrame>) -> Option<Vec<OutputFrame>> {
        if self.reverse {
            frames.reverse();
        }
        if self.boomerang && frames.len() > 2 {
            let interior = frames.len() - 2;
            if frames.len() + interior > MAX_REFERENCES {
                return None;
            }
            frames.reserve(interior);
            for index in (1..=interior).rev() {
                let frame = frames[index];
                frames.push(frame);
            }
        }
        if self.speed_percent != 100 {
            let scale = u128::from(self.speed_percent.clamp(25, 400));
            let mut elapsed = 0u128;
            let mut output_elapsed = 0u128;
            for frame in &mut frames {
                elapsed += u128::from(frame.duration_us);
                let next = (elapsed * 100 + scale / 2) / scale;
                frame.duration_us = u64::try_from(next - output_elapsed).ok()?.max(1);
                output_elapsed = next;
            }
        }
        Some(frames)
    }
}

pub fn frame_at(frames: &[FrameRef], time_us: u64) -> usize {
    frames
        .partition_point(|frame| frame.source_time_us <= time_us)
        .saturating_sub(1)
}

pub fn build_frames(source: &[FrameRef], trim: Trim, fps: Option<u8>) -> Option<Vec<OutputFrame>> {
    let last = source.last()?;
    let extent = last.source_time_us.checked_add(last.duration_us)?;
    if trim.start_us >= trim.end_us || trim.end_us > extent {
        return None;
    }

    if let Some(fps) = fps {
        if !(5..=30).contains(&fps) {
            return None;
        }
        let span = trim.end_us - trim.start_us;
        let frequency = u64::from(fps);
        let count = usize::try_from(span.checked_mul(frequency)?.div_ceil(1_000_000)).ok()?;
        if count > MAX_REFERENCES {
            return None;
        }
        return Some(
            (0..count)
                .map(|index| {
                    let time = trim.start_us + index as u64 * 1_000_000 / frequency;
                    let next = (trim.start_us + (index as u64 + 1) * 1_000_000 / frequency)
                        .min(trim.end_us);
                    OutputFrame {
                        source: source[frame_at(source, time)],
                        duration_us: next - time,
                    }
                })
                .collect(),
        );
    }

    let first = frame_at(source, trim.start_us);
    let stop = source.partition_point(|frame| frame.source_time_us < trim.end_us);
    let selected = source.get(first..stop)?;
    if selected.len() > MAX_REFERENCES {
        return None;
    }
    Some(
        selected
            .iter()
            .map(|frame| {
                let start = frame.source_time_us.max(trim.start_us);
                let end = frame
                    .source_time_us
                    .saturating_add(frame.duration_us)
                    .min(trim.end_us);
                OutputFrame {
                    source: *frame,
                    duration_us: end.saturating_sub(start),
                }
            })
            .collect(),
    )
}

pub fn gif_timing(frames: &[OutputFrame]) -> GifTiming {
    const UNIT: i128 = 10_000;
    let mut error = 0i128;
    let mut total = 0u64;
    let mut constrained = false;
    let delays_cs = frames
        .iter()
        .map(|frame| {
            let requested = i128::from(frame.duration_us);
            let corrected = requested + error;
            let rounded = (corrected + UNIT / 2).div_euclid(UNIT);
            let centiseconds = rounded.max(2);
            error = corrected - centiseconds * UNIT;
            total = total.saturating_add((centiseconds as u64).saturating_mul(UNIT as u64));
            constrained |= requested < 2 * UNIT || requested % UNIT != 0 || rounded < 2;
            centiseconds as u64
        })
        .collect();
    GifTiming {
        delays_cs,
        duration_us: total,
        constrained,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs() -> [FrameRef; 3] {
        [
            FrameRef {
                index: 0,
                source_time_us: 0,
                duration_us: 70_000,
            },
            FrameRef {
                index: 1,
                source_time_us: 70_000,
                duration_us: 20_000,
            },
            FrameRef {
                index: 2,
                source_time_us: 90_000,
                duration_us: 910_000,
            },
        ]
    }

    #[test]
    fn trims_open_end_and_preserves_associated_source_times() {
        let frames = build_frames(
            &refs(),
            Trim {
                start_us: 50_000,
                end_us: 90_000,
            },
            None,
        )
        .unwrap();
        assert_eq!(
            frames.iter().map(|f| f.source.index).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(
            frames.iter().map(|f| f.duration_us).collect::<Vec<_>>(),
            [20_000, 20_000]
        );
        assert_eq!(gif_timing(&frames).delays_cs, [2, 2]);
    }

    #[test]
    fn thirty_fps_carries_error_without_drifting_over_a_second() {
        let frames = build_frames(
            &refs(),
            Trim {
                start_us: 0,
                end_us: 1_000_000,
            },
            Some(30),
        )
        .unwrap();
        assert_eq!(frames.len(), 30);
        let timing = gif_timing(&frames);
        assert_eq!(timing.duration_us, 1_000_000);
        assert!(timing.constrained);
        assert!(timing.delays_cs.iter().all(|&cs| matches!(cs, 3 | 4)));
    }

    #[test]
    fn reverse_boomerang_and_speed_preserve_frame_identity_and_order() {
        let frames = build_frames(
            &refs(),
            Trim {
                start_us: 0,
                end_us: 1_000_000,
            },
            None,
        )
        .unwrap();
        let plan = Motion {
            reverse: true,
            boomerang: true,
            speed_percent: 200,
        }
        .apply(frames)
        .unwrap();
        assert_eq!(
            plan.iter().map(|f| f.source.index).collect::<Vec<_>>(),
            [2, 1, 0, 1]
        );
        assert_eq!(
            plan.iter().map(|f| f.duration_us).collect::<Vec<_>>(),
            [455_000, 10_000, 35_000, 10_000]
        );
    }
}
