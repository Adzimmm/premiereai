//! The parts of the Media Foundation hardware encoder (Windows: AMD AMF, Intel Quick Sync and other
//! GPU vendors' encoder MFTs, see `media_foundation::export`) that need no Windows: which exports
//! it takes and the configuration it asks the MFT for, the name it reports, the NV12 picture it
//! hands over, timestamps, and the Annex B output turned into MP4 samples and parameter sets.
//! Safe code, compiled and tested on every target.
//!
//! The decline rules are NVENC's and VideoToolbox's (`nvenc::export`, `hardware_encode`): MP4 / MOV
//! only (no MXF), single-pass bitrate modes (no two-pass, no CRF), no all-intra or High 10 H.264,
//! progressive, square pixels, even sizes that fit an MP4 sample entry, and 8-bit SDR BT.709 only
//! (HDR is declined: this path writes no Main 10).

use filmcraft_export::{BitrateMode, ColorSignal, ExportSettings, FieldOrder, Format, H264Pass, H264Profile};
use filmcraft_time::FrameRate;

/// The codec an encoder MFT writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfCodec {
    H264,
    Hevc,
}

impl MfCodec {
    pub fn label(self) -> &'static str {
        match self {
            MfCodec::H264 => "H.264",
            MfCodec::Hevc => "H.265",
        }
    }
}

/// `eAVEncCommonRateControlMode`: what the bitrate settings mean to the encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
    /// `eAVEncCommonRateControlMode_CBR` (0).
    Cbr,
    /// `eAVEncCommonRateControlMode_PeakConstrainedVBR` (1): mean bitrate with a peak.
    PeakConstrainedVbr,
}

impl RateControl {
    /// The `eAVEncCommonRateControlMode` value.
    pub fn code(self) -> u32 {
        match self {
            RateControl::Cbr => 0,
            RateControl::PeakConstrainedVbr => 1,
        }
    }
}

/// What the encoder MFT is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodeConfig {
    pub codec: MfCodec,
    pub width: u32,
    pub height: u32,
    /// Frame rate as numerator / denominator.
    pub fps: (u32, u32),
    pub bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
    pub rate_control: RateControl,
    /// Frames between keyframes (`CODECAPI_AVEncMPVGOPSize`).
    pub keyint: u32,
    /// `MF_MT_MPEG2_PROFILE`: `eAVEncH264VProfile` (66 / 77 / 100) or `eAVEncH265VProfile_Main_420_8` (1).
    pub profile: u32,
    /// `MF_MT_MPEG2_LEVEL` for H.264 (level × 10, `eAVEncH264VLevel`); `None` lets the encoder pick.
    pub level: Option<u8>,
    /// B-frames asked for (`CODECAPI_AVEncMPVDefaultBPictureCount`): one between references, none
    /// for Baseline (which has no B slices).
    pub bframes: u32,
}

impl EncodeConfig {
    /// The mean bitrate in bit/s (saturating).
    pub fn bitrate_bps(&self) -> u32 {
        self.bitrate_kbps.saturating_mul(1000)
    }

    /// The peak bitrate in bit/s (saturating).
    pub fn max_bitrate_bps(&self) -> u32 {
        self.max_bitrate_kbps.saturating_mul(1000)
    }

    /// A small configuration that every hardware encoder of `codec` takes: what the availability
    /// probe opens.
    pub fn probe(codec: MfCodec) -> EncodeConfig {
        EncodeConfig {
            codec,
            width: 640,
            height: 360,
            fps: (30, 1),
            bitrate_kbps: 2000,
            max_bitrate_kbps: 3000,
            rate_control: RateControl::PeakConstrainedVbr,
            keyint: 30,
            profile: if codec == MfCodec::Hevc { 1 } else { 77 },
            level: None,
            bframes: 0,
        }
    }
}

