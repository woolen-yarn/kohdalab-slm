//! Device code → 24-bit RGB packing.
//!
//! Thorlabs EXULUS-SE1 takes 8-bit gray levels 0–255 over HDMI (User Guide
//! DOC-101781 §1.4.1); each code is sent as the gray pixel R = G = B = code.
//!
//! Santec SLM-200 DVI/HDMI 10-bit codes:
//!
//! 60 Hz follows SLM-200 manual v14.0 Table 6 (p. 58), as read from the
//! official PDF's search cache by the Codex session: for code `c`,
//! `R = (c >> 7) << 5`, `G = ((c >> 4) & 7) << 5`, `B = (c & 15) << 4`.
//!
//! 120 Hz (Table 7) is **not supported**: the public text extraction does not
//! fix every bit of the second frame, so it is refused rather than guessed.
//! A mode is only sent after the user confirms it on the device for the
//! selected model (`ModeConfirmation`).

use serde::{Deserialize, Serialize};
use slm_core::CodeFrame;

pub const ENCODING_PROVENANCE: &str = "60 Hz: Santec SLM-200 manual v14.0 Table 6 (p. 58), R=(c>>7)<<5, G=((c>>4)&7)<<5, B=(c&15)<<4. 120 Hz (Table 7): not supported, second-frame bits unconfirmed.";

/// Pixel packing of one device code into the video signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PixelEncoding {
    /// Santec SLM-200 10-bit, 60 Hz Table 6.
    #[serde(rename = "santec_table6")]
    SantecTable6,
    /// 8-bit gray, R = G = B = code (Thorlabs EXULUS).
    #[serde(rename = "gray8")]
    Gray8,
}

impl PixelEncoding {
    pub const ALL: [PixelEncoding; 2] = [PixelEncoding::Gray8, PixelEncoding::SantecTable6];

    /// Stable identifier (the serde name).
    pub fn id(self) -> &'static str {
        match self {
            PixelEncoding::SantecTable6 => "santec_table6",
            PixelEncoding::Gray8 => "gray8",
        }
    }

    pub fn max_code(self) -> u16 {
        match self {
            PixelEncoding::SantecTable6 => 1023,
            PixelEncoding::Gray8 => 255,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PixelEncoding::SantecTable6 => "10-bit RGB (Santec Table 6)",
            PixelEncoding::Gray8 => "8-bit gray (R = G = B)",
        }
    }
    fn pack(self, code: u16) -> [u8; 3] {
        match self {
            PixelEncoding::SantecTable6 => pack60(code),
            PixelEncoding::Gray8 => [code as u8; 3],
        }
    }
    fn unpack(self, rgb: [u8; 3]) -> Option<u16> {
        match self {
            PixelEncoding::SantecTable6 => unpack60(rgb),
            PixelEncoding::Gray8 => {
                (rgb[0] == rgb[1] && rgb[1] == rgb[2]).then_some(u16::from(rgb[0]))
            }
        }
    }
}

/// Video input mode recorded in the mode confirmation. What a mode means
/// (refresh rate, pixel packing, whether this build can send it) depends on
/// the SLM model; see [`VideoModeSpec`] and `ModelSpec::video_modes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InputMode {
    /// 30 Hz input (Thorlabs EXULUS-4K1).
    #[serde(rename = "30hz")]
    Hz30,
    /// 60 Hz input; one code per pixel.
    #[serde(rename = "60hz")]
    Hz60,
    /// 120 Hz input (Santec Table 7). Recognized so a config naming it is
    /// refused explicitly; never encoded.
    #[serde(rename = "120hz")]
    Hz120,
    /// 180 Hz frame boost (Thorlabs EXULUS-HD1). Refused; never encoded.
    #[serde(rename = "180hz")]
    Hz180,
    /// The one mode of a Custom SLM: refresh rate and packing come from the
    /// profile (`CustomSlmSpec`), not from a fixed table.
    #[serde(rename = "custom")]
    Custom,
}

impl InputMode {
    pub fn short(self) -> &'static str {
        match self {
            InputMode::Hz30 => "30 Hz",
            InputMode::Hz60 => "60 Hz",
            InputMode::Hz120 => "120 Hz",
            InputMode::Hz180 => "180 Hz",
            InputMode::Custom => "Custom",
        }
    }
}

