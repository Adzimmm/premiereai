//! Media Foundation hardware encoding as an Export encoder (Windows): the GPU vendor's encoder MFT
//! (AMD AMF, Intel Quick Sync, ...) for H.264 and H.265 (HEVC Main, 8-bit 4:2:0 SDR BT.709).
//!
//! [`factory`] is registered behind NVENC (`nvenc::export::factory`), so an NVIDIA GPU keeps
//! NVENC and this one serves the GPUs NVENC does not:
//!
//! - H.264: it takes an export only when Export ▸ Hardware encoding is Auto and the settings are
//!   ones it can write ([`crate::mf_encode::config`]: the NVENC / VideoToolbox decline rules);
//!   otherwise, or when no hardware encoder MFT opens, it returns `None` and the software encoder runs.
//! - H.265 has no software encoder, so choosing the format is the opt-in. When this machine has
//!   no hardware HEVC encoder MFT ([`hevc_available`], the format probe) it returns `None`; settings
//!   it cannot write (HDR, two-pass, CRF, interlaced, non-square pixels...) end the export with
//!   an error that says why.
//!
//! A hardware encoder that fails in the middle of an export ends the export with an error naming it:
//! its stream cannot be continued by another encoder.
//!
//! ```text
//! RGBA ──► BT.709 limited 4:2:0 (the software encoder's conversion) ──► NV12 sample ──encoder MFT──►
//!    Annex B ──► length-prefixed samples + avcC / hvcC (from the output type or the first IDR)
//! ```

use filmcraft_export::{EncodedPacket, EncoderFrame, ExportError, ExportSettings, Format, HardwareEncoding, Result, VideoEncoder};
use filmcraft_isobmff::{AvcConfig, SampleEntry};
use filmcraft_time::FrameRate;

use super::encode::{Output, Session};
use crate::mf_encode::{self, EncodeConfig, MfCodec, ParameterSets};

/// The Media Foundation export encoder.
struct MfEncoder {
    session: Session,
    codec: MfCodec,
    w: u32,
    h: u32,
    fps: (u32, u32),
    rate: FrameRate,
    params: Option<ParameterSets>,
    /// Pictures out so far (decoding order).
    emitted: i64,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    nv12: Vec<u8>,
}

impl MfEncoder {
    fn new(session: Session, cfg: &EncodeConfig, rate: FrameRate) -> MfEncoder {
        let params = session.sequence_header().and_then(|h| ParameterSets::from_sequence_header(cfg.codec, h));
        MfEncoder {
            session,
            codec: cfg.codec,
            w: cfg.width,
            h: cfg.height,
            fps: cfg.fps,
            rate,
            params,
            emitted: 0,
            y: Vec::new(),
            u: Vec::new(),
            v: Vec::new(),
            nv12: Vec::new(),
        }
    }

    fn error(&self, e: impl std::fmt::Display) -> ExportError {
        let hint = if self.codec == MfCodec::H264 { " (turn Export > Hardware encoding off to use the software encoder)" } else { "" };
        ExportError::Encode(format!("{} ({}): {e}{hint}", self.session.label(), self.session.name()))
    }

    fn packets(&mut self, outputs: Vec<Output>) -> Result<Vec<EncodedPacket>> {
        let den = self.rate.den;
        let duration = u32::try_from(den).unwrap_or(u32::MAX);
        let mut out = Vec::with_capacity(outputs.len());
        for o in outputs {
            let au = mf_encode::access_unit(self.codec, &o.data).map_err(|e| self.error(e))?;
            if self.params.is_none() {
                self.params = au.params.clone();
            }
            if self.params.is_none() {
                // the output type may only now describe the parameter sets
                self.params = self.session.sequence_header().and_then(|h| ParameterSets::from_sequence_header(self.codec, h));
            }
            let pts = mf_encode::frame_index(o.time, self.fps);
            let dts = mf_encode::decode_time(self.emitted, self.session.delay(), pts).map_err(|e| self.error(e))?;
            self.emitted = self.emitted.saturating_add(1);
            out.push(EncodedPacket { data: au.data, key: au.key, duration, composition_offset: mf_encode::composition_offset(pts, dts, den) });
        }
        Ok(out)
    }
}

impl VideoEncoder for MfEncoder {
    fn sample_entry(&self) -> SampleEntry {
        // `config` declines sizes above u16::MAX
        let (w, h) = (u16::try_from(self.w).unwrap_or(u16::MAX), u16::try_from(self.h).unwrap_or(u16::MAX));
        let p = self.params.clone().unwrap_or_else(|| {
            log::error!("{}: no parameter sets yet; the sample entry is incomplete", self.session.label());
            ParameterSets::default()
        });
        match self.codec {
            MfCodec::H264 => SampleEntry::avc(AvcConfig::new(vec![p.sps], vec![p.pps], 4), w, h),
            MfCodec::Hevc => {
                let record = crate::nvenc::hevc::hevc_config(&p.vps, &p.sps, &p.pps, (self.w, self.h), 8).unwrap_or_else(|e| {
                    log::error!("{}: unusable HEVC parameter sets: {e}", self.session.label());
                    Default::default()
                });
                let mut e = SampleEntry::hevc(record, w, h);
                // BT.709 `colr`, as NVENC's SDR H.265 has
                filmcraft_export::ColorSignal::default().apply_to(&mut e, false);
                e
            }
        }
    }