/// The configuration for an export, or why the Media Foundation hardware encoder does not take it
/// (for H.264 the software encoder then does; for H.265 the export fails saying why).
pub fn config(format: Format, w: u32, h: u32, rate: FrameRate, s: &ExportSettings) -> Result<EncodeConfig, String> {
    let codec = match format {
        Format::H264 => MfCodec::H264,
        Format::Hevc => MfCodec::Hevc,
        _ => return Err("only MP4 / MOV H.264 and H.265 exports".into()),
    };
    if s.format.is_mxf() {
        return Err("only MP4 / MOV H.264 and H.265 exports".into());
    }
    if s.signal.is_hdr() {
        return Err("HDR (the Media Foundation encoder here writes 8-bit SDR only)".into());
    }
    if s.signal != ColorSignal::default() {
        return Err(format!("the colour signal {:?} (this encoder writes BT.709)", s.signal));
    }
    if !matches!(s.h264_pass, H264Pass::Single) || s.bitrate_mode == BitrateMode::Vbr2Pass {
        return Err("two-pass VBR".into());
    }
    if s.bitrate_mode == BitrateMode::Crf {
        return Err("CRF (constant quality)".into());
    }
    if codec == MfCodec::H264 && s.h264_intra_only {
        return Err("all-intra H.264".into());
    }
    if s.pixel_aspect.is_some_and(|(n, d)| n != d) {
        return Err("non-square pixels".into());
    }
    if s.field_order != FieldOrder::Progressive {
        return Err("interlaced output".into());
    }
    if w == 0 || h == 0 || !w.is_multiple_of(2) || !h.is_multiple_of(2) {
        return Err("the hardware encoder needs nonzero even dimensions".into());
    }
    if w > u32::from(u16::MAX) || h > u32::from(u16::MAX) {
        return Err(format!("{w}x{h} does not fit an MP4 sample entry"));
    }
    let (Ok(num), Ok(den)) = (u32::try_from(rate.num), u32::try_from(rate.den)) else {
        return Err("frame rate".into());
    };
    if num == 0 || den == 0 {
        return Err("frame rate".into());
    }
    let profile = match (codec, s.h264_profile) {
        (MfCodec::Hevc, _) => 1,
        (MfCodec::H264, H264Profile::Baseline) => 66,
        (MfCodec::H264, H264Profile::Main) => 77,
        (MfCodec::H264, H264Profile::High) => 100,
        (MfCodec::H264, H264Profile::High10) => return Err("High 10".into()),
    };
    let kbps = s.bitrate_kbps.max(100);
    Ok(EncodeConfig {
        codec,
        width: w,
        height: h,
        fps: (num, den),
        bitrate_kbps: kbps,
        max_bitrate_kbps: s.max_bitrate_kbps.filter(|m| *m >= kbps).unwrap_or_else(|| kbps.saturating_add(kbps / 2)),
        rate_control: if s.bitrate_mode == BitrateMode::Cbr { RateControl::Cbr } else { RateControl::PeakConstrainedVbr },
        keyint: s.keyframe_distance.filter(|k| *k > 0).unwrap_or_else(|| (f64::from(num) / f64::from(den) * 2.0).round().max(1.0) as u32),
        profile,
        // the H.264 level setting means nothing for H.265: the encoder picks the level
        level: if codec == MfCodec::H264 { s.h264_level } else { None },
        bframes: if profile == 66 { 0 } else { 1 },
    })
}

/// The name an export reports for an encoder MFT, from its hardware vendor ID
/// (`MFT_ENUM_HARDWARE_VENDOR_ID_Attribute`, `VEN_1002` style) or, without one, its friendly name.
pub fn encoder_label(vendor_id: Option<&str>, friendly: &str) -> &'static str {
    const AMD: &str = "AMD AMF (Media Foundation)";
    const INTEL: &str = "Intel Quick Sync (Media Foundation)";
    const NVIDIA: &str = "NVIDIA NVENC (Media Foundation)";
    const QUALCOMM: &str = "Qualcomm (Media Foundation)";
    let vendor = vendor_id.map(|v| v.trim().to_ascii_uppercase());
    match vendor.as_deref().map(|v| v.strip_prefix("VEN_").unwrap_or(v)) {
        Some("1002" | "1022") => return AMD,
        Some("8086") => return INTEL,
        Some("10DE") => return NVIDIA,
        Some("5143" | "4D4F4351" | "QCOM") => return QUALCOMM,
        _ => {}
    }
    let name = friendly.to_ascii_lowercase();
    if name.contains("amd") || name.contains("amf") || name.contains("radeon") {
        AMD
    } else if name.contains("intel") || name.contains("quick sync") || name.contains("quicksync") {
        INTEL
    } else if name.contains("nvidia") || name.contains("nvenc") {
        NVIDIA
    } else if name.contains("qualcomm") {
        QUALCOMM
    } else {
        "Media Foundation hardware encoder"
    }
}

