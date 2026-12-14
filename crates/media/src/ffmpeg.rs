use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use image::RgbaImage;
use melondae_core::{Dimensions, FrameRef, Trim};
use serde_json::Value;

use crate::{Error, ExportControl, StillImage};

const CONTAINERS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi";
const PROTOCOLS: &str = "file,pipe";
const LOG_LIMIT: usize = 8 * 1024;
const FRAME_LIMIT: usize = 250_000;

#[derive(Clone)]
pub struct Ffmpeg {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl Ffmpeg {
    pub fn discover() -> Result<Self, Error> {
        if let Some(path) = std::env::var_os("MELONDAE_FFMPEG_BIN") {
            return Self::in_directory(Path::new(&path));
        }
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or(Error::MissingFfmpeg)?.join("bin");
        Self::in_directory(&dir)
    }

    pub fn in_directory(directory: &Path) -> Result<Self, Error> {
        if !directory.is_absolute() {
            return Err(Error::MissingFfmpeg);
        }
        let program = |name: &str| -> Result<PathBuf, Error> {
            let path = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if !path.is_file() {
                return Err(Error::MissingFfmpeg);
            }
            Ok(path)
        };
        Ok(Self {
            ffmpeg: program("ffmpeg")?,
            ffprobe: program("ffprobe")?,
        })
    }

    pub fn recognizes(path: &Path) -> Result<bool, Error> {
        let mut header = [0; 12];
        let mut file = File::open(path)?;
        match file.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        Ok(matches!(
            &header[4..8],
            b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"pnot"
        ) || header[..4] == [0x1a, 0x45, 0xdf, 0xa3]
            || (&header[..4] == b"RIFF" && &header[8..] == b"AVI "))
    }

    pub fn probe(&self, path: &Path) -> Result<FfmpegVideo, Error> {
        let mut probe = self.probe_command();
        probe.args([
            "-select_streams", "V:0", "-show_entries",
            "format=start_time,duration,format_name:stream=width,height,start_time,duration,sample_aspect_ratio,avg_frame_rate,color_transfer:stream_side_data=rotation",
            "-of", "json", "-i",
        ]).arg(path);
        let payload = run_bounded(probe, 256 * 1024, Duration::from_secs(15), None)?;
        let root: Value = serde_json::from_slice(&payload).map_err(ffmpeg_error)?;
        let format = root.get("format").ok_or(Error::Unsupported)?;
        let stream = root
            .get("streams")
            .and_then(|streams| streams.get(0))
            .ok_or(Error::Unsupported)?;
        let width = stream
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|width| u32::try_from(width).ok())
            .ok_or(Error::Unsupported)?;
        let height = stream
            .get("height")
            .and_then(Value::as_u64)
            .and_then(|height| u32::try_from(height).ok())
            .ok_or(Error::Unsupported)?;
        let sar = stream
            .get("sample_aspect_ratio")
            .and_then(Value::as_str)
            .and_then(|ratio| parse_ratio(ratio, ':'))
            .unwrap_or((1, 1));
        let rotation = stream
            .get("side_data_list")
            .and_then(Value::as_array)
            .and_then(|data| {
                data.iter()
                    .find_map(|entry| entry.get("rotation").and_then(Value::as_i64))
            })
            .unwrap_or(0);
        let dimensions = visual_dimensions(width, height, sar, rotation)?;
        let format_start = event_time(format, "start_time").unwrap_or(0);
        let stream_start = event_time(stream, "start_time").unwrap_or(format_start);
        let offset = stream_start.saturating_sub(format_start).max(0);
        let duration = event_time(stream, "duration")
            .or_else(|| {
                event_time(format, "duration").map(|duration| duration.saturating_sub(offset))
            })
            .filter(|&duration| duration > 0)
            .ok_or(Error::AnimationTiming)?;
        let hdr = stream
            .get("color_transfer")
            .and_then(Value::as_str)
            .is_some_and(|value| matches!(value, "smpte2084" | "arib-std-b67"));
        let grid_rate = stream
            .get("avg_frame_rate")
            .and_then(Value::as_str)
            .and_then(|rate| parse_ratio(rate, '/'))
            .map_or(10, |(a, b)| a.div_ceil(b).clamp(1, 10));
        Ok(FfmpegVideo {
            toolkit: self.clone(),
            path: path.to_path_buf(),
            dimensions,
            duration_us: duration as u64,
            hdr,
            first_pts: stream_start,
            input_offset_us: offset as u64,
            grid_rate,
        })
    }

