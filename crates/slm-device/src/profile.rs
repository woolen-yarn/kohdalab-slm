//! SLM models and device/optical profiles.
//!
//! Every model-specific fact lives in one [`ModelSpec`] per [`SlmModel`]
//! (`SlmModel::spec`). The encoder, display checks, worker and GUI read the
//! spec and never match on the model themselves.
//!
//! Profile values are experiment-system settings, not manufacturer facts:
//! the Santec candidate comes from the notebook runs and must be checked
//! against the vendor software and the current optics. Panel values for the
//! Thorlabs EXULUS family follow the Thorlabs user guides and product pages
//! listed in `docs/multi-slm-architecture.md`.

use crate::encoding::{InputMode, PixelEncoding, VideoModeSpec};
use crate::exulus_usb::{ExulusUsbKind, ExulusUsbState};
use serde::{Deserialize, Serialize};
use slm_core::{GenerationProfile, Optics, PhaseCalibration, PhaseMapping, Raster};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SlmModel {
    #[serde(rename = "santec_slm_200")]
    SantecSlm200,
    #[serde(rename = "thorlabs_exulus_se1")]
    ThorlabsExulusSe1,
    #[serde(rename = "thorlabs_exulus_hd2")]
    ThorlabsExulusHd2,
    #[serde(rename = "thorlabs_exulus_hd2hp")]
    ThorlabsExulusHd2Hp,
    #[serde(rename = "thorlabs_exulus_hd3")]
    ThorlabsExulusHd3,
    #[serde(rename = "thorlabs_exulus_hd3hp")]
    ThorlabsExulusHd3Hp,
    #[serde(rename = "thorlabs_exulus_hd4")]
    ThorlabsExulusHd4,
    #[serde(rename = "thorlabs_exulus_hd1")]
    ThorlabsExulusHd1,
    /// EXULUS-4K1 and EXULUS-4K1/M differ only in their mounting taps.
    #[serde(rename = "thorlabs_exulus_4k1")]
    ThorlabsExulus4k1,
    /// Any other SLM: raster, packing and refresh rate are set in the
    /// profile (`DeviceProfile::custom`). No USB control.
    #[serde(rename = "custom")]
    Custom,
}

/// What a Custom SLM is. Raster and pixel pitch live in
/// `DeviceProfile::generation`, like every model's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomSlmSpec {
    /// Display name, 1–64 characters (e.g. "Holoeye PLUTO-2.1").
    pub name: String,
    /// Pixel packing: one of the verified encodings.
    pub encoding: PixelEncoding,
    /// Expected video refresh rate [Hz], 10–240.
    pub refresh_hz: f64,
}

impl Default for CustomSlmSpec {
    fn default() -> Self {
        Self {
            name: "Custom SLM".into(),
            encoding: PixelEncoding::Gray8,
            refresh_hz: 60.,
        }
    }
}

pub const CUSTOM_RASTER_PX: std::ops::RangeInclusive<u32> = 64..=8192;
pub const CUSTOM_REFRESH_HZ: std::ops::RangeInclusive<f64> = 10.0..=240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlmFamily {
    Santec,
    ThorlabsExulusCurrent,
    ThorlabsExulusLegacy,
    Custom,
}

/// Device-side control this app can perform besides video output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceControl {
    None,
    /// Santec USB SDK: read/write wavelength and maximum phase.
    SantecUsbWavelength,
    /// Thorlabs `EXULUS_HD_Control.dll`: phase stroke, flip, test pattern.
    ThorlabsExulusHdUsb,
    /// Thorlabs `EXULUS_SE_Control.dll`: flip.
    ThorlabsExulusSeUsb,
}

/// Everything that differs between SLM models.
#[derive(Debug)]
pub struct ModelSpec {
    /// Stable identifier (the serde name), also stored on experiment items.
    pub id: &'static str,
    pub label: &'static str,
    pub family: SlmFamily,
    pub raster: Raster,
    pub default_pixel_pitch_um: f64,
    pub default_center_offset_px: [i32; 2],
    /// Input modes shown in Device; the first supported one is the default.
    pub video_modes: &'static [VideoModeSpec],
    pub control: DeviceControl,
    /// A phase-stroke switch kept on the device or the vendor software:
    /// Full Wave (2π) / Half Wave (π) on HD2–HD4, Standard (2π) / Extended
    /// on HD1. `confirm_hint` names the 2π setting to check.
    pub has_phase_stroke_switch: bool,
    /// Panel flip kept on the device or the vendor software.
    pub has_panel_flip_setting: bool,
    /// Where the full-scale mapping gets its 2π.
    pub full_scale_note: &'static str,
    /// What the operator must check on the device before confirming the mode.
    pub confirm_hint: &'static str,
}

