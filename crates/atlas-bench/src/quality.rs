//! The `--quality` option and the render facts a frame report records (#228).
//! Everything is read from the renderer's own types, so a quality level the
//! renderer gains later needs no change here.

use atlas_render::{AntiAliasing, Bloom, RenderQuality, Renderer};

use crate::report::{CapsInfo, RenderInfo, quality_label};

/// The `--quality` values, for help text and errors.
pub const QUALITY_NAMES: &str = "high, hdr, msaa or low";

/// Parses `high` (HDR and 4x MSAA, the renderer default), `hdr` (HDR only),
/// `msaa` (4x MSAA on the output format, no HDR) or `low` (the M0 path).
///
/// # Errors
/// Any other text.
pub fn parse_quality(s: &str) -> Result<RenderQuality, String> {
    match s {
        "high" => Ok(RenderQuality::HIGH),
        "hdr" => Ok(RenderQuality {
            aa: AntiAliasing::Off,
            hdr: true,
            // Bloom (#114) is part of `high` only.
            bloom: Bloom::Off,
        }),
        "msaa" => Ok(RenderQuality {
            aa: AntiAliasing::Msaa4,
            hdr: false,
            bloom: Bloom::Off,
        }),
        "low" => Ok(RenderQuality::LOW),
        _ => Err(format!("invalid quality {s:?}: use {QUALITY_NAMES}")),
    }
}

fn aa_name(aa: AntiAliasing) -> String {
    format!("{aa:?}").to_lowercase()
}

/// The report's label for a quality, as the renderer states it.
#[must_use]
pub fn label_of(q: RenderQuality) -> String {
    quality_label(&aa_name(q.aa), q.hdr)
}

/// The facts of a started renderer: quality in force, caps and target
/// memory at its current size. `requested` is what was asked for; it is
/// recorded only when the device reduced it; no request means the
/// renderer's default.
#[must_use]
pub fn render_info(renderer: &Renderer, requested: Option<RenderQuality>) -> RenderInfo {
    let q = renderer.quality();
    let caps = renderer.caps();
    let size = renderer.size();
    let output_bpp = renderer.color_format().block_copy_size(None).unwrap_or(4);
    RenderInfo {
        aa: aa_name(q.aa),
        samples: q.samples(),
        hdr: q.hdr,
        caps: CapsInfo {
            hdr: caps.hdr,
            msaa4: caps.msaa4,
            msaa4_ldr: caps.msaa4_ldr,
        },
        target_bytes: atlas_render::target_bytes(q, u64::from(output_bpp), size.width, size.height),
        bloom: Some(format!("{:?}", q.bloom).to_lowercase()),
        reduced_from: Some(requested.unwrap_or_default())
            .filter(|r| *r != q)
            .map(label_of),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_names_parse_to_the_four_levels() {
        assert_eq!(parse_quality("high"), Ok(RenderQuality::HIGH));
        assert_eq!(parse_quality("low"), Ok(RenderQuality::LOW));
        let hdr = parse_quality("hdr").unwrap();
        assert!(hdr.hdr && hdr.aa == AntiAliasing::Off);
        let msaa = parse_quality("msaa").unwrap();
        assert!(!msaa.hdr && msaa.aa == AntiAliasing::Msaa4);
        // The viewer's cycle visits exactly these four.
        let mut seen = vec![RenderQuality::HIGH];
        let mut q = RenderQuality::HIGH.next();
        while q != RenderQuality::HIGH {
            seen.push(q);
            q = q.next();
        }
        for name in ["high", "hdr", "msaa", "low"] {
            assert!(seen.contains(&parse_quality(name).unwrap()), "{name}");
        }
    }

    #[test]
    fn bad_names_say_what_is_allowed() {
        for bad in ["", "High", "ultra", "hdr+msaa4", " low"] {
            let e = parse_quality(bad).unwrap_err();
            assert!(e.contains(QUALITY_NAMES), "{e}");
        }
    }

    #[test]
    fn labels() {
        assert_eq!(label_of(RenderQuality::HIGH), "hdr+msaa4");
        assert_eq!(label_of(RenderQuality::LOW), "ldr");
        assert_eq!(label_of(parse_quality("hdr").unwrap()), "hdr");
        assert_eq!(label_of(parse_quality("msaa").unwrap()), "ldr+msaa4");
    }
}