    fn probe_command(&self) -> Command {
        let mut command = Command::new(&self.ffprobe);
        configure(&mut command);
        command.args([
            "-v",
            "error",
            "-protocol_whitelist",
            PROTOCOLS,
            "-format_whitelist",
            CONTAINERS,
            "-threads",
            "1",
        ]);
        command
    }
}

#[derive(Clone)]
pub struct FfmpegVideo {
    toolkit: Ffmpeg,
    pub path: PathBuf,
    pub dimensions: Dimensions,
    pub duration_us: u64,
    pub hdr: bool,
    first_pts: i64,
    input_offset_us: u64,
    grid_rate: u32,
}

impl FfmpegVideo {
    pub fn preview_refs(&self) -> Vec<FrameRef> {
        let span = self.duration_us;
        let step = (1_000_000 / u64::from(self.grid_rate)).max(span.div_ceil(FRAME_LIMIT as u64));
        let count = span.div_ceil(step) as u32;
        (0..count)
            .map(|index| {
                let time = u64::from(index) * step;
                FrameRef {
                    index,
                    source_time_us: time,
                    duration_us: (span - time).min(step),
                }
            })
            .collect()
    }

    pub fn precise_refs(&self, trim: Trim) -> Result<Vec<FrameRef>, Error> {
        self.precise_controlled(trim, None)
    }

    pub(crate) fn precise_controlled(
        &self,
        trim: Trim,
        control: Option<&ExportControl>,
    ) -> Result<Vec<FrameRef>, Error> {
        if trim.start_us >= trim.end_us || trim.end_us > self.duration_us {
            return Err(Error::AnimationTiming);
        }
        let start_pts = self.first_pts.saturating_add(trim.start_us as i64);
        let end_pts = self
            .first_pts
            .saturating_add(trim.end_us as i64)
            .saturating_add(1_000_000);
        let interval = format!("{}%{}", seconds(start_pts), seconds(end_pts));
        let mut probe = self.toolkit.probe_command();
        probe
            .args([
                "-select_streams",
                "V:0",
                "-read_intervals",
                &interval,
                "-show_frames",
                "-show_entries",
                "frame=best_effort_timestamp_time,duration_time",
                "-of",
                "json",
                "-i",
            ])
            .arg(&self.path);
        let json = run_bounded(probe, 24 * 1024 * 1024, Duration::from_secs(120), control)?;
        let root: Value = serde_json::from_slice(&json).map_err(ffmpeg_error)?;
        let frames = root
            .get("frames")
            .and_then(Value::as_array)
            .ok_or(Error::AnimationTiming)?;
        if frames.is_empty() || frames.len() > FRAME_LIMIT {
            return Err(Error::AnimationTiming);
        }
        let timestamps: Vec<_> = frames
            .iter()
            .filter_map(|frame| {
                let pts = event_time(frame, "best_effort_timestamp_time")?;
                let relative = pts.saturating_sub(self.first_pts).max(0) as u64;
                let delay =
                    event_time(frame, "duration_time").and_then(|value| u64::try_from(value).ok());
                Some((relative, delay))
            })
            .collect();
        if timestamps.len() != frames.len()
            || timestamps.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        {
            return Err(Error::AnimationTiming);
        }
        let first = timestamps
            .partition_point(|&(pts, _)| pts <= trim.start_us)
            .saturating_sub(1);
        let stop = timestamps.partition_point(|&(pts, _)| pts < trim.end_us);
        if first >= stop || timestamps[first].0 > trim.start_us {
            return Err(Error::AnimationTiming);
        }
        Ok((first..stop)
            .map(|index| {
                let (time, delay) = timestamps[index];
                let next = timestamps
                    .get(index + 1)
                    .map(|&(pts, _)| pts)
                    .unwrap_or_else(|| {
                        time.saturating_add(delay.unwrap_or(self.duration_us.saturating_sub(time)))
                    });
                FrameRef {
                    index: (index - first) as u32,
                    source_time_us: time,
                    duration_us: next.max(time + 1).saturating_sub(time),
                }
            })
            .collect())
    }

