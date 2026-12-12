//! Rendering quality (#113): what the adapter can do ([`RenderCaps`]), what
//! the caller asks for ([`RenderQuality`]), and the plain rules that turn the
//! two into the quality actually drawn. No GPU here, so all of it is unit
//! tested.

/// The colour format of the high-dynamic-range scene target.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Samples per pixel with [`AntiAliasing::Msaa4`].
pub const MSAA_SAMPLES: u32 = 4;

/// Edge anti-aliasing of the scene pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiAliasing {
    /// One sample per pixel: stair-stepped edges, as in M0.
    Off,
    /// Four samples per pixel, resolved before tone mapping.
    #[default]
    Msaa4,
}

/// Quality settings, as plain values. A setting the adapter cannot meet is
/// dropped (see [`RenderQuality::clamp`]); [`Renderer::quality`] says what is
/// drawn. Changing quality rebuilds targets and pipelines: rare.
///
/// [`Renderer::quality`]: super::Renderer::quality
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderQuality {
    pub aa: AntiAliasing,
    /// Draw the scene into an `Rgba16Float` target and tone map it to the
    /// output in a final pass. Off: the scene draws straight into the output
    /// format, as in M0, and nothing is tone mapped.
    pub hdr: bool,
}

impl Default for RenderQuality {
    fn default() -> Self {
        Self {
            aa: AntiAliasing::Msaa4,
            hdr: true,
        }
    }
}

impl RenderQuality {
    /// The best quality there is: HDR and 4x MSAA.
    pub const HIGH: Self = Self {
        aa: AntiAliasing::Msaa4,
        hdr: true,
    };
    /// The M0 path: no HDR target, no MSAA.
    pub const LOW: Self = Self {
        aa: AntiAliasing::Off,
        hdr: false,
    };

    /// What can be drawn of `self` with `caps`: HDR only when the adapter
    /// renders, resolves and filters `Rgba16Float`; MSAA only when the scene
    /// colour format chosen and the depth format both take 4 samples.
    #[must_use]
    pub fn clamp(self, caps: RenderCaps) -> Self {
        let hdr = self.hdr && caps.hdr;
        let msaa_ok = if hdr { caps.msaa4 } else { caps.msaa4_ldr };
        let aa = match self.aa {
            AntiAliasing::Msaa4 if msaa_ok => AntiAliasing::Msaa4,
            _ => AntiAliasing::Off,
        };
        Self { aa, hdr }
    }

    /// Samples per pixel of the scene pass.
    #[must_use]
    pub fn samples(self) -> u32 {
        match self.aa {
            AntiAliasing::Off => 1,
            AntiAliasing::Msaa4 => MSAA_SAMPLES,
        }
    }

    /// The next setting in the viewer's cycle: high, HDR without MSAA, MSAA
    /// without HDR, low, then high again.
    #[must_use]
    pub fn next(self) -> Self {
        use AntiAliasing::{Msaa4, Off};
        match (self.hdr, self.aa) {
            (true, Msaa4) => Self { aa: Off, hdr: true },
            (true, Off) => Self {
                aa: Msaa4,
                hdr: false,
            },
            (false, Msaa4) => Self::LOW,
            (false, Off) => Self::HIGH,
        }
    }
}

/// What the adapter offers, probed once at start-up (also for
/// `atlas doctor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderCaps {
    /// `Rgba16Float` can be rendered to, sampled and filtered: the HDR
    /// path works. False on WebGL2 without a float colour-buffer extension.
    pub hdr: bool,
    /// 4x MSAA with a resolve works on `Rgba16Float` and on the depth
    /// format: MSAA with HDR.
    pub msaa4: bool,
    /// 4x MSAA with a resolve works on the output format and on the depth
    /// format, and the output has an sRGB view: MSAA without HDR. False
    /// when the scene shader must encode sRGB itself, because the resolve
    /// would then average encoded values and darken every edge.
    pub msaa4_ldr: bool,
}