/// The PCI vendor number in a hardware vendor ID (`VEN_1002` is 0x1002): whose adapter the encoder runs on.
pub fn pci_vendor(vendor_id: &str) -> Option<u32> {
    let id = vendor_id.trim().to_ascii_uppercase();
    u32::from_str_radix(id.strip_prefix("VEN_").unwrap_or(&id), 16).ok()
}

/// Bytes of an NV12 picture of `w` x `h` (even) pixels: the luma plane, then half-height
/// interleaved Cb / Cr.
pub fn nv12_len(w: usize, h: usize) -> usize {
    w.saturating_mul(h).saturating_add(w.saturating_mul(h / 2))
}

/// Planar 8-bit 4:2:0 (`u`, `v` at half size) as NV12 in `out` (resized to [`nv12_len`]), rows of
/// `w` bytes (the stride of the encoder's input type). `w` and `h` must be even and nonzero.
pub fn planar_to_nv12(y: &[u8], u: &[u8], v: &[u8], w: usize, h: usize, out: &mut Vec<u8>) -> Result<(), String> {
    if w == 0 || h == 0 || !w.is_multiple_of(2) || !h.is_multiple_of(2) {
        return Err("NV12 needs nonzero even dimensions".into());
    }
    let (luma, chroma) = (w * h, (w / 2) * (h / 2));
    if y.len() < luma || u.len() < chroma || v.len() < chroma {
        return Err("the picture is smaller than the encoder's size".into());
    }
    out.clear();
    out.reserve(nv12_len(w, h));
    out.extend_from_slice(&y[..luma]);
    for (cb, cr) in u[..chroma].iter().zip(&v[..chroma]) {
        out.push(*cb);
        out.push(*cr);
    }
    Ok(())
}

/// Media Foundation time units per second (100 ns).
const HNS: i128 = 10_000_000;

/// The sample time (100 ns units) of frame `index` at `fps`, rounded to the nearest unit.
pub fn frame_time(index: u64, fps: (u32, u32)) -> i64 {
    if fps.0 == 0 {
        return 0;
    }
    let (num, den) = (i128::from(fps.0), i128::from(fps.1));
    let t = (i128::from(index) * den * HNS * 2 + num) / (num * 2);
    i64::try_from(t).unwrap_or(i64::MAX)
}

/// The frame a sample time (100 ns units) belongs to at `fps`: the inverse of [`frame_time`]
/// (nearest frame; encoders may round the times they hand back).
pub fn frame_index(time: i64, fps: (u32, u32)) -> i64 {
    if fps.1 == 0 {
        return 0;
    }
    let (num, den) = (i128::from(fps.0), i128::from(fps.1));
    let d = den * HNS;
    let t = i128::from(time) * num;
    let i = if t >= 0 { (t * 2 + d) / (d * 2) } else { -((-t * 2 + d) / (d * 2)) };
    i64::try_from(i).unwrap_or(if i < 0 { i64::MIN } else { i64::MAX })
}

/// The NAL units of an Annex B byte stream (start codes `00 00 01` / `00 00 00 01`; trailing zero
/// bytes belong to the next start code).
pub fn annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0usize;
    while let Some(w) = data.get(i..i.saturating_add(3)) {
        if w == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map_or(data.len(), |n| n.saturating_sub(3));
        while e > s && data.get(e - 1) == Some(&0) {
            e -= 1;
        }
        if let Some(n) = data.get(s..e).filter(|n| !n.is_empty()) {
            out.push(n);
        }
    }
    out
}

/// The NAL unit type of a NAL unit (`None` when it is too short to have a header).
pub fn nal_type(codec: MfCodec, nal: &[u8]) -> Option<u8> {
    match codec {
        MfCodec::H264 => nal.first().map(|b| b & 0x1f),
        MfCodec::Hevc => match nal {
            [b, _, ..] => Some((b >> 1) & 0x3f),
            _ => None,
        },
    }
}

/// The parameter sets of a stream (NAL units with their headers, no start codes); `vps` is empty
/// for H.264.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParameterSets {
    pub vps: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