    pub fn preview_frame(&self, time_us: u64) -> Result<StillImage, Error> {
        let mut process =
            self.stream(time_us.min(self.duration_us.saturating_sub(1)), true, None)?;
        let frame = process.frame(self.dimensions)?;
        process.finish()?;
        Ok(self.still(frame))
    }

    pub(crate) fn stream(
        &self,
        time_us: u64,
        single: bool,
        control: Option<&ExportControl>,
    ) -> Result<RawVideo, Error> {
        let mut command = Command::new(&self.toolkit.ffmpeg);
        configure(&mut command);
        let seek = seconds(
            i64::try_from(time_us.saturating_add(self.input_offset_us))
                .map_err(|_| Error::AnimationTiming)?,
        );
        let filter = format!(
            "scale={}:{}:flags=bicubic,setsar=1",
            self.dimensions.width(),
            self.dimensions.height()
        );
        command
            .args([
                "-nostdin",
                "-hide_banner",
                "-v",
                "error",
                "-filter_threads",
                "1",
                "-threads",
                "1",
                "-protocol_whitelist",
                PROTOCOLS,
                "-format_whitelist",
                CONTAINERS,
                "-ss",
                &seek,
                "-i",
            ])
            .arg(&self.path)
            .args([
                "-map",
                "0:V:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &filter,
                "-fps_mode",
                "passthrough",
                "-threads",
                "1",
            ]);
        if single {
            command.args(["-frames:v", "1"]);
        }
        command.args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
        RawVideo::new(command, control)
    }

    pub(crate) fn still(&self, pixels: RgbaImage) -> StillImage {
        StillImage {
            pixels,
            dimensions: self.dimensions,
            format: None,
            has_icc: false,
        }
    }
}

fn visual_dimensions(
    width: u32,
    height: u32,
    sar: (u32, u32),
    rotation: i64,
) -> Result<Dimensions, Error> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err(Error::SourceLimit);
    }
    let corrected =
        ((u64::from(width) * u64::from(sar.0) + u64::from(sar.1) / 2) / u64::from(sar.1)).max(1);
    let (w, h) = match rotation.rem_euclid(360) {
        0 | 180 => (corrected, u64::from(height)),
        90 | 270 => (u64::from(height), corrected),
        _ => return Err(Error::Unsupported),
    };
    let ratio = (4096.0 / w.max(h) as f64)
        .min((8_000_000.0 / (w as f64 * h as f64)).sqrt())
        .min(1.0);
    let side = |value: u64| (value as f64 * ratio).round().max(1.0) as u32;
    Dimensions::new(side(w), side(h)).ok_or(Error::Unsupported)
}

fn parse_ratio(text: &str, separator: char) -> Option<(u32, u32)> {
    let (a, b) = text.split_once(separator)?;
    let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
    (a > 0 && b > 0).then_some((a, b))
}

fn event_time(value: &Value, field: &str) -> Option<i64> {
    let raw = value.get(field)?.as_str()?;
    let (whole, fraction) = raw
        .trim_start_matches('-')
        .split_once('.')
        .unwrap_or((raw.trim_start_matches('-'), ""));
    let base = whole.parse::<i64>().ok()?.checked_mul(1_000_000)?;
    let mut micros = 0;
    let mut factor = 100_000;
    for digit in fraction.bytes().take(6) {
        if !digit.is_ascii_digit() {
            return None;
        }
        micros += i64::from(digit - b'0') * factor;
        factor /= 10;
    }
    base.checked_add(micros)
        .map(|time| if raw.starts_with('-') { -time } else { time })
}

fn seconds(value: i64) -> String {
    let abs = value.unsigned_abs();
    format!(
        "{}{}.{:06}",
        if value < 0 { "-" } else { "" },
        abs / 1_000_000,
        abs % 1_000_000
    )
}

fn configure(command: &mut Command) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
}

fn scan(
    mut stream: impl Read + Send + 'static,
    limit: usize,
) -> JoinHandle<io::Result<(Vec<u8>, bool)>> {
    thread::spawn(move || {
        let mut result = Vec::new();
        let mut block = [0u8; 8192];
        let mut overflow = false;
        loop {
            let count = stream.read(&mut block)?;
            if count == 0 {
                break;
            }
            let keep = count.min(limit.saturating_sub(result.len()));
            result.extend_from_slice(&block[..keep]);
            overflow |= keep != count;
        }
        Ok((result, overflow))
    })
}