/// One input mode of one SLM model: what Windows must run and how a code is
/// packed. `unsupported_reason` is `Some` for modes this build refuses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoModeSpec {
    pub mode: InputMode,
    pub encoding: PixelEncoding,
    pub refresh_hz: f64,
    pub label: &'static str,
    pub unsupported_reason: Option<&'static str>,
}

impl VideoModeSpec {
    pub const fn supported(&self) -> bool {
        self.unsupported_reason.is_none()
    }
}

/// Largest code the 60 Hz Table 6 layout can carry (10 bit).
pub const MAX_CODE_60HZ: u16 = 1023;

/// `(r, g, b)` for one 60 Hz pixel (Table 6), or `None` if `code` exceeds
/// [`MAX_CODE_60HZ`]. Without the check, bit 10 and above would be truncated
/// by the `u8` red channel and a different, valid-looking code would be sent.
pub fn try_pack60(code: u16) -> Option<[u8; 3]> {
    if code > MAX_CODE_60HZ {
        return None;
    }
    Some([
        ((code >> 7) << 5) as u8,
        (((code >> 4) & 7) << 5) as u8,
        ((code & 15) << 4) as u8,
    ])
}

/// `(r, g, b)` for one 60 Hz pixel (Table 6).
///
/// # Panics
/// If `code > MAX_CODE_60HZ`; such a code has no Table 6 representation. Use
/// [`try_pack60`] for unchecked input, or [`encode_bgrx`], which validates
/// every code and reports its position.
pub fn pack60(code: u16) -> [u8; 3] {
    try_pack60(code).unwrap_or_else(|| {
        panic!("Code {code} is outside the 60 Hz Table 6 range 0–{MAX_CODE_60HZ}")
    })
}

/// Inverse of [`pack60`]; `None` if any bit outside the Table 6 layout is set.
pub fn unpack60(rgb: [u8; 3]) -> Option<u16> {
    if rgb[0] & 0x1F != 0 || rgb[1] & 0x1F != 0 || rgb[2] & 0x0F != 0 {
        return None;
    }
    Some((u16::from(rgb[0] >> 5) << 7) | (u16::from(rgb[1] >> 5) << 4) | u16::from(rgb[2] >> 4))
}

/// Top-down 32-bit BGRX buffer (Windows `BI_RGB` DIB memory order).
pub fn encode_bgrx(
    frame: &CodeFrame,
    video: &VideoModeSpec,
    max_code: u16,
) -> Result<Vec<u8>, String> {
    if let Some(reason) = video.unsupported_reason {
        return Err(reason.into());
    }
    let encoding = video.encoding;
    if max_code > encoding.max_code() {
        return Err(format!(
            "{} packs codes 0–{} only",
            encoding.label(),
            encoding.max_code()
        ));
    }
    let mut out = Vec::with_capacity(frame.data.len() * 4);
    for (index, &code) in frame.data.iter().enumerate() {
        if code > max_code {
            let x = index % frame.width as usize;
            let y = index / frame.width as usize;
            return Err(format!("Code {code} at ({x}, {y}) is outside 0–{max_code}"));
        }
        let [r, g, b] = encoding.pack(code);
        out.extend_from_slice(&[b, g, r, 0]);
    }
    Ok(out)
}

