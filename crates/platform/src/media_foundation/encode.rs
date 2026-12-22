//! The Media Foundation side of the Windows hardware encoder: finding a hardware H.264 / HEVC
//! encoder MFT (AMD AMF, Intel Quick Sync, ...), configuring it (media types, `ICodecAPI` rate
//! control) and driving it with the asynchronous MFT model.
//!
//! Hardware encoder MFTs are asynchronous: after `MF_TRANSFORM_ASYNC_UNLOCK` they ask for input
//! (`METransformNeedInput`) and announce output (`METransformHaveOutput`) through their
//! `IMFMediaEventGenerator`. The events are polled (`MF_EVENT_FLAG_NO_WAIT`) on the export's own
//! thread, so no Rust callback is registered and a stuck driver ends the export with a timeout
//! error instead of hanging it. Pictures go in as system-memory NV12 samples; the output is the
//! encoder's Annex B access units with their sample times, which `export` turns into MP4 samples.
//!
//! FFI module (docs/adr/0001-platform-ffi.md): every `unsafe` block has a `// SAFETY:` comment,
//! the public items are safe and return `Result<_, String>`.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate, IMFDXGIDeviceManager,
    IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform, MEError, METransformDrainComplete, METransformHaveOutput, METransformNeedInput,
    MF_E_NO_EVENTS_AVAILABLE, MF_E_NO_MORE_TYPES, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_LEVEL,
    MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MFMediaType_Video, MFNominalRange_16_235, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709,
    MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_UI4};
use windows::core::{GUID, Interface};

use super::gpu::{ensure_com, vendor_manager};
use super::mft::{self, MfApi};
use crate::mf_encode::{self, EncodeConfig, MfCodec};

/// How long the encoder may take to ask for the next picture or to finish draining before the
/// export ends with an error (a lost device, a stuck driver).
const TIMEOUT: Duration = Duration::from_secs(20);
/// Pause between event polls while waiting.
const POLL: Duration = Duration::from_micros(250);

/// One picture out of the encoder.
pub struct Output {
    /// The access unit, Annex B.
    pub data: Vec<u8>,
    /// Its sample (presentation) time, 100 ns units.
    pub time: i64,
}

/// A hardware encoder MFT configured for one export.
pub struct Session {
    api: &'static MfApi,
    activate: IMFActivate,
    transform: IMFTransform,
    /// The Direct3D device the MFT was given: it must outlive the MFT's use of it.
    _manager: Option<IMFDXGIDeviceManager>,
    events: IMFMediaEventGenerator,
    input_id: u32,
    output_id: u32,
    /// The MFT's friendly name, for logs and errors.
    name: String,
    /// What the export reports ([`mf_encode::encoder_label`]).
    label: &'static str,
    /// `METransformNeedInput` events not answered yet.
    need_input: u32,
    /// The MFT allocates its output samples (otherwise we hand it one of `output_size` bytes).
    provides_samples: bool,
    output_size: u32,
    /// Bytes of one uncompressed picture: the least an output buffer of ours holds.
    picture_size: u32,
    /// `MF_MT_MPEG_SEQUENCE_HEADER` of the output type, once the MFT has one.
    sequence_header: Option<Vec<u8>>,
    /// Pictures the output may be reordered by (B-frames).
    delay: u32,
    /// The stream was drained ([`Session::finish`]).
    finished: bool,
}

// SAFETY: hardware encoder MFTs are free-threaded COM objects; a `Session` is only used through
// `&mut` / `&` of its owning encoder, one thread at a time (each call starts with `ensure_com`).
unsafe impl Send for Session {}

/// A `VT_UI4` VARIANT.
fn variant_u32(v: u32) -> VARIANT {
    let mut var = VARIANT::default();
    // SAFETY: writes the discriminant and the matching union member of a zeroed VARIANT (no
    // resources are owned by a VT_UI4 value).
    unsafe {
        (*var.Anonymous.Anonymous).vt = VT_UI4;
        (*var.Anonymous.Anonymous).Anonymous.ulVal = v;
    }
    var
}