    fn timescale(&self) -> u32 {
        u32::try_from(self.rate.num).unwrap_or(u32::MAX)
    }

    fn encode(&mut self, f: &EncoderFrame) -> Result<Vec<EncodedPacket>> {
        if f.width != self.w || f.height != self.h {
            return Err(self.error(format!("a {}x{} picture for a {}x{} encoder", f.width, f.height, self.w, self.h)));
        }
        if f.hdr.is_some() {
            return Err(ExportError::Unsupported(format!("{} writes 8-bit SDR only", self.session.label())));
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let converted = filmcraft_export::timed(filmcraft_export::Stage::Convert, || {
            filmcraft_export::rgba_to_yuv420_8(f.rgba, w, h, &mut self.y, &mut self.u, &mut self.v);
            mf_encode::planar_to_nv12(&self.y, &self.u, &self.v, w, h, &mut self.nv12)
        });
        converted.map_err(|e| self.error(e))?;
        let time = mf_encode::frame_time(f.index, self.fps);
        let duration = mf_encode::frame_time(f.index.saturating_add(1), self.fps).saturating_sub(time);
        let outputs = self.session.encode(&self.nv12, time, duration).map_err(|e| self.error(e))?;
        filmcraft_export::note_hw_encode_frame();
        self.packets(outputs)
    }

    fn flush(&mut self) -> Result<Vec<EncodedPacket>> {
        let outputs = self.session.finish().map_err(|e| self.error(e))?;
        self.packets(outputs)
    }

    fn media_start(&self) -> Option<i64> {
        let d = self.session.delay();
        (d > 0).then_some(i64::from(d).saturating_mul(self.rate.den))
    }

    fn hardware(&self) -> Option<&'static str> {
        Some(self.session.label())
    }
}

/// The name declines are reported under before an encoder MFT is chosen.
const NAME: &str = "Media Foundation";

/// The Export encoder factory (see the module documentation).
pub fn factory(format: Format, w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> Option<Result<Box<dyn VideoEncoder>>> {
    match format {
        Format::H264 => h264_factory(w, h, rate, s),
        Format::Hevc => hevc_factory(w, h, rate, s),
        _ => None,
    }
}

fn h264_factory(w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> Option<Result<Box<dyn VideoEncoder>>> {
    if s.hardware_encoding != HardwareEncoding::Auto {
        return None;
    }
    let declined = |why: &str| {
        log::info!("Media Foundation hardware encoding declined: {why}");
        filmcraft_export::note_hw_encode_declined_by(NAME, why);
        None
    };
    let cfg = match mf_encode::config(Format::H264, w, h, rate, s) {
        Ok(c) => c,
        Err(why) => return declined(&why),
    };
    match Session::open(&cfg) {
        Ok(session) => {
            filmcraft_export::note_hw_encode_session();
            Some(Ok(Box::new(MfEncoder::new(session, &cfg, rate))))
        }
        Err(why) => declined(&why),
    }
}

/// The H.265 side of [`factory`]: where this machine has a hardware HEVC encoder MFT, a request it
/// cannot take is an error, not a fall-through (there is no software HEVC encoder).
fn hevc_factory(w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> Option<Result<Box<dyn VideoEncoder>>> {
    if !hevc_available() {
        return None;
    }
    let declined = |why: &str| {
        log::info!("Media Foundation hardware H.265 encoding declined: {why}");
        filmcraft_export::note_hw_encode_declined();
        Some(Err(ExportError::Unsupported(format!("H.265 export with the {NAME} hardware encoder: {why}"))))
    };
    let cfg = match mf_encode::config(Format::Hevc, w, h, rate, s) {
        Ok(c) => c,
        Err(why) => return declined(&why),
    };
    match Session::open(&cfg) {
        Ok(session) => {
            filmcraft_export::note_hw_encode_session();
            Some(Ok(Box::new(MfEncoder::new(session, &cfg, rate))))
        }
        Err(why) => declined(&why),
    }
}

/// Whether this system has a hardware HEVC encoder MFT that opens for a small picture, once (the
/// answer is kept). With NVENC's probe, what makes the H.265 export format available.
pub fn hevc_available() -> bool {
    *HEVC_AVAILABLE.get_or_init(|| match Session::open(&EncodeConfig::probe(MfCodec::Hevc)) {
        Ok(s) => {
            log::info!("hardware HEVC encoding through Media Foundation: {} ({})", s.name(), s.label());
            true
        }
        Err(why) => {
            log::info!("no Media Foundation hardware HEVC encoder: {why}");
            false
        }
    })
}

static HEVC_AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Whether [`hevc_available`] has its answer yet (diagnostics and tests).
pub fn hevc_probed() -> bool {
    HEVC_AVAILABLE.get().is_some()
}

/// Ask [`hevc_available`] on a thread of its own (once), so the first draw of Export's format list
/// does not wait for it. Where NVENC already encodes HEVC the format is available without it, so
/// the probe is skipped there (it is still answered on demand).
pub fn warm_hevc_probe() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("mf-hevc-probe".into()).spawn(|| {
            if std::panic::catch_unwind(crate::nvenc::hevc_available).unwrap_or(false) {
                return;
            }
            if std::panic::catch_unwind(hevc_available).is_err() {
                log::warn!("the Media Foundation HEVC probe panicked; the format list will ask again");
            }
        });
        if let Err(e) = spawned {
            log::info!("Media Foundation HEVC probe thread not started: {e}");
        }
    });
}