/// Decode a BGRX buffer back to codes (demo self-check).
pub fn decode_bgrx(
    buffer: &[u8],
    width: u32,
    height: u32,
    video: &VideoModeSpec,
) -> Result<CodeFrame, String> {
    if let Some(reason) = video.unsupported_reason {
        return Err(reason.into());
    }
    let encoding = video.encoding;
    let pixels = slm_core::frame::validate_raster(width, height)?;
    if buffer.len() != pixels * 4 {
        return Err("Encoded buffer size does not match the raster".into());
    }
    let mut data = Vec::with_capacity(pixels);
    for px in buffer.as_chunks::<4>().0 {
        data.push(
            encoding
                .unpack([px[2], px[1], px[0]])
                .ok_or_else(|| format!("Pixel is not valid {}", encoding.label()))?,
        );
    }
    CodeFrame::new(width, height, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SANTEC60: VideoModeSpec = VideoModeSpec {
        mode: InputMode::Hz60,
        encoding: PixelEncoding::SantecTable6,
        refresh_hz: 60.,
        label: "60 Hz",
        unsupported_reason: None,
    };
    const GRAY60: VideoModeSpec = VideoModeSpec {
        encoding: PixelEncoding::Gray8,
        ..SANTEC60
    };

    #[test]
    fn table6_examples() {
        assert_eq!(pack60(0), [0, 0, 0]);
        assert_eq!(pack60(1), [0, 0, 16]);
        assert_eq!(pack60(511), [96, 224, 240]);
        assert_eq!(pack60(512), [128, 0, 0]);
        assert_eq!(pack60(1023), [224, 224, 240]);
        for code in 0..=1023 {
            assert_eq!(unpack60(pack60(code)), Some(code));
        }
        assert_eq!(unpack60([1, 0, 0]), None);
    }

    #[test]
    fn pack60_precondition_is_enforced() {
        assert_eq!(try_pack60(MAX_CODE_60HZ), Some([224, 224, 240]));
        // 1024 would otherwise wrap to the packing of code 0.
        assert_eq!(try_pack60(MAX_CODE_60HZ + 1), None);
        assert_eq!(try_pack60(u16::MAX), None);
        assert!(std::panic::catch_unwind(|| pack60(1024)).is_err());
        // encode_bgrx reports the offending pixel instead of panicking, even
        // when the caller's max_code would otherwise admit the code.
        let frame = CodeFrame::new(2, 1, vec![5, 1024]).unwrap();
        let error = encode_bgrx(&frame, &SANTEC60, 1023).unwrap_err();
        assert!(error.contains("(1, 0)"), "{error}");
        assert!(encode_bgrx(&frame, &SANTEC60, 1024).is_err());
    }

    #[test]
    fn decode_refuses_out_of_bounds_raster() {
        assert!(decode_bgrx(&[], 0, 0, &SANTEC60).is_err());
        let error = decode_bgrx(&[], u32::MAX, u32::MAX, &SANTEC60).unwrap_err();
        assert!(error.contains("limit"), "{error}");
    }

    #[test]
    fn unsupported_modes_are_refused() {
        let frame = CodeFrame::uniform(2, 2, 0);
        let hz120 = VideoModeSpec {
            mode: InputMode::Hz120,
            unsupported_reason: Some("120 Hz input is not supported"),
            ..SANTEC60
        };
        let error = encode_bgrx(&frame, &hz120, 1023).unwrap_err();
        assert!(error.contains("not supported"), "{error}");
        assert!(!hz120.supported());
        assert!(decode_bgrx(&[0; 16], 2, 2, &hz120).is_err());
    }

    #[test]
    fn buffer_round_trip_and_range() {
        let frame = CodeFrame {
            width: 2,
            height: 2,
            data: vec![0, 1, 512, 1023],
        };
        let buf = encode_bgrx(&frame, &SANTEC60, 1023).unwrap();
        assert_eq!(&buf[4..8], &[16, 0, 0, 0]); // BGRX of code 1
        assert_eq!(decode_bgrx(&buf, 2, 2, &SANTEC60).unwrap(), frame);
        let bad = CodeFrame::uniform(1, 1, 1024);
        assert!(encode_bgrx(&bad, &SANTEC60, 1023).is_err());
    }

    #[test]
    fn gray8_round_trip_and_range() {
        let frame = CodeFrame {
            width: 3,
            height: 1,
            data: vec![0, 128, 255],
        };
        let buf = encode_bgrx(&frame, &GRAY60, 255).unwrap();
        assert_eq!(buf, [0, 0, 0, 0, 128, 128, 128, 0, 255, 255, 255, 0]);
        assert_eq!(decode_bgrx(&buf, 3, 1, &GRAY60).unwrap(), frame);
        let over = CodeFrame::uniform(1, 1, 256);
        let error = encode_bgrx(&over, &GRAY60, 255).unwrap_err();
        assert!(error.contains("outside 0–255"), "{error}");
        // A 10-bit profile cannot be sent through the 8-bit packing.
        assert!(encode_bgrx(&frame, &GRAY60, 1023).is_err());
        assert!(decode_bgrx(&[1, 2, 2, 0], 1, 1, &GRAY60).is_err());
    }
}