const SANTEC_MODES: &[VideoModeSpec] = &[
    VideoModeSpec {
        mode: InputMode::Hz60,
        encoding: PixelEncoding::SantecTable6,
        refresh_hz: 60.,
        label: "60 Hz (Table 6)",
        unsupported_reason: None,
    },
    VideoModeSpec {
        mode: InputMode::Hz120,
        encoding: PixelEncoding::SantecTable6,
        refresh_hz: 120.,
        label: "120 Hz (Table 7, not supported)",
        unsupported_reason: Some(
            "120 Hz input (Table 7) is not supported: the second-frame bit layout is not confirmed. Use 60 Hz.",
        ),
    },
];

const GRAY_60: VideoModeSpec = VideoModeSpec {
    mode: InputMode::Hz60,
    encoding: PixelEncoding::Gray8,
    refresh_hz: 60.,
    label: "60 Hz (8-bit gray)",
    unsupported_reason: None,
};

const EXULUS_60_MODES: &[VideoModeSpec] = &[GRAY_60];

const EXULUS_HD1_MODES: &[VideoModeSpec] = &[
    GRAY_60,
    VideoModeSpec {
        mode: InputMode::Hz180,
        encoding: PixelEncoding::Gray8,
        refresh_hz: 60.,
        label: "180 Hz Frame Boost (not supported)",
        unsupported_reason: Some(
            "EXULUS-HD1 180 Hz Frame Boost is not supported: the per-channel frame packing is not verified. Use 60 Hz.",
        ),
    },
];

const EXULUS_4K1_MODES: &[VideoModeSpec] = &[VideoModeSpec {
    mode: InputMode::Hz30,
    encoding: PixelEncoding::Gray8,
    refresh_hz: 30.,
    label: "30 Hz (8-bit gray)",
    unsupported_reason: None,
}];

/// Placeholder for the model table; the real mode is built from the profile
/// (`DeviceProfile::video_mode`).
const CUSTOM_MODES: &[VideoModeSpec] = &[VideoModeSpec {
    mode: InputMode::Custom,
    encoding: PixelEncoding::Gray8,
    refresh_hz: 60.,
    label: "Custom (profile refresh)",
    unsupported_reason: None,
}];

const FHD: Raster = Raster {
    width: 1920,
    height: 1080,
};
const WUXGA: Raster = Raster {
    width: 1920,
    height: 1200,
};
const UHD: Raster = Raster {
    width: 3840,
    height: 2160,
};

const HD_CONFIRM: &str =
    "In the Thorlabs EXULUS software: Full Wave (2π), panel flip off; then close the software.";

const fn exulus_hd(
    id: &'static str,
    label: &'static str,
    full_scale_note: &'static str,
) -> ModelSpec {
    ModelSpec {
        id,
        label,
        family: SlmFamily::ThorlabsExulusCurrent,
        raster: WUXGA,
        default_pixel_pitch_um: 8.,
        default_center_offset_px: [0, 0],
        video_modes: EXULUS_60_MODES,
        control: DeviceControl::ThorlabsExulusHdUsb,
        has_phase_stroke_switch: true,
        has_panel_flip_setting: true,
        full_scale_note,
        confirm_hint: HD_CONFIRM,
    }
}

static SANTEC_SLM_200: ModelSpec = ModelSpec {
    id: "santec_slm_200",
    label: "Santec SLM-200",
    family: SlmFamily::Santec,
    raster: WUXGA,
    default_pixel_pitch_um: 8.,
    default_center_offset_px: [-16, 110],
    video_modes: SANTEC_MODES,
    control: DeviceControl::SantecUsbWavelength,
    has_phase_stroke_switch: false,
    has_panel_flip_setting: false,
    full_scale_note: "Set a 2π phase range in the Santec software.",
    confirm_hint: "On the SLM-200 controller: 60 Hz input (Table 6).",
};

static EXULUS_SE1: ModelSpec = ModelSpec {
    id: "thorlabs_exulus_se1",
    label: "Thorlabs EXULUS-SE1",
    family: SlmFamily::ThorlabsExulusCurrent,
    raster: FHD,
    default_pixel_pitch_um: 6.3,
    default_center_offset_px: [0, 0],
    video_modes: EXULUS_60_MODES,
    control: DeviceControl::ThorlabsExulusSeUsb,
    has_phase_stroke_switch: false,
    has_panel_flip_setting: true,
    full_scale_note: "2π at 633 nm (Thorlabs); calibrate other λ.",
    confirm_hint: "In the Thorlabs EXULUS software: panel flip off; then close the software.",
};