impl ParameterSets {
    /// The first VPS (HEVC) / SPS / PPS among `nals`, when all the codec needs are there.
    pub fn find(codec: MfCodec, nals: &[&[u8]]) -> Option<ParameterSets> {
        let find = |t: u8| nals.iter().find(|n| nal_type(codec, n) == Some(t)).map(|n| n.to_vec());
        match codec {
            MfCodec::H264 => Some(ParameterSets { vps: Vec::new(), sps: find(7)?, pps: find(8)? }),
            MfCodec::Hevc => Some(ParameterSets { vps: find(32)?, sps: find(33)?, pps: find(34)? }),
        }
    }

    /// The parameter sets of an `MF_MT_MPEG_SEQUENCE_HEADER` blob (Annex B), if complete.
    pub fn from_sequence_header(codec: MfCodec, blob: &[u8]) -> Option<ParameterSets> {
        ParameterSets::find(codec, &annex_b_nals(blob))
    }
}

/// One encoded picture as an MP4 sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessUnit {
    /// 4-byte length-prefixed NAL units, without parameter sets, access unit delimiters or
    /// end-of-sequence / end-of-stream markers (the parameter sets live in the `avcC` / `hvcC`).
    pub data: Vec<u8>,
    /// An IDR (H.264) / IDR or BLA (HEVC) picture: an MP4 sync sample.
    pub key: bool,
    /// Parameter sets the encoder wrote in band, when it wrote a complete set.
    pub params: Option<ParameterSets>,
}

/// An Annex B access unit from the encoder as an MP4 sample. Errors on output without picture data.
pub fn access_unit(codec: MfCodec, annex_b: &[u8]) -> Result<AccessUnit, String> {
    let nals = annex_b_nals(annex_b);
    if nals.is_empty() {
        return Err("the encoder produced no NAL units".into());
    }
    let params = ParameterSets::find(codec, &nals);
    let mut data = Vec::with_capacity(annex_b.len());
    let mut key = false;
    for n in nals {
        let Some(t) = nal_type(codec, n) else { continue };
        let dropped = match codec {
            MfCodec::H264 => matches!(t, 7..=11),
            MfCodec::Hevc => matches!(t, 32..=37),
        };
        if dropped {
            continue;
        }
        key |= match codec {
            MfCodec::H264 => t == 5,
            MfCodec::Hevc => (16..=20).contains(&t),
        };
        let len = u32::try_from(n.len()).map_err(|_| "a NAL unit longer than 4 GiB".to_string())?;
        data.extend_from_slice(&len.to_be_bytes());
        data.extend_from_slice(n);
    }
    if data.is_empty() {
        return Err("the encoder produced no picture data".into());
    }
    Ok(AccessUnit { data, key, params })
}

/// The decoding time (in frames) of the `k`-th picture out of an encoder that reorders by at most
/// `delay` pictures, checked against its presentation time `pts`: a picture shown before it can
/// be decoded means the encoder reorders more than it said.
pub fn decode_time(k: i64, delay: u32, pts: i64) -> Result<i64, String> {
    let dts = k.saturating_sub(i64::from(delay));
    if pts < dts {
        return Err(format!("the encoder reorders pictures more than the {delay} B-frame(s) it was set up for (picture {pts} came out {k}th)"));
    }
    Ok(dts)
}