/// A `VT_BOOL` VARIANT.
fn variant_bool(v: bool) -> VARIANT {
    let mut var = VARIANT::default();
    // SAFETY: as in `variant_u32`; VARIANT_TRUE is -1.
    unsafe {
        (*var.Anonymous.Anonymous).vt = VT_BOOL;
        (*var.Anonymous.Anonymous).Anonymous.boolVal = windows::Win32::Foundation::VARIANT_BOOL(if v { -1 } else { 0 });
    }
    var
}

/// The `u32` in a VARIANT (`VT_UI4` / `VT_I4` / `VT_UI8`...), if it holds one.
fn variant_as_u32(var: &VARIANT) -> Option<u32> {
    // SAFETY: reads the union member the discriminant says is there.
    unsafe {
        let inner = &var.Anonymous.Anonymous;
        match inner.vt.0 {
            19 => Some(inner.Anonymous.ulVal),
            3 => u32::try_from(inner.Anonymous.lVal).ok(),
            21 => u32::try_from(inner.Anonymous.ullVal).ok(),
            20 => u32::try_from(inner.Anonymous.llVal).ok(),
            _ => None,
        }
    }
}

/// `MF_MT_FRAME_SIZE` / `MF_MT_FRAME_RATE` / `MF_MT_PIXEL_ASPECT_RATIO` packing.
fn pack(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

impl Session {
    /// Open the first hardware encoder MFT that takes `cfg`, or say why none does.
    pub fn open(cfg: &EncodeConfig) -> Result<Session, String> {
        ensure_com()?;
        let api = mft::api()?;
        let subtype = match cfg.codec {
            MfCodec::H264 => MFVideoFormat_H264,
            MfCodec::Hevc => MFVideoFormat_HEVC,
        };
        let candidates = api.hardware_encoders(subtype)?;
        if candidates.is_empty() {
            return Err(format!("no hardware {} encoder MFT (GPU driver)", cfg.codec.label()));
        }
        let mut reasons = Vec::new();
        for a in candidates {
            let name = mft::friendly_name(&a).unwrap_or_else(|| "an encoder MFT".into());
            let vendor = mft::vendor_id(&a);
            // NVIDIA's own MFT opens NVENC with another version of its API, and the driver then refuses ours (error 15)
            // for as long as the program runs. What our NVENC encoder declines, this one is not to try
            if vendor.as_deref().and_then(mf_encode::pci_vendor) == Some(0x10DE) && crate::nvenc::driver() {
                reasons.push(format!("{name}: left to the NVENC encoder"));
                continue;
            }
            let label = mf_encode::encoder_label(vendor.as_deref(), &name);
            // on its own vendor's GPU first, then on whichever it picks itself
            let manager = vendor.as_deref().and_then(mf_encode::pci_vendor).and_then(|v| vendor_manager(api, v));
            for m in manager.map(Some).into_iter().chain([None]) {
                match Self::configure(api, &a, cfg, &name, m) {
                    Ok(mut s) => {
                        log::info!("hardware {} encoding: {name} ({label})", cfg.codec.label());
                        s.label = label;
                        return Ok(s);
                    }
                    Err(e) => {
                        // SAFETY: plain COM call on a live interface; releases what `ActivateObject` made.
                        let _ = unsafe { a.ShutdownObject() };
                        reasons.push(format!("{name}: {e}"));
                    }
                }
            }
        }
        Err(reasons.join("; "))
    }

    fn configure(
        api: &'static MfApi,
        activate: &IMFActivate,
        cfg: &EncodeConfig,
        name: &str,
        manager: Option<IMFDXGIDeviceManager>,
    ) -> Result<Session, String> {
        // SAFETY: plain COM calls on live interfaces.
        let transform: IMFTransform = unsafe { activate.ActivateObject() }.map_err(|e| format!("cannot be created: {e}"))?;
        // SAFETY: plain COM calls on live interfaces.
        unsafe {
            let attrs = transform.GetAttributes().map_err(|e| format!("no attributes: {e}"))?;
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
                return Err("synchronous hardware encoder MFTs are not supported".into());
            }
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).map_err(|e| format!("cannot be unlocked: {e}"))?;
            if let Some(m) = &manager {
                if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                    return Err("does not take a Direct3D 11 device".into());
                }
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize).map_err(|e| format!("refused its GPU's device: {e}"))?;
            }
        }
        let events: IMFMediaEventGenerator = transform.cast().map_err(|e| format!("has no event generator: {e}"))?;
        let (mut input_ids, mut output_ids) = ([0u32], [0u32]);
        // SAFETY: two one-element arrays for the one input and one output stream; E_NOTIMPL means
        // the streams are numbered from 0.
        let (input_id, output_id) = match unsafe { transform.GetStreamIDs(&mut input_ids, &mut output_ids) } {
            Ok(()) => (input_ids[0], output_ids[0]),
            Err(_) => (0, 0),
        };
        let delay = set_codec_api(&transform, cfg, name);
        let mut s = Session {
            api,
            activate: activate.clone(),
            transform,
            _manager: manager,
            events,
            input_id,
            output_id,
            name: name.to_string(),
            label: "Media Foundation hardware encoder",
            need_input: 0,
            provides_samples: false,
            output_size: 0,
            picture_size: u32::try_from(mf_encode::nv12_len(cfg.width as usize, cfg.height as usize)).unwrap_or(u32::MAX),
            sequence_header: None,
            delay,
            finished: false,
        };
        s.set_output_type(cfg)?;
        s.set_input_type(cfg)?;
        s.read_output_info()?;
        // SAFETY: plain COM calls on live interfaces.
        unsafe {
            s.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(|e| format!("cannot start streaming: {e}"))?;
            s.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(|e| format!("cannot start the stream: {e}"))?;
        }
        Ok(s)
    }

    fn set_output_type(&mut self, cfg: &EncodeConfig) -> Result<(), String> {
        let subtype = match cfg.codec {
            MfCodec::H264 => MFVideoFormat_H264,
            MfCodec::Hevc => MFVideoFormat_HEVC,
        };
        let make = |with_level: bool| -> Result<IMFMediaType, String> {
            let t = self.api.media_type()?;
            // SAFETY: plain COM calls on a live interface.
            unsafe {
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
                t.SetGUID(&MF_MT_SUBTYPE, &subtype).map_err(|e| e.to_string())?;
                t.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate_bps()).map_err(|e| e.to_string())?;
                t.SetUINT32(&MF_MT_MPEG2_PROFILE, cfg.profile).map_err(|e| e.to_string())?;
                if let (true, Some(level)) = (with_level, cfg.level) {
                    t.SetUINT32(&MF_MT_MPEG2_LEVEL, u32::from(level)).map_err(|e| e.to_string())?;
                }
            }
            set_video_attrs(&t, cfg)?;
            Ok(t)
        };
        let t = make(true)?;
        // SAFETY: plain COM call on live interfaces.
        let r = unsafe { self.transform.SetOutputType(self.output_id, &t, 0) };
        if let Err(e) = r {
            if cfg.level.is_none() {
                return Err(format!("does not take this output ({}x{}, profile {}): {e}", cfg.width, cfg.height, cfg.profile));
            }
            // some encoders refuse a level they would pick themselves
            log::info!("{}: refused H.264 level {:?} ({e}); letting it choose", self.name, cfg.level);
            let t = make(false)?;
            // SAFETY: plain COM call on live interfaces.
            unsafe { self.transform.SetOutputType(self.output_id, &t, 0) }
                .map_err(|e| format!("does not take this output ({}x{}, profile {}): {e}", cfg.width, cfg.height, cfg.profile))?;
        }
        self.read_sequence_header();
        Ok(())
    }

    fn set_input_type(&self, cfg: &EncodeConfig) -> Result<(), String> {
        // the encoder's own NV12 type, completed with the picture's size and rate
        let mut chosen = None;
        for i in 0..64 {
            // SAFETY: plain COM calls on live interfaces.
            match unsafe { self.transform.GetInputAvailableType(self.input_id, i) } {
                // SAFETY: plain COM call on a live interface.
                Ok(t) if unsafe { t.GetGUID(&MF_MT_SUBTYPE) }.ok() == Some(MFVideoFormat_NV12) => {
                    chosen = Some(t);
                    break;
                }
                Ok(_) => {}
                Err(e) if e.code() == MF_E_NO_MORE_TYPES => break,
                Err(_) => break,
            }
        }
        let t = match chosen {
            Some(t) => t,
            None => {
                let t = self.api.media_type()?;
                // SAFETY: plain COM calls on a live interface.
                unsafe {
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
                    t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).map_err(|e| e.to_string())?;
                }
                t
            }
        };
        set_video_attrs(&t, cfg)?;
        // SAFETY: plain COM calls on live interfaces.
        unsafe {
            t.SetUINT32(&MF_MT_DEFAULT_STRIDE, cfg.width).map_err(|e| e.to_string())?;
            self.transform.SetInputType(self.input_id, &t, 0).map_err(|e| format!("does not take NV12 input of {}x{}: {e}", cfg.width, cfg.height))
        }
    }

    fn read_output_info(&mut self) -> Result<(), String> {
        // SAFETY: plain COM call on a live interface.
        let info = unsafe { self.transform.GetOutputStreamInfo(self.output_id) }.map_err(|e| format!("no output stream info: {e}"))?;
        self.provides_samples = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
        self.output_size = info.cbSize;
        Ok(())
    }

    /// Keep the output type's `MF_MT_MPEG_SEQUENCE_HEADER`, when it has one.
    fn read_sequence_header(&mut self) {
        // SAFETY: plain COM calls on live interfaces; `GetAllocatedBlob` returns CoTaskMem memory of
        // `len` bytes that is copied and then freed here.
        unsafe {
            let Ok(t) = self.transform.GetOutputCurrentType(self.output_id) else { return };
            let (mut p, mut len) = (std::ptr::null_mut::<u8>(), 0u32);
            if t.GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut p, &mut len).is_ok() && !p.is_null() {
                let blob = std::slice::from_raw_parts(p, len as usize).to_vec();
                CoTaskMemFree(Some(p as *const std::ffi::c_void));
                if !blob.is_empty() {
                    self.sequence_header = Some(blob);
                }
            }
        }
    }

    /// What the export reports this encoder as.
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// The MFT's friendly name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The output type's sequence header (Annex B parameter sets), when the MFT gave one.
    pub fn sequence_header(&self) -> Option<&[u8]> {
        self.sequence_header.as_deref()
    }

    /// Pictures the output may be reordered by (B-frames).
    pub fn delay(&self) -> u32 {
        self.delay
    }

    /// The next event of the MFT without waiting: its type, or `None` when there is none.
    fn poll_event(&self) -> Result<Option<u32>, String> {
        // SAFETY: plain COM calls on live interfaces.
        unsafe {
            match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(ev) => {
                    let kind = ev.GetType().map_err(|e| format!("unreadable event: {e}"))?;
                    let status = ev.GetStatus().map_err(|e| format!("unreadable event: {e}"))?;
                    if kind == MEError.0 as u32 || status.is_err() {
                        return Err(format!("the encoder failed ({status:?}, event {kind})"));
                    }
                    Ok(Some(kind))
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => Ok(None),
                Err(e) => Err(format!("event queue failed: {e}")),
            }
        }
    }

    /// Handle one event: count input requests, collect output. Returns whether it was the end of a drain.
    fn handle(&mut self, kind: u32, out: &mut Vec<Output>) -> Result<bool, String> {
        if kind == METransformNeedInput.0 as u32 {
            self.need_input = self.need_input.saturating_add(1);
        } else if kind == METransformHaveOutput.0 as u32 {
            if let Some(o) = self.take_output()? {
                out.push(o);
            }
        } else if kind == METransformDrainComplete.0 as u32 {
            return Ok(true);
        }
        Ok(false)
    }

    /// Encode one NV12 picture (`mf_encode::nv12_len` bytes, rows of the picture's width) shown at
    /// `time` for `duration` (100 ns units). Returns the pictures that came out meanwhile.
    pub fn encode(&mut self, nv12: &[u8], time: i64, duration: i64) -> Result<Vec<Output>, String> {
        ensure_com()?;
        if self.finished {
            return Err("a picture after the end of the stream".into());
        }
        let sample = self.api.sample_of(nv12, time)?;
        // SAFETY: plain COM call on a live interface.
        unsafe { sample.SetSampleDuration(duration) }.map_err(|e| format!("cannot time the picture: {e}"))?;
        let mut out = Vec::new();
        let deadline = Instant::now() + TIMEOUT;
        while self.need_input == 0 {
            match self.poll_event()? {
                Some(kind) => {
                    self.handle(kind, &mut out)?;
                }
                None if Instant::now() > deadline => return Err(format!("no request for input in {} s", TIMEOUT.as_secs())),
                None => std::thread::sleep(POLL),
            }
        }
        // SAFETY: plain COM call on live interfaces; the MFT asked for input.
        unsafe { self.transform.ProcessInput(self.input_id, &sample, 0) }.map_err(|e| format!("ProcessInput failed: {e}"))?;
        self.need_input -= 1;
        // what is ready now, without waiting
        while let Some(kind) = self.poll_event()? {
            self.handle(kind, &mut out)?;
        }
        Ok(out)
    }

    /// End the stream: every picture still inside comes out.
    pub fn finish(&mut self) -> Result<Vec<Output>, String> {
        ensure_com()?;
        if self.finished {
            return Ok(Vec::new());
        }
        self.finished = true;
        // SAFETY: plain COM calls on a live interface.
        unsafe {
            self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, self.input_id as usize).map_err(|e| format!("end of stream failed: {e}"))?;
            self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, self.input_id as usize).map_err(|e| format!("drain failed: {e}"))?;
        }
        let mut out = Vec::new();
        let mut deadline = Instant::now() + TIMEOUT;
        loop {
            match self.poll_event()? {
                Some(kind) => {
                    if self.handle(kind, &mut out)? {
                        return Ok(out);
                    }
                    deadline = Instant::now() + TIMEOUT;
                }
                None if Instant::now() > deadline => return Err(format!("the drain did not finish in {} s", TIMEOUT.as_secs())),
                None => std::thread::sleep(POLL),
            }
        }
    }

    /// Take the picture a `METransformHaveOutput` announced (`None` after a format change).
    fn take_output(&mut self) -> Result<Option<Output>, String> {
        let ours = if self.provides_samples { None } else { Some(self.api.empty_sample(self.output_size.max(self.picture_size))?) };
        let mut buf = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: self.output_id, pSample: ManuallyDrop::new(ours), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
        let mut status = 0u32;
        // SAFETY: one output buffer descriptor (with our sample, or none when the MFT provides its
        // own) and a live status out-pointer.
        let r = unsafe { self.transform.ProcessOutput(0, &mut buf, &mut status) };
        // SAFETY: the descriptor's fields were initialised above and are only taken once; the MFT
        // may have filled them in even on failure, and dropping them releases those references.
        let (sample, _events) = unsafe { (ManuallyDrop::take(&mut buf[0].pSample), ManuallyDrop::take(&mut buf[0].pEvents)) };
        match r {
            Ok(()) => {
                let sample = sample.ok_or("the encoder produced no sample")?;
                Ok(Some(self.read_sample(&sample)?))
            }
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                // the encoder changed its output type: take the one it offers now
                // SAFETY: plain COM calls on live interfaces.
                unsafe {
                    let t = self.transform.GetOutputAvailableType(self.output_id, 0).map_err(|e| format!("no output type after a change: {e}"))?;
                    self.transform.SetOutputType(self.output_id, &t, 0).map_err(|e| format!("refused its own output type: {e}"))?;
                }
                self.read_sequence_header();
                self.read_output_info()?;
                Ok(None)
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) => Err(format!("ProcessOutput failed: {e}")),
        }
    }

    fn read_sample(&mut self, sample: &IMFSample) -> Result<Output, String> {
        if self.sequence_header.is_none() {
            // some encoders only describe their parameter sets once the first picture is out
            self.read_sequence_header();
        }
        // SAFETY: plain COM calls on live interfaces; `Lock` gives a readable block of `len` bytes
        // valid until `Unlock`, which is copied before unlocking.
        unsafe {
            let time = sample.GetSampleTime().map_err(|e| format!("an output without a time: {e}"))?;
            let buffer = sample.ConvertToContiguousBuffer().map_err(|e| format!("unreadable output: {e}"))?;
            let (mut p, mut len) = (std::ptr::null_mut::<u8>(), 0u32);
            buffer.Lock(&mut p, None, Some(&mut len)).map_err(|e| format!("cannot lock the output: {e}"))?;
            if p.is_null() {
                let _ = buffer.Unlock();
                return Err("the output buffer has no memory".into());
            }
            let data = std::slice::from_raw_parts(p, len as usize).to_vec();
            buffer.Unlock().map_err(|e| format!("cannot unlock the output: {e}"))?;
            Ok(Output { data, time })
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: plain COM calls on live interfaces; failures leave nothing to clean up.
        unsafe {
            if !self.finished {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            }
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activate.ShutdownObject();
        }
    }
}