static EXULUS_HD2: ModelSpec = exulus_hd(
    "thorlabs_exulus_hd2",
    "Thorlabs EXULUS-HD2",
    "Full Wave: 2π at 633 nm (Thorlabs); calibrate other λ.",
);
static EXULUS_HD2HP: ModelSpec = exulus_hd(
    "thorlabs_exulus_hd2hp",
    "Thorlabs EXULUS-HD2HP",
    "Full Wave: 2π at 633 nm, 30 °C (Thorlabs); calibrate other λ.",
);
static EXULUS_HD3: ModelSpec = exulus_hd(
    "thorlabs_exulus_hd3",
    "Thorlabs EXULUS-HD3",
    "Full Wave: 2π at 1064 nm (Thorlabs); calibrate other λ.",
);
static EXULUS_HD3HP: ModelSpec = exulus_hd(
    "thorlabs_exulus_hd3hp",
    "Thorlabs EXULUS-HD3HP",
    "Full Wave: 2π at 1064 nm, 30 °C (Thorlabs); calibrate other λ.",
);
static EXULUS_HD4: ModelSpec = exulus_hd(
    "thorlabs_exulus_hd4",
    "Thorlabs EXULUS-HD4",
    "Full Wave: 2π at 1550 nm (Thorlabs); calibrate other λ.",
);

static EXULUS_HD1: ModelSpec = ModelSpec {
    id: "thorlabs_exulus_hd1",
    label: "Thorlabs EXULUS-HD1",
    family: SlmFamily::ThorlabsExulusLegacy,
    raster: FHD,
    default_pixel_pitch_um: 6.4,
    default_center_offset_px: [0, 0],
    video_modes: EXULUS_HD1_MODES,
    control: DeviceControl::None,
    has_phase_stroke_switch: true,
    has_panel_flip_setting: true,
    full_scale_note: "2π at 633 nm (Thorlabs); calibrate other λ.",
    confirm_hint: "In the Thorlabs SLM software: Standard mode (2π), panel flip off; then close the software.",
};

static EXULUS_4K1: ModelSpec = ModelSpec {
    id: "thorlabs_exulus_4k1",
    label: "Thorlabs EXULUS-4K1",
    family: SlmFamily::ThorlabsExulusLegacy,
    raster: UHD,
    default_pixel_pitch_um: 3.74,
    default_center_offset_px: [0, 0],
    video_modes: EXULUS_4K1_MODES,
    control: DeviceControl::None,
    has_phase_stroke_switch: false,
    has_panel_flip_setting: true,
    full_scale_note: "2π at 633 nm (Thorlabs); calibrate other λ.",
    confirm_hint: "In the Thorlabs SLM software: panel flip off; Windows at 3840×2160, 30 Hz; then close the software.",
};

static CUSTOM: ModelSpec = ModelSpec {
    id: "custom",
    label: "Custom SLM",
    family: SlmFamily::Custom,
    raster: FHD,
    default_pixel_pitch_um: 8.,
    default_center_offset_px: [0, 0],
    video_modes: CUSTOM_MODES,
    control: DeviceControl::None,
    has_phase_stroke_switch: false,
    has_panel_flip_setting: false,
    full_scale_note: "Full scale assumes the SLM maps the code range to 2π; otherwise use Notebook calibration.",
    confirm_hint: "Verify resolution, refresh rate, bit depth, and panel settings on the SLM; close any vendor software.",
};

impl SlmModel {
    pub const ALL: [SlmModel; 10] = [
        SlmModel::SantecSlm200,
        SlmModel::ThorlabsExulusSe1,
        SlmModel::ThorlabsExulusHd2,
        SlmModel::ThorlabsExulusHd2Hp,
        SlmModel::ThorlabsExulusHd3,
        SlmModel::ThorlabsExulusHd3Hp,
        SlmModel::ThorlabsExulusHd4,
        SlmModel::ThorlabsExulusHd1,
        SlmModel::ThorlabsExulus4k1,
        SlmModel::Custom,
    ];