/// `(pts - dts) × den` as an MP4 composition offset (saturating).
pub fn composition_offset(pts: i64, dts: i64, den: i64) -> i32 {
    let offset = pts.saturating_sub(dts).saturating_mul(den);
    i32::try_from(offset).unwrap_or(if offset < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_export::HardwareEncoding;

    fn ok() -> ExportSettings {
        ExportSettings { bitrate_kbps: 8000, keyframe_distance: Some(48), ..Default::default() }
    }

    #[test]
    fn takes_sdr_single_pass_mp4_and_maps_the_settings() {
        let c = config(Format::H264, 1920, 1080, FrameRate::FPS_24, &ok()).unwrap();
        assert_eq!((c.codec, c.width, c.height, c.fps, c.keyint), (MfCodec::H264, 1920, 1080, (24, 1), 48));
        assert_eq!((c.bitrate_kbps, c.max_bitrate_kbps, c.rate_control), (8000, 12000, RateControl::PeakConstrainedVbr));
        assert_eq!((c.bitrate_bps(), c.max_bitrate_bps()), (8_000_000, 12_000_000));
        let cbr = ExportSettings { bitrate_mode: BitrateMode::Cbr, max_bitrate_kbps: Some(9000), ..ok() };
        let c = config(Format::H264, 1920, 1080, FrameRate::FPS_24, &cbr).unwrap();
        assert_eq!((c.rate_control, c.rate_control.code(), c.max_bitrate_kbps), (RateControl::Cbr, 0, 9000));
        // profiles: Baseline has no B-frames
        for (p, code, b) in [(H264Profile::Baseline, 66, 0), (H264Profile::Main, 77, 1), (H264Profile::High, 100, 1)] {
            let c = config(Format::H264, 640, 360, FrameRate::FPS_24, &ExportSettings { h264_profile: p, ..ok() }).unwrap();
            assert_eq!((c.profile, c.bframes), (code, b));
        }
        // H.265: Main, the H.264 level means nothing; the toggle does not matter (the factory decides)
        let h = ExportSettings { format: Format::Hevc, h264_level: Some(41), hardware_encoding: HardwareEncoding::Off, ..ok() };
        let c = config(Format::Hevc, 1280, 720, FrameRate::FPS_24, &h).unwrap();
        assert_eq!((c.codec, c.profile, c.level), (MfCodec::Hevc, 1, None));
        let c = config(Format::H264, 1280, 720, FrameRate::FPS_24, &ExportSettings { h264_level: Some(41), ..ok() }).unwrap();
        assert_eq!(c.level, Some(41));
        // default GOP: two seconds
        let c = config(Format::H264, 640, 360, FrameRate { num: 30000, den: 1001 }, &ExportSettings { keyframe_distance: None, ..ok() }).unwrap();
        assert_eq!(c.keyint, 60);
        // the bitrate ceiling does not wrap
        let c = config(Format::H264, 640, 360, FrameRate::FPS_24, &ExportSettings { bitrate_kbps: u32::MAX, ..ok() }).unwrap();
        assert_eq!((c.max_bitrate_kbps, c.bitrate_bps()), (u32::MAX, u32::MAX));
    }

    #[test]
    fn declines_what_the_other_hardware_encoders_decline() {
        for format in [Format::H264, Format::Hevc] {
            let base = ExportSettings { format, ..ok() };
            for (what, s) in [
                ("PQ", ExportSettings { signal: ColorSignal::PQ, ..base.clone() }),
                ("HLG", ExportSettings { signal: ColorSignal::HLG, ..base.clone() }),
                ("an unwritable colour signal", ExportSettings { signal: ColorSignal { primaries: 9, transfer: 1, matrix: 1 }, ..base.clone() }),
                ("two-pass", ExportSettings { bitrate_mode: BitrateMode::Vbr2Pass, ..base.clone() }),
                ("analysis pass", ExportSettings { h264_pass: H264Pass::First, ..base.clone() }),
                ("CRF", ExportSettings { bitrate_mode: BitrateMode::Crf, ..base.clone() }),
                ("interlaced", ExportSettings { field_order: FieldOrder::UpperFirst, ..base.clone() }),
                ("non-square pixels", ExportSettings { pixel_aspect: Some((4, 3)), ..base.clone() }),
                ("MXF", ExportSettings { format: Format::MxfOp1a, ..base.clone() }),
            ] {
                assert!(config(format, 1280, 720, FrameRate::FPS_24, &s).is_err(), "{format:?}: {what}");
            }
            // square pixels written as n:n are fine
            assert!(config(format, 1280, 720, FrameRate::FPS_24, &ExportSettings { pixel_aspect: Some((1, 1)), ..base.clone() }).is_ok());
            for (w, h) in [(641, 360), (640, 361), (0, 360), (640, 0), (70_000, 64), (64, 70_000)] {
                assert!(config(format, w, h, FrameRate::FPS_24, &base).is_err(), "{w}x{h}");
            }
            for rate in [FrameRate { num: 0, den: 1 }, FrameRate { num: 24, den: 0 }, FrameRate { num: -24, den: 1 }, FrameRate { num: i64::MAX, den: 1 }] {
                assert!(config(format, 1280, 720, rate, &base).is_err(), "{rate:?}");
            }
        }
        assert!(config(Format::H264, 640, 360, FrameRate::FPS_24, &ExportSettings { h264_intra_only: true, ..ok() }).is_err());
        assert!(config(Format::H264, 640, 360, FrameRate::FPS_24, &ExportSettings { h264_profile: H264Profile::High10, ..ok() }).is_err());
        // all-intra is an H.264 setting
        let h = ExportSettings { format: Format::Hevc, h264_intra_only: true, ..ok() };
        assert!(config(Format::Hevc, 640, 360, FrameRate::FPS_24, &h).is_ok());
        assert!(config(Format::ProRes, 640, 360, FrameRate::FPS_24, &ok()).is_err());
    }

    #[test]
    fn names_the_vendor() {
        assert_eq!(encoder_label(Some("VEN_1002"), "AMDh264Encoder"), "AMD AMF (Media Foundation)");
        assert_eq!(encoder_label(Some("ven_8086"), "whatever"), "Intel Quick Sync (Media Foundation)");
        assert_eq!(encoder_label(Some("VEN_10DE"), "NVIDIA H.264 Encoder MFT"), "NVIDIA NVENC (Media Foundation)");
        assert_eq!(encoder_label(Some("VEN_4D4F4351"), "x"), "Qualcomm (Media Foundation)");
        // no vendor ID: the friendly name
        assert_eq!(encoder_label(None, "AMDh265Encoder"), "AMD AMF (Media Foundation)");
        assert_eq!(encoder_label(Some(""), "Intel® Quick Sync Video H.264 Encoder MFT"), "Intel Quick Sync (Media Foundation)");
        assert_eq!(encoder_label(None, "Intel® Hardware H265 Encoder MFT"), "Intel Quick Sync (Media Foundation)");
        assert_eq!(encoder_label(Some("VEN_1234"), "Some Encoder"), "Media Foundation hardware encoder");
    }

    #[test]
    fn interleaves_chroma_into_nv12() {
        let (w, h) = (4, 2);
        let y: Vec<u8> = (0..8).collect();
        let (u, v) = ([100, 101], [200, 201]);
        let mut out = Vec::new();
        planar_to_nv12(&y, &u, &v, w, h, &mut out).unwrap();
        assert_eq!(out, [0, 1, 2, 3, 4, 5, 6, 7, 100, 200, 101, 201]);
        assert_eq!(out.len(), nv12_len(w, h));
        // reused buffers are resized, not appended to
        planar_to_nv12(&y, &u, &v, w, h, &mut out).unwrap();
        assert_eq!(out.len(), 12);
        assert!(planar_to_nv12(&y, &u, &v, 3, 2, &mut out).is_err());
        assert!(planar_to_nv12(&y[..7], &u, &v, w, h, &mut out).is_err());
        assert!(planar_to_nv12(&y, &u[..1], &v, w, h, &mut out).is_err());
        // the export's own conversion feeds it
        let rgba = vec![255u8; 16 * 8 * 4];
        let (mut yy, mut uu, mut vv) = (Vec::new(), Vec::new(), Vec::new());
        filmcraft_export::rgba_to_yuv420_8(&rgba, 16, 8, &mut yy, &mut uu, &mut vv);
        planar_to_nv12(&yy, &uu, &vv, 16, 8, &mut out).unwrap();
        assert_eq!(out.len(), 16 * 8 * 3 / 2);
        assert_eq!(out[0], 235, "white is limited-range 235");
        assert_eq!(&out[128..130], [128, 128], "neutral chroma");
    }

    #[test]
    fn frame_times_round_trip() {
        for fps in [(24, 1), (30000, 1001), (24000, 1001), (60, 1), (120000, 1001), (25, 1)] {
            for i in [0u64, 1, 2, 3, 1000, 123_456, 10_000_000] {
                assert_eq!(frame_index(frame_time(i, fps), fps), i as i64, "{fps:?} {i}");
                // a time rounded by a unit either way still lands on the frame
                assert_eq!(frame_index(frame_time(i, fps) + 1, fps), i as i64);
                assert_eq!(frame_index(frame_time(i, fps) - 1, fps).max(0), i as i64);
            }
        }
        assert_eq!(frame_time(1, (24, 1)), 416_667);
        assert_eq!(frame_time(1, (30000, 1001)), 333_667);
        assert_eq!((frame_time(5, (0, 1)), frame_index(5, (24, 0))), (0, 0));
        assert_eq!(frame_index(-416_667, (24, 1)), -1);
    }

    #[test]
    fn annex_b_output_becomes_samples_and_parameter_sets() {
        // H.264: AUD, SPS, PPS, SEI, IDR slice, with 3- and 4-byte start codes and trailing zeros
        let au = [0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0, 0, 1, 0x68, 0xee, 0x3c, 0, 0, 1, 0x06, 5, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0, 0];
        let a = access_unit(MfCodec::H264, &au).unwrap();
        assert!(a.key);
        assert_eq!(a.data, [0, 0, 0, 2, 0x06, 5, 0, 0, 0, 3, 0x65, 0x88, 0x84]);
        assert_eq!(a.params, Some(ParameterSets { vps: vec![], sps: vec![0x67, 0x64, 0, 0x1f], pps: vec![0x68, 0xee, 0x3c] }));
        // a P slice: not a sync sample, no parameter sets
        let p = access_unit(MfCodec::H264, &[0, 0, 1, 0x41, 0x9a, 0x02]).unwrap();
        assert_eq!((p.key, p.params, p.data), (false, None, vec![0, 0, 0, 3, 0x41, 0x9a, 0x02]));
        // end of sequence / stream are dropped too
        assert_eq!(access_unit(MfCodec::H264, &[0, 0, 1, 0x41, 1, 0, 0, 1, 0x0a, 0, 0, 1, 0x0b]).unwrap().data, [0, 0, 0, 2, 0x41, 1]);
        // HEVC: VPS, SPS, PPS, IDR_W_RADL (19)
        let hevc = [0, 0, 0, 1, 0x40, 1, 0xaa, 0, 0, 0, 1, 0x42, 1, 0xbb, 0, 0, 0, 1, 0x44, 1, 0xcc, 0, 0, 0, 1, 0x26, 1, 0xaf, 0x10];
        let h = access_unit(MfCodec::Hevc, &hevc).unwrap();
        assert!(h.key);
        assert_eq!(h.data, [0, 0, 0, 4, 0x26, 1, 0xaf, 0x10]);
        assert_eq!(h.params.unwrap(), ParameterSets { vps: vec![0x40, 1, 0xaa], sps: vec![0x42, 1, 0xbb], pps: vec![0x44, 1, 0xcc] });
        // HEVC TRAIL_R (1) and CRA (21) are not sync samples here
        assert!(!access_unit(MfCodec::Hevc, &[0, 0, 1, 0x02, 1, 7]).unwrap().key);
        assert!(!access_unit(MfCodec::Hevc, &[0, 0, 1, 0x2a, 1, 7]).unwrap().key);
        // nothing to write is an error
        for bad in [&[][..], &[1, 2, 3], &[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2]] {
            assert!(access_unit(MfCodec::H264, bad).is_err(), "{bad:?}");
        }
        // the output type's sequence header
        let seq = [0, 0, 0, 1, 0x67, 0x4d, 0, 0, 0, 1, 0x68, 0xce];
        assert_eq!(ParameterSets::from_sequence_header(MfCodec::H264, &seq).unwrap().sps, [0x67, 0x4d]);
        assert!(ParameterSets::from_sequence_header(MfCodec::H264, &seq[..6]).is_none());
        assert!(ParameterSets::from_sequence_header(MfCodec::Hevc, &seq).is_none());
    }

    #[test]
    fn decode_times_follow_the_declared_reordering() {
        // I P B P B with one B-frame: pts 0 2 1 4 3
        let pts = [0, 2, 1, 4, 3];
        let dts: Vec<i64> = pts.iter().enumerate().map(|(k, p)| decode_time(k as i64, 1, *p).unwrap()).collect();
        assert_eq!(dts, [-1, 0, 1, 2, 3]);
        assert_eq!(composition_offset(2, 0, 1001), 2002);
        // without B-frames the same order is an error that says so
        assert!(decode_time(2, 0, 1).is_err());
        assert_eq!(decode_time(3, 0, 3), Ok(3));
        assert_eq!(composition_offset(i64::MAX, i64::MIN, 1001), i32::MAX);
        assert_eq!(composition_offset(i64::MIN, i64::MAX, 1001), i32::MIN);
    }
}