/// Size, rate, scan, pixel aspect and the BT.709 limited-range description on a media type.
fn set_video_attrs(t: &IMFMediaType, cfg: &EncodeConfig) -> Result<(), String> {
    // SAFETY: plain COM calls on a live interface.
    unsafe {
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(cfg.width, cfg.height)).map_err(|e| e.to_string())?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(cfg.fps.0, cfg.fps.1)).map_err(|e| e.to_string())?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).map_err(|e| e.to_string())?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32).map_err(|e| e.to_string())?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32).map_err(|e| e.to_string())?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32).map_err(|e| e.to_string())?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Rate control, GOP and B-frames through `ICodecAPI` (before the media types, as Microsoft's
/// encoders want). A value the encoder refuses is logged and left at its default; the bitrate is
/// also on the output type (`MF_MT_AVG_BITRATE`). Returns the B-frames the encoder will use: the
/// value it reports, else what was asked for, at least one where B-frames are possible and the
/// encoder could not be asked (the decode times then allow one picture of reordering).
fn set_codec_api(transform: &IMFTransform, cfg: &EncodeConfig, name: &str) -> u32 {
    let Ok(api) = transform.cast::<ICodecAPI>() else {
        log::info!("{name}: no ICodecAPI; using its default rate control");
        return cfg.bframes.max(u32::from(cfg.profile != 66));
    };
    let set = |key: &GUID, value: VARIANT, what: &str| -> bool {
        // SAFETY: plain COM call; the VARIANT lives across it.
        match unsafe { api.SetValue(key, &value) } {
            Ok(()) => true,
            Err(e) => {
                log::info!("{name}: refused {what}: {e}");
                false
            }
        }
    };
    set(&CODECAPI_AVEncCommonRateControlMode, variant_u32(cfg.rate_control.code()), "the rate control mode");
    set(&CODECAPI_AVEncCommonMeanBitRate, variant_u32(cfg.bitrate_bps()), "the mean bitrate");
    if cfg.rate_control == mf_encode::RateControl::PeakConstrainedVbr {
        set(&CODECAPI_AVEncCommonMaxBitRate, variant_u32(cfg.max_bitrate_bps()), "the peak bitrate");
    }
    // a one-second buffer at the peak rate, as the NVENC path uses; this property counts bytes, not bits
    set(&CODECAPI_AVEncCommonBufferSize, variant_u32(cfg.max_bitrate_bps() / 8), "the buffer size");
    set(&CODECAPI_AVEncMPVGOPSize, variant_u32(cfg.keyint), "the GOP size");
    set(&CODECAPI_AVLowLatencyMode, variant_bool(false), "normal latency");
    let asked = set(&CODECAPI_AVEncMPVDefaultBPictureCount, variant_u32(cfg.bframes), "the B-frame count");
    // SAFETY: plain COM call on a live interface.
    let reported = unsafe { api.GetValue(&CODECAPI_AVEncMPVDefaultBPictureCount) }.ok().as_ref().and_then(variant_as_u32);
    match (reported, asked) {
        (Some(b), _) => b,
        (None, true) => cfg.bframes,
        (None, false) => cfg.bframes.max(u32::from(cfg.profile != 66)),
    }
}