impl RenderCaps {
    /// Caps from the format features of the HDR format, the output colour
    /// format and the depth format, and whether the output has no sRGB view
    /// (so the scene shader encodes sRGB on the HDR-off path).
    #[must_use]
    pub fn from_features(
        hdr: wgpu::TextureFormatFeatures,
        output: wgpu::TextureFormatFeatures,
        depth: wgpu::TextureFormatFeatures,
        output_encodes_srgb: bool,
    ) -> Self {
        use wgpu::TextureFormatFeatureFlags as Flags;
        use wgpu::TextureUsages as U;
        let msaa = Flags::MULTISAMPLE_X4 | Flags::MULTISAMPLE_RESOLVE;
        let depth_msaa = depth.allowed_usages.contains(U::RENDER_ATTACHMENT)
            && depth.flags.contains(Flags::MULTISAMPLE_X4);
        let hdr_ok = hdr
            .allowed_usages
            .contains(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING)
            && hdr.flags.contains(Flags::FILTERABLE);
        Self {
            hdr: hdr_ok,
            msaa4: hdr_ok && depth_msaa && hdr.flags.contains(msaa),
            msaa4_ldr: depth_msaa
                && !output_encodes_srgb
                && output.allowed_usages.contains(U::RENDER_ATTACHMENT)
                && output.flags.contains(msaa),
        }
    }
}

/// The features the device will let us use for `format`. A device that is
/// not downlevel checks textures against WebGPU's guaranteed features unless
/// `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` is on (it is not), so take the
/// intersection with what the adapter reports; a downlevel device (WebGL2)
/// goes by the adapter alone.
pub(super) fn usable_features(
    adapter: &wgpu::Adapter,
    device_features: wgpu::Features,
    format: wgpu::TextureFormat,
) -> wgpu::TextureFormatFeatures {
    let reported = adapter.get_texture_format_features(format);
    let webgpu_formats = adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::WEBGPU_TEXTURE_FORMAT_SUPPORT);
    if !webgpu_formats {
        return reported;
    }
    let guaranteed = format.guaranteed_format_features(device_features);
    wgpu::TextureFormatFeatures {
        allowed_usages: reported.allowed_usages & guaranteed.allowed_usages,
        flags: reported.flags & guaranteed.flags,
    }
}

/// How the tone-map pass maps scene values to the output, per theme style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneMap {
    /// Night: values up to [`KNEE`] pass unchanged; above it a smooth
    /// shoulder rolls everything, however bright, off towards 1.0.
    Filmic,
    /// Blueprint: clamp to 0..1. Flat fills must not shift.
    Clamp,
}

impl ToneMap {
    /// Night's glass takes the filmic curve; Blueprint's ink is clamped.
    #[must_use]
    pub fn for_style(style: crate::MapStyle) -> Self {
        match style {
            crate::MapStyle::Glass => Self::Filmic,
            crate::MapStyle::Ink => Self::Clamp,
        }
    }
}

/// Linear value below which the filmic curve is the identity, so authored
/// colours (the ground, the SDD tokens) read as themselves: a token channel
/// at 1.0 comes out at 0.975, sRGB 252. Only HDR values (above 1, bloom in
/// #114) are really compressed, into 0.95 to 1.0.
pub const KNEE: f32 = 0.95;

/// The tone-map curve for one linear channel. Mirrors `tone_map` in
/// `tonemap.wgsl`; the tests check the curve here and the offscreen tests
/// check the shader against it.
#[must_use]
pub fn tone_map(op: ToneMap, x: f32) -> f32 {
    let x = if x.is_finite() { x.max(0.0) } else { 0.0 };
    match op {
        ToneMap::Clamp => x.min(1.0),
        ToneMap::Filmic => {
            if x <= KNEE {
                x
            } else {
                let t = (x - KNEE) / (1.0 - KNEE);
                KNEE + (1.0 - KNEE) * t / (1.0 + t)
            }
        }
    }
}