type Drain = JoinHandle<io::Result<(Vec<u8>, bool)>>;

fn join(drain: Drain) -> Result<(Vec<u8>, bool), Error> {
    drain
        .join()
        .map_err(|_| Error::Ffmpeg("pipe worker failed".into()))?
        .map_err(Error::from)
}

fn run_bounded(
    mut command: Command,
    limit: usize,
    timeout: Duration,
    control: Option<&ExportControl>,
) -> Result<Vec<u8>, Error> {
    if let Some(control) = control {
        control.check()?;
    }
    let mut process = command.spawn()?;
    let stdout = scan(
        process
            .stdout
            .take()
            .ok_or_else(|| Error::Ffmpeg("missing output pipe".into()))?,
        limit,
    );
    let stderr = scan(
        process
            .stderr
            .take()
            .ok_or_else(|| Error::Ffmpeg("missing error pipe".into()))?,
        LOG_LIMIT,
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = process.try_wait()? {
            break Some(status);
        }
        if start.elapsed() >= timeout || control.is_some_and(ExportControl::is_cancelled) {
            let _ = process.kill();
            process.wait()?;
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let (bytes, overflow) = join(stdout)?;
    let (error, _) = join(stderr)?;
    if let Some(control) = control {
        control.check()?;
    }
    match status {
        Some(status) if status.success() && !overflow => Ok(bytes),
        Some(status) if status.success() => Err(Error::SourceLimit),
        Some(_) => Err(Error::Ffmpeg(
            String::from_utf8_lossy(&error).trim().to_owned(),
        )),
        None => Err(Error::Ffmpeg("probe timed out".into())),
    }
}

fn ffmpeg_error(error: serde_json::Error) -> Error {
    Error::Ffmpeg(error.to_string())
}

pub(crate) struct RawVideo {
    child: Arc<Mutex<Child>>,
    output: ChildStdout,
    errors: Option<Drain>,
    watcher: Option<(mpsc::SyncSender<()>, JoinHandle<()>)>,
    control: Option<ExportControl>,
}

impl RawVideo {
    fn new(mut command: Command, control: Option<&ExportControl>) -> Result<Self, Error> {
        if let Some(control) = control {
            control.check()?;
        }
        let mut child = command.spawn()?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| Error::Ffmpeg("missing video pipe".into()))?;
        let errors = child.stderr.take().map(|pipe| scan(pipe, LOG_LIMIT));
        let child = Arc::new(Mutex::new(child));
        let watcher = control.map(|control| {
            let (stop, stopped) = mpsc::sync_channel(1);
            let process = child.clone();
            let control = control.clone();
            let thread = thread::spawn(move || {
                while stopped.recv_timeout(Duration::from_millis(20))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    if control.is_cancelled() {
                        if let Ok(mut child) = process.lock() {
                            let _ = child.kill();
                        }
                        break;
                    }
                }
            });
            (stop, thread)
        });
        Ok(Self {
            child,
            output,
            errors,
            watcher,
            control: control.cloned(),
        })
    }

    pub fn frame(&mut self, size: Dimensions) -> Result<RgbaImage, Error> {
        let bytes = usize::try_from(size.pixels() * 4).map_err(|_| Error::SourceLimit)?;
        let mut buffer = vec![0u8; bytes];
        let read = self.output.read_exact(&mut buffer);
        if let Some(control) = &self.control {
            control.check()?;
        }
        read.map_err(|error| Error::Ffmpeg(format!("reading decoded frame: {error}")))?;
        RgbaImage::from_raw(size.width(), size.height(), buffer).ok_or(Error::InvalidPixels)
    }

    fn finish(&mut self) -> Result<(), Error> {
        let status = self
            .child
            .lock()
            .map_err(|_| Error::Ffmpeg("process lock failed".into()))?
            .wait()?;
        let error = self
            .errors
            .take()
            .map(join)
            .transpose()?
            .map_or_else(Vec::new, |(bytes, _)| bytes);
        if status.success() {
            Ok(())
        } else {
            Err(Error::Ffmpeg(
                String::from_utf8_lossy(&error).trim().to_owned(),
            ))
        }
    }
}

impl Drop for RawVideo {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.watcher.take() {
            let _ = stop.try_send(());
            let _ = thread.join();
        }
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(errors) = self.errors.take() {
            let _ = errors.join();
        }
    }
}
