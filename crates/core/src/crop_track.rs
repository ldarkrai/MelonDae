use crate::CropPose;

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CropKeyframe {
    pub source_time_us: u64,
    pub pose: CropPose,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CropTrack {
    pub enabled: bool,
    keys: Vec<CropKeyframe>,
}

impl CropTrack {
    pub fn animated() -> Self {
        Self {
            enabled: true,
            keys: Vec::new(),
        }
    }

    pub fn keys(&self) -> &[CropKeyframe] {
        &self.keys
    }

    pub fn is_valid(&self) -> bool {
        self.keys.len() <= 512
            && self.keys.iter().all(|key| key.pose.is_valid())
            && self
                .keys
                .windows(2)
                .all(|pair| pair[0].source_time_us < pair[1].source_time_us)
    }

    pub fn position(&self, source_time_us: u64) -> Result<usize, usize> {
        self.keys
            .binary_search_by_key(&source_time_us, |key| key.source_time_us)
    }

    pub fn set(&mut self, source_time_us: u64, pose: CropPose) {
        let key = CropKeyframe {
            source_time_us,
            pose,
        };
        match self.position(source_time_us) {
            Ok(at) => self.keys[at] = key,
            Err(at) => self.keys.insert(at, key),
        }
    }

    pub fn remove(&mut self, source_time_us: u64) -> Option<CropKeyframe> {
        let at = self.position(source_time_us).ok()?;
        Some(self.keys.remove(at))
    }

    pub fn move_key(&mut self, from: u64, to: u64) -> bool {
        if from == to || self.position(to).is_ok() {
            return false;
        }
        if let Some(key) = self.remove(from) {
            self.set(to, key.pose);
            true
        } else {
            false
        }
    }

    pub fn pose_at(&self, source_time_us: u64, fixed: CropPose) -> CropPose {
        if !self.enabled || self.keys.is_empty() {
            return fixed;
        }
        match self.position(source_time_us) {
            Ok(at) => self.keys[at].pose,
            Err(0) => self.keys[0].pose,
            Err(at) if at == self.keys.len() => self.keys[at - 1].pose,
            Err(at) => {
                let (left, right) = (self.keys[at - 1], self.keys[at]);
                let fraction = (source_time_us - left.source_time_us) as f64
                    / (right.source_time_us - left.source_time_us) as f64;
                let lerp = |a, b| a + (b - a) * fraction;
                CropPose {
                    center_x: lerp(left.pose.center_x, right.pose.center_x),
                    center_y: lerp(left.pose.center_y, right.pose.center_y),
                    zoom: lerp(left.pose.zoom, right.pose.zoom),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_and_holds_source_keys_in_either_playback_direction() {
        let a = CropPose {
            center_x: 0.25,
            center_y: 0.75,
            zoom: 2.0,
        };
        let b = CropPose {
            center_x: 0.75,
            center_y: 0.25,
            zoom: 4.0,
        };
        let fixed = CropPose::default();
        let mut track = CropTrack::animated();
        track.set(400_000, b);
        track.set(0, a);
        assert_eq!(track.pose_at(900_000, fixed), b);
        assert_eq!(
            track.pose_at(200_000, fixed),
            CropPose { zoom: 3.0, ..fixed }
        );
        assert_eq!(track.pose_at(0, fixed), a);
        assert!(track.move_key(400_000, 600_000));
        assert!(!track.move_key(600_000, 0));
        track.enabled = false;
        assert_eq!(track.keys().len(), 2);
        assert_eq!(track.pose_at(400_000, fixed), fixed);
    }
}