/// Bytes of the scene targets this quality allocates at `width` x `height`
/// physical pixels, beyond the output itself: multisampled colour, the
/// single-sample HDR texture, and depth (with its samples).
#[must_use]
pub fn target_bytes(quality: RenderQuality, output_bytes_per_pixel: u64, w: u32, h: u32) -> u64 {
    let px = u64::from(w) * u64::from(h);
    let s = u64::from(quality.samples());
    let colour_bpp = if quality.hdr {
        8
    } else {
        output_bytes_per_pixel
    };
    let msaa_colour = if s > 1 { px * s * colour_bpp } else { 0 };
    let hdr = if quality.hdr { px * 8 } else { 0 };
    let depth = px * s * 4;
    msaa_colour + hdr + depth
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormatFeatureFlags as Flags;
    use wgpu::TextureFormatFeatures as Feats;
    use wgpu::TextureUsages as U;

    fn feats(usages: U, flags: Flags) -> Feats {
        Feats {
            allowed_usages: usages,
            flags,
        }
    }

    fn full() -> Feats {
        feats(
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC,
            Flags::FILTERABLE | Flags::MULTISAMPLE_X4 | Flags::MULTISAMPLE_RESOLVE,
        )
    }

    #[test]
    fn caps_from_features() {
        let depth = feats(U::RENDER_ATTACHMENT, Flags::MULTISAMPLE_X4);
        let all = RenderCaps::from_features(full(), full(), depth, false);
        assert_eq!(
            all,
            RenderCaps {
                hdr: true,
                msaa4: true,
                msaa4_ldr: true
            }
        );

        // WebGL2 without a float colour-buffer extension: not renderable.
        let no_float = feats(U::TEXTURE_BINDING, Flags::FILTERABLE);
        let c = RenderCaps::from_features(no_float, full(), depth, false);
        assert!(!c.hdr && !c.msaa4 && c.msaa4_ldr);

        // Renderable but not filterable: no HDR (bloom, #114, filters it).
        let unfiltered = feats(
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
            Flags::MULTISAMPLE_X4 | Flags::MULTISAMPLE_RESOLVE,
        );
        assert!(!RenderCaps::from_features(unfiltered, full(), depth, false).hdr);

        // No resolve on the float format: HDR without MSAA.
        let no_resolve = feats(
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
            Flags::FILTERABLE | Flags::MULTISAMPLE_X4,
        );
        let c = RenderCaps::from_features(no_resolve, full(), depth, false);
        assert!(c.hdr && !c.msaa4);

        // Depth without 4 samples: no MSAA anywhere.
        let flat_depth = feats(U::RENDER_ATTACHMENT, Flags::empty());
        let c = RenderCaps::from_features(full(), full(), flat_depth, false);
        assert!(c.hdr && !c.msaa4 && !c.msaa4_ldr);

        // An output the shader encodes sRGB into: no MSAA without HDR.
        let c = RenderCaps::from_features(full(), full(), depth, true);
        assert!(c.hdr && c.msaa4 && !c.msaa4_ldr);

        assert_eq!(
            {
                let none = feats(U::empty(), Flags::empty());
                RenderCaps::from_features(none, none, none, false)
            },
            RenderCaps::default()
        );
    }

    #[test]
    fn quality_clamps_to_caps() {
        let none = RenderCaps::default();
        assert_eq!(RenderQuality::HIGH.clamp(none), RenderQuality::LOW);
        let ldr_msaa = RenderCaps {
            hdr: false,
            msaa4: false,
            msaa4_ldr: true,
        };
        assert_eq!(
            RenderQuality::HIGH.clamp(ldr_msaa),
            RenderQuality {
                aa: AntiAliasing::Msaa4,
                hdr: false
            }
        );
        let hdr_only = RenderCaps {
            hdr: true,
            msaa4: false,
            msaa4_ldr: true,
        };
        assert_eq!(
            RenderQuality::HIGH.clamp(hdr_only),
            RenderQuality {
                aa: AntiAliasing::Off,
                hdr: true
            }
        );
        let all = RenderCaps {
            hdr: true,
            msaa4: true,
            msaa4_ldr: true,
        };
        for q in [RenderQuality::HIGH, RenderQuality::LOW] {
            assert_eq!(q.clamp(all), q);
        }
        assert_eq!(RenderQuality::default(), RenderQuality::HIGH);
        assert_eq!(RenderQuality::HIGH.samples(), 4);
        assert_eq!(RenderQuality::LOW.samples(), 1);
    }

    #[test]
    fn quality_cycle_visits_all_four() {
        let mut q = RenderQuality::HIGH;
        let mut seen = vec![q];
        for _ in 0..3 {
            q = q.next();
            assert!(!seen.contains(&q));
            seen.push(q);
        }
        assert_eq!(q.next(), RenderQuality::HIGH);
    }

    #[test]
    fn filmic_keeps_authored_colours_and_rolls_off() {
        // Identity up to the knee: the ground and the tokens are untouched.
        for x in [0.0, 0.002, 0.009, 0.3, 0.6, KNEE] {
            assert_eq!(tone_map(ToneMap::Filmic, x), x);
        }
        // Continuous with slope 1 at the knee, monotonic, below 1 for ever.
        let e = 1e-4;
        let slope = (tone_map(ToneMap::Filmic, KNEE + e) - KNEE) / e;
        assert!((slope - 1.0).abs() < 1e-2, "slope {slope}");
        let mut last = 0.0;
        for i in 0..2000 {
            let y = tone_map(ToneMap::Filmic, i as f32 * 0.05);
            assert!(y >= last && y < 1.0);
            last = y;
        }
        assert!((tone_map(ToneMap::Filmic, 1.0) - 0.975).abs() < 1e-6);
        assert!(tone_map(ToneMap::Filmic, 1e6) > 0.999);
        // Bad input never reaches the output as NaN.
        assert_eq!(tone_map(ToneMap::Filmic, f32::NAN), 0.0);
        assert_eq!(tone_map(ToneMap::Filmic, -1.0), 0.0);
    }

    fn srgb_to_linear(c: u8) -> f32 {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn linear_to_srgb(c: f32) -> u8 {
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    #[test]
    fn every_token_reads_as_itself_in_both_themes() {
        for theme in [crate::Theme::night(), crate::Theme::blueprint()] {
            let op = ToneMap::for_style(theme.style);
            for (name, c) in theme.tokens() {
                for ch in c {
                    let out = linear_to_srgb(tone_map(op, srgb_to_linear(ch)));
                    assert!(
                        out.abs_diff(ch) <= 3,
                        "{:?} {name}: {ch} -> {out}",
                        theme.id
                    );
                }
            }
        }
        assert_eq!(ToneMap::for_style(crate::MapStyle::Glass), ToneMap::Filmic);
        assert_eq!(ToneMap::for_style(crate::MapStyle::Ink), ToneMap::Clamp);
    }

    #[test]
    fn clamp_is_flat() {
        for x in [0.0, 0.25, 0.6, 0.95, 1.0] {
            assert_eq!(tone_map(ToneMap::Clamp, x), x);
        }
        assert_eq!(tone_map(ToneMap::Clamp, 7.0), 1.0);
    }

    #[test]
    fn memory_at_the_gate_size() {
        // SDD 19 budget accounting: 2560 x 1440, HDR with 4x MSAA.
        let b = target_bytes(RenderQuality::HIGH, 4, 2560, 1440);
        let px = 2560u64 * 1440;
        assert_eq!(b, px * 4 * 8 + px * 8 + px * 4 * 4);
        // About 118 MB of samples, 29 MB resolved, 59 MB depth.
        assert_eq!(b / 1_000_000, 206);
        assert_eq!(target_bytes(RenderQuality::LOW, 4, 2560, 1440), px * 4);
    }
}