    /// The single source of model-specific facts.
    pub fn spec(self) -> &'static ModelSpec {
        match self {
            SlmModel::SantecSlm200 => &SANTEC_SLM_200,
            SlmModel::ThorlabsExulusSe1 => &EXULUS_SE1,
            SlmModel::ThorlabsExulusHd2 => &EXULUS_HD2,
            SlmModel::ThorlabsExulusHd2Hp => &EXULUS_HD2HP,
            SlmModel::ThorlabsExulusHd3 => &EXULUS_HD3,
            SlmModel::ThorlabsExulusHd3Hp => &EXULUS_HD3HP,
            SlmModel::ThorlabsExulusHd4 => &EXULUS_HD4,
            SlmModel::ThorlabsExulusHd1 => &EXULUS_HD1,
            SlmModel::ThorlabsExulus4k1 => &EXULUS_4K1,
            SlmModel::Custom => &CUSTOM,
        }
    }

    pub fn id(self) -> &'static str {
        self.spec().id
    }

    pub fn label(self) -> &'static str {
        self.spec().label
    }

    pub fn raster(self) -> Raster {
        self.spec().raster
    }

    /// The input mode `mode` of this model, if the model has it.
    pub fn video_mode(self, mode: InputMode) -> Option<&'static VideoModeSpec> {
        self.spec().video_modes.iter().find(|v| v.mode == mode)
    }

    /// The mode offered first in Device.
    pub fn default_video_mode(self) -> &'static VideoModeSpec {
        let modes = self.spec().video_modes;
        modes.iter().find(|v| v.supported()).unwrap_or(&modes[0])
    }

    /// Pixel packing of the default mode. Every mode of one model packs the
    /// same way.
    pub fn encoding(self) -> PixelEncoding {
        self.default_video_mode().encoding
    }

    /// Largest device code (Santec 10 bit, EXULUS 8 bit).
    pub fn max_code(self) -> u16 {
        self.encoding().max_code()
    }

    /// Whether this app can read and write the device wavelength over USB.
    pub fn usb_wavelength(self) -> bool {
        self.spec().control == DeviceControl::SantecUsbWavelength
    }

    /// The Thorlabs EXULUS USB SDK this app can use for the model, if any.
    pub fn usb_exulus_kind(self) -> Option<ExulusUsbKind> {
        match self.spec().control {
            DeviceControl::ThorlabsExulusHdUsb => Some(ExulusUsbKind::Hd),
            DeviceControl::ThorlabsExulusSeUsb => Some(ExulusUsbKind::Se),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub model: SlmModel,
    pub generation: GenerationProfile,
    /// Default notebook `(delta_Hpx, delta_Vpx)` for new patterns [px].
    pub default_center_offset_px: [i32; 2],
    /// Uniform raw code shown on connect, before disconnect and on normal exit.
    /// Provisional `0`; to be checked against the vendor software.
    pub reset_code: u16,
    /// Wavelength set on the device, as recorded by the user [nm].
    #[serde(default)]
    pub device_wavelength_nm: Option<f64>,
    /// SDK raw maximum-phase readback; units must be verified against the SDK.
    #[serde(default)]
    pub device_phase_raw: Option<u32>,
    /// Free-text record of the generator calibration and where it came from.
    #[serde(default)]
    pub calibration_note: String,
    /// Last verified Thorlabs EXULUS USB readback (phase stroke, flip,
    /// test pattern), cleared when a write is not confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exulus_usb: Option<ExulusUsbState>,
    /// Name, packing and refresh rate of `SlmModel::Custom`; `None` for
    /// every fixed model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<CustomSlmSpec>,
}

impl DeviceProfile {
    /// Starting profile for `model`: spec panel values and the full-scale
    /// mapping. The 1/75 demagnification is the notebook setup's value and
    /// must be checked for the actual optics.
    pub fn for_model(model: SlmModel) -> Self {
        if model == SlmModel::SantecSlm200 {
            return Self::santec_slm200();
        }
        let spec = model.spec();
        Self {
            model,
            generation: GenerationProfile {
                raster: spec.raster,
                max_code: model.max_code(),
                optics: Optics {
                    pixel_pitch_um: spec.default_pixel_pitch_um,
                    magnification: 1. / 75.,
                },
                calibration: PhaseCalibration {
                    mapping: PhaseMapping::FullScale2Pi,
                    phase0: 0.,
                    code_period: u32::from(model.max_code()) + 1,
                },
                mount_angle_deg: 0.,
                default_stripe_width_px: 1,
            },
            default_center_offset_px: spec.default_center_offset_px,
            reset_code: 0,
            device_wavelength_nm: None,
            device_phase_raw: None,
            calibration_note: String::new(),
            exulus_usb: None,
            custom: (model == SlmModel::Custom).then(CustomSlmSpec::default),
        }
    }

    /// Switch to another model, keeping the setup-specific optics
    /// (demagnification, mounting angle, band width). Panel values, phase
    /// calibration, reset code and center revert to the model's defaults.
    /// The USB readback record is kept only between models with the same
    /// device control, so logs never attribute one device's readback to
    /// another.
    pub fn switched_to(&self, model: SlmModel) -> Self {
        if model == self.model {
            return self.clone();
        }
        let mut next = Self::for_model(model);
        next.generation.optics.magnification = self.generation.optics.magnification;
        next.generation.mount_angle_deg = self.generation.mount_angle_deg;
        next.generation.default_stripe_width_px = self.generation.default_stripe_width_px;
        if model.spec().control == self.model.spec().control
            && model.spec().control != DeviceControl::None
        {
            next.device_wavelength_nm = self.device_wavelength_nm;
            next.device_phase_raw = self.device_phase_raw;
            next.exulus_usb = self.exulus_usb.clone();
        }
        next
    }

    pub fn thorlabs_exulus_se1() -> Self {
        Self::for_model(SlmModel::ThorlabsExulusSe1)
    }

    pub fn santec_slm200() -> Self {
        let mut profile = Self::santec_slm200_candidate();
        profile.generation.calibration.mapping = PhaseMapping::FullScale2Pi;
        profile.calibration_note = String::new();
        profile
    }

    /// Notebook candidate: 1920 × 1200, 8 µm, 1/75, center (−16, 110),
    /// phase0 = 136, period = 888.
    pub fn santec_slm200_candidate() -> Self {
        let spec = SlmModel::SantecSlm200.spec();
        Self {
            model: SlmModel::SantecSlm200,
            generation: GenerationProfile {
                raster: spec.raster,
                max_code: 1023,
                optics: Optics {
                    pixel_pitch_um: spec.default_pixel_pitch_um,
                    magnification: 1. / 75.,
                },
                calibration: PhaseCalibration {
                    mapping: Default::default(),
                    phase0: 136.,
                    code_period: 888,
                },
                mount_angle_deg: 0.,
                default_stripe_width_px: 1,
            },
            default_center_offset_px: spec.default_center_offset_px,
            reset_code: 0,
            device_wavelength_nm: None,
            device_phase_raw: None,
            calibration_note: "Notebook candidate (phase0 136, period 888); not yet compared with the vendor software"
                .into(),
            exulus_usb: None,
            custom: None,
        }
    }

    /// Name shown for the SLM: the model label, or `Custom (<name>)`.
    pub fn display_label(&self) -> String {
        match (&self.custom, self.model) {
            (Some(custom), SlmModel::Custom) => format!("Custom ({})", custom.name.trim()),
            _ => self.model.label().to_string(),
        }
    }

    /// Pixel packing of this profile's SLM.
    pub fn effective_encoding(&self) -> PixelEncoding {
        match (&self.custom, self.model) {
            (Some(custom), SlmModel::Custom) => custom.encoding,
            _ => self.model.encoding(),
        }
    }

    /// Input modes of this profile's SLM (a Custom SLM has one, built from
    /// its spec).
    pub fn video_modes(&self) -> Vec<VideoModeSpec> {
        match (&self.custom, self.model) {
            (Some(custom), SlmModel::Custom) => vec![VideoModeSpec {
                mode: InputMode::Custom,
                encoding: custom.encoding,
                refresh_hz: custom.refresh_hz,
                label: "Custom (profile refresh)",
                unsupported_reason: None,
            }],
            (None, SlmModel::Custom) => Vec::new(),
            _ => self.model.spec().video_modes.to_vec(),
        }
    }

    pub fn video_mode(&self, mode: InputMode) -> Option<VideoModeSpec> {
        self.video_modes().into_iter().find(|v| v.mode == mode)
    }

    /// First supported mode (or the first mode), as `SlmModel::default_video_mode`.
    pub fn default_video_mode(&self) -> VideoModeSpec {
        let modes = self.video_modes();
        modes
            .iter()
            .find(|v| v.supported())
            .or(modes.first())
            .copied()
            .unwrap_or(*self.model.default_video_mode())
    }

    /// What a Custom mode confirmation is bound to: raster, refresh rate and
    /// packing. Changing any of them invalidates the confirmation; the name
    /// does not. `None` for fixed models.
    pub fn custom_fingerprint(&self) -> Option<String> {
        let custom = self
            .custom
            .as_ref()
            .filter(|_| self.model == SlmModel::Custom)?;
        let raster = self.generation.raster;
        Some(format!(
            "{}x{}@{:.3}:{}",
            raster.width,
            raster.height,
            custom.refresh_hz,
            custom.encoding.id()
        ))
    }

    /// Custom SLM: change the packing and keep the code range, full-scale
    /// period and reset code consistent with it.
    pub fn set_custom_encoding(&mut self, encoding: PixelEncoding) {
        let Some(custom) = self.custom.as_mut() else {
            return;
        };
        custom.encoding = encoding;
        let max_code = encoding.max_code();
        self.generation.max_code = max_code;
        let calibration = &mut self.generation.calibration;
        if calibration.mapping == PhaseMapping::FullScale2Pi {
            calibration.code_period = u32::from(max_code) + 1;
        } else {
            calibration.code_period = calibration.code_period.min(u32::from(max_code) + 1);
        }
        self.reset_code = self.reset_code.min(max_code);
    }

    pub fn validate(&self) -> Result<(), String> {
        self.generation.validate()?;
        let spec = self.model.spec();
        if self.model == SlmModel::Custom {
            let custom = self
                .custom
                .as_ref()
                .ok_or("A Custom SLM needs its name, encoding and refresh rate")?;
            let name = custom.name.trim().chars().count();
            if !(1..=64).contains(&name) {
                return Err("Custom SLM name must be 1–64 characters".into());
            }
            if !(custom.refresh_hz.is_finite() && CUSTOM_REFRESH_HZ.contains(&custom.refresh_hz)) {
                return Err("Custom SLM refresh rate must be 10–240 Hz".into());
            }
            let raster = self.generation.raster;
            if !CUSTOM_RASTER_PX.contains(&raster.width)
                || !CUSTOM_RASTER_PX.contains(&raster.height)
            {
                return Err("Custom SLM resolution must be 64–8192 px on each side".into());
            }
            let max_code = custom.encoding.max_code();
            if self.generation.max_code != max_code {
                return Err(format!(
                    "{} requires the code range 0–{max_code}",
                    custom.encoding.label()
                ));
            }
        } else {
            if self.custom.is_some() {
                return Err(format!(
                    "{} is a fixed model; remove the Custom SLM settings",
                    spec.label
                ));
            }
            let max_code = self.model.max_code();
            if self.generation.max_code != max_code {
                return Err(format!(
                    "{} requires the code range 0–{max_code}",
                    spec.label
                ));
            }
            if self.generation.raster != spec.raster {
                return Err(format!(
                    "{} requires a {}×{} raster",
                    spec.label, spec.raster.width, spec.raster.height
                ));
            }
        }
        if self.reset_code > self.generation.max_code {
            return Err(format!(
                "Reset code {} is outside 0–{}",
                self.reset_code, self.generation.max_code
            ));
        }
        if let Some(nm) = self.device_wavelength_nm
            && !(nm.is_finite() && nm > 0.)
        {
            return Err("Device wavelength must be a positive number of nm".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_stroke_switch_is_always_named_in_the_confirmation() {
        for model in SlmModel::ALL {
            let spec = model.spec();
            assert_eq!(
                spec.has_phase_stroke_switch,
                spec.confirm_hint.contains("(2π)"),
                "{}: switch flag and confirm hint disagree",
                spec.id
            );
        }
    }

    #[test]
    fn every_model_has_a_valid_consistent_spec() {
        let mut ids = std::collections::HashSet::new();
        for model in SlmModel::ALL {
            let spec = model.spec();
            assert!(ids.insert(spec.id), "duplicate id {}", spec.id);
            assert_eq!(
                serde_json::to_string(&model).unwrap(),
                format!("\"{}\"", spec.id)
            );
            assert!(model.default_video_mode().supported(), "{}", spec.label);
            assert!(
                spec.video_modes
                    .iter()
                    .all(|v| v.encoding == model.encoding()),
                "{}: one pixel packing per model",
                spec.label
            );
            let profile = DeviceProfile::for_model(model);
            profile.validate().unwrap();
            assert_eq!(profile.generation.raster, spec.raster);
        }
    }

    #[test]
    fn exulus_se1_matches_the_user_guide() {
        let p = DeviceProfile::thorlabs_exulus_se1();
        assert_eq!(
            p.generation.raster,
            Raster {
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(p.generation.max_code, 255);
        assert_eq!(p.generation.optics.pixel_pitch_um, 6.3);
        let mut wrong = p.clone();
        wrong.generation.max_code = 1023;
        assert!(wrong.validate().unwrap_err().contains("0–255"));
    }

    #[test]
    fn raster_must_match_the_model() {
        let mut p = DeviceProfile::thorlabs_exulus_se1();
        p.generation.raster = WUXGA;
        assert!(p.validate().unwrap_err().contains("1920×1080"));
    }

    #[test]
    fn video_modes_follow_the_model() {
        let k4 = SlmModel::ThorlabsExulus4k1;
        assert_eq!(k4.default_video_mode().refresh_hz, 30.);
        assert!(k4.video_mode(InputMode::Hz60).is_none());
        assert!(
            SlmModel::ThorlabsExulusSe1
                .video_mode(InputMode::Hz120)
                .is_none()
        );
        assert!(
            !SlmModel::SantecSlm200
                .video_mode(InputMode::Hz120)
                .unwrap()
                .supported()
        );
        assert!(
            !SlmModel::ThorlabsExulusHd1
                .video_mode(InputMode::Hz180)
                .unwrap()
                .supported()
        );
    }

    #[test]
    fn switching_models_keeps_setup_optics_only() {
        let mut santec = DeviceProfile::santec_slm200();
        santec.generation.optics.magnification = 1. / 50.;
        santec.generation.mount_angle_deg = 3.;
        santec.reset_code = 900;
        santec.device_wavelength_nm = Some(795.);
        santec.device_phase_raw = Some(7);
        let exulus = santec.switched_to(SlmModel::ThorlabsExulusSe1);
        exulus.validate().unwrap();
        assert_eq!(exulus.generation.optics.magnification, 1. / 50.);
        assert_eq!(exulus.generation.mount_angle_deg, 3.);
        assert_eq!(exulus.reset_code, 0);
        assert_eq!(exulus.generation.optics.pixel_pitch_um, 6.3);
        // Santec USB readback never follows into a model without that control.
        assert_eq!(exulus.device_wavelength_nm, None);
        assert_eq!(exulus.device_phase_raw, None);
        let back = exulus.switched_to(SlmModel::SantecSlm200);
        back.validate().unwrap();
        assert_eq!(back.generation.raster.height, 1200);
        assert_eq!(santec.switched_to(SlmModel::SantecSlm200), santec);
    }

    #[test]
    fn custom_profiles_are_validated_and_switch_cleanly() {
        use crate::encoding::PixelEncoding;
        let custom = DeviceProfile::for_model(SlmModel::Custom);
        custom.validate().unwrap();
        assert_eq!(custom.display_label(), "Custom (Custom SLM)");
        assert_eq!(custom.generation.raster, FHD);
        assert_eq!(custom.default_video_mode().mode, InputMode::Custom);
        assert_eq!(
            custom.custom_fingerprint().unwrap(),
            "1920x1080@60.000:gray8"
        );
        let bad = |f: &dyn Fn(&mut DeviceProfile)| {
            let mut p = custom.clone();
            f(&mut p);
            p.validate().unwrap_err()
        };
        bad(&|p| p.custom = None);
        bad(&|p| p.custom.as_mut().unwrap().name = "  ".into());
        bad(&|p| p.custom.as_mut().unwrap().name = "x".repeat(65));
        for hz in [0., 300., f64::NAN, f64::INFINITY] {
            bad(&|p| p.custom.as_mut().unwrap().refresh_hz = hz);
        }
        for (w, h) in [(32, 32), (9000, 9000), (1920, 63)] {
            bad(&|p| {
                p.generation.raster = Raster {
                    width: w,
                    height: h,
                }
            });
        }
        bad(&|p| p.custom.as_mut().unwrap().encoding = PixelEncoding::SantecTable6);
        // A fixed model never carries Custom settings.
        let mut santec = DeviceProfile::santec_slm200();
        santec.custom = Some(CustomSlmSpec::default());
        santec.validate().unwrap_err();
        // Encoding changes keep the code range, period and reset code in step.
        let mut ten = custom.clone();
        ten.set_custom_encoding(PixelEncoding::SantecTable6);
        ten.reset_code = 900;
        ten.validate().unwrap();
        assert_eq!(ten.generation.max_code, 1023);
        assert_eq!(ten.generation.calibration.code_period, 1024);
        ten.set_custom_encoding(PixelEncoding::Gray8);
        assert_eq!(ten.reset_code, 255);
        assert_eq!(ten.generation.calibration.code_period, 256);
        ten.validate().unwrap();
        // Switching keeps setup optics, never USB readbacks or Custom specs.
        let mut hd2 = DeviceProfile::for_model(SlmModel::ThorlabsExulusHd2);
        hd2.generation.optics.magnification = 1. / 40.;
        hd2.exulus_usb = Some(crate::exulus_usb::ExulusUsbState {
            serial: "A1".into(),
            phase_stroke: None,
            flip_h: false,
            flip_v: false,
            test_pattern: None,
        });
        let to_custom = hd2.switched_to(SlmModel::Custom);
        to_custom.validate().unwrap();
        assert_eq!(to_custom.generation.optics.magnification, 1. / 40.);
        assert_eq!(to_custom.exulus_usb, None);
        let mut santec = DeviceProfile::santec_slm200();
        santec.device_wavelength_nm = Some(795.);
        assert_eq!(
            santec.switched_to(SlmModel::Custom).device_wavelength_nm,
            None
        );
        let back = to_custom.switched_to(SlmModel::ThorlabsExulusHd2);
        back.validate().unwrap();
        assert_eq!(back.custom, None);
        // Old configs without the field still load as fixed models.
        let mut json = serde_json::to_value(DeviceProfile::santec_slm200()).unwrap();
        json.as_object_mut().unwrap().remove("custom");
        let loaded: DeviceProfile = serde_json::from_value(json).unwrap();
        loaded.validate().unwrap();
        assert_eq!(serde_json::to_value(SlmModel::Custom).unwrap(), "custom");
    }

    #[test]
    fn usb_readbacks_never_cross_between_device_controls() {
        use crate::exulus_usb::{ExulusUsbKind, ExulusUsbState, PhaseStrokeMode};
        assert_eq!(
            SlmModel::ThorlabsExulusHd3.usb_exulus_kind(),
            Some(ExulusUsbKind::Hd)
        );
        assert_eq!(
            SlmModel::ThorlabsExulusSe1.usb_exulus_kind(),
            Some(ExulusUsbKind::Se)
        );
        for legacy in [
            SlmModel::ThorlabsExulusHd1,
            SlmModel::ThorlabsExulus4k1,
            SlmModel::SantecSlm200,
        ] {
            assert_eq!(legacy.usb_exulus_kind(), None);
        }
        let mut hd2 = DeviceProfile::for_model(SlmModel::ThorlabsExulusHd2);
        hd2.exulus_usb = Some(ExulusUsbState {
            serial: "A1".into(),
            phase_stroke: Some(PhaseStrokeMode::FullWave),
            flip_h: false,
            flip_v: false,
            test_pattern: Some(false),
        });
        // Same SDK: kept (the record names its serial).
        let hd4 = hd2.switched_to(SlmModel::ThorlabsExulusHd4);
        assert_eq!(hd4.exulus_usb, hd2.exulus_usb);
        // Another SDK or none: dropped, and Santec's record never appears.
        let se1 = hd2.switched_to(SlmModel::ThorlabsExulusSe1);
        assert_eq!(se1.exulus_usb, None);
        let mut santec = hd2.switched_to(SlmModel::SantecSlm200);
        assert_eq!(santec.exulus_usb, None);
        assert_eq!(santec.device_wavelength_nm, None);
        santec.device_wavelength_nm = Some(795.);
        let back = santec.switched_to(SlmModel::ThorlabsExulusHd2);
        assert_eq!(back.device_wavelength_nm, None);
        assert_eq!(back.exulus_usb, None);
        assert_eq!(
            hd2.switched_to(SlmModel::ThorlabsExulusHd1).exulus_usb,
            None
        );
        // Old configs without the field still load.
        let mut json =
            serde_json::to_value(DeviceProfile::for_model(SlmModel::ThorlabsExulusHd2)).unwrap();
        assert!(json.get("exulus_usb").is_none());
        json.as_object_mut().unwrap().remove("exulus_usb");
        let loaded: DeviceProfile = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.exulus_usb, None);
    }
}

/// 4K timing for `docs/multi-slm-architecture.md` §5. Run with
/// `cargo test --release -p slm-device uhd_timing -- --ignored --nocapture`.
#[cfg(test)]
mod uhd_timing {
    use super::*;
    use crate::encoding::{decode_bgrx, encode_bgrx};
    use slm_core::units::{AngleValue, PeriodValue, PhaseValue};
    use slm_core::{Geometry, PatternSpec, WaveComponent, Waveform};
    use std::time::Instant;

    #[test]
    #[ignore]
    fn uhd_timing() {
        let model = SlmModel::ThorlabsExulus4k1;
        let profile = DeviceProfile::for_model(model).generation;
        let wave = |period: f64| WaveComponent {
            period: PeriodValue::px(period),
            waveform: Waveform::Ramp,
            initial_phase: PhaseValue::zero(),
        };
        let geometry = Geometry {
            center_offset_px: [0, 0],
            rotation: AngleValue::degrees(17.),
        };
        let specs = [
            (
                "SingleWave",
                PatternSpec::SingleWave {
                    wave: wave(40.),
                    geometry,
                },
            ),
            (
                "MultiWave",
                PatternSpec::MultiWave {
                    components: vec![wave(40.), wave(25.), wave(60.)],
                    geometry,
                    stripe_width_px: Some(4),
                    reverse_band_order: false,
                },
            ),
        ];
        let video = model.default_video_mode();
        for (name, spec) in specs {
            let t = Instant::now();
            let frame = spec.render(&profile).unwrap().into_code();
            let render = t.elapsed();
            let t = Instant::now();
            let bgrx = encode_bgrx(&frame, video, profile.max_code).unwrap();
            let encode = t.elapsed();
            let t = Instant::now();
            let back = decode_bgrx(&bgrx, frame.width, frame.height, video).unwrap();
            let decode = t.elapsed();
            let t = Instant::now();
            let digest = frame.digest();
            let hash = t.elapsed();
            assert_eq!(back, frame);
            assert_eq!(bgrx.len(), 3840 * 2160 * 4);
            println!(
                "{name} 3840x2160: render {render:?}, encode {encode:?}, decode {decode:?}, sha256 {hash:?} ({})",
                &digest[..12]
            );
        }
    }
}
