//! The render quality of a web map run (#228): the `quality` argument of
//! `WebMap.start` and the facts the report records. Plain Rust, so it is
//! tested natively; `web.rs` only copies the values into a JavaScript object.

use atlas_render::{AntiAliasing, Bloom, RenderQuality, Renderer};

/// `high`, `hdr`, `msaa` or `low`; empty means the renderer's default. The
/// names are those of `atlas-bench --quality`.
///
/// # Errors
/// Any other text.
pub fn parse(s: &str) -> Result<RenderQuality, String> {
    match s {
        "" | "high" => Ok(RenderQuality::default()),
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
        _ => Err(format!("invalid quality {s:?}: use high, hdr, msaa or low")),
    }
}

fn aa_name(aa: AntiAliasing) -> String {
    format!("{aa:?}").to_lowercase()
}

/// `hdr+msaa4`, `hdr`, `ldr+msaa4` or `ldr`: the label of
/// `atlas_bench::report::quality_label`, which the gate shows.
#[must_use]
pub fn label(aa: &str, hdr: bool) -> String {
    let base = if hdr { "hdr" } else { "ldr" };
    if aa == "off" {
        base.to_string()
    } else {
        format!("{base}+{aa}")
    }
}

/// What the report records, in the shape of `atlas_bench::RenderInfo`
/// (`aa`, `samples`, `hdr`, `caps`, `target_bytes`, `reduced_from`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub aa: String,
    pub samples: u32,
    pub hdr: bool,
    pub caps_hdr: bool,
    pub caps_msaa4: bool,
    pub caps_msaa4_ldr: bool,
    pub target_bytes: u64,
    /// The quality asked for, when the device reduced it.
    pub reduced_from: Option<(String, bool)>,
}

/// The facts of a started renderer at its current size.
#[must_use]
pub fn facts(renderer: &Renderer, requested: RenderQuality) -> Facts {
    let q = renderer.quality();
    let caps = renderer.caps();
    let size = renderer.size();
    let bpp = renderer.color_format().block_copy_size(None).unwrap_or(4);
    Facts {
        aa: aa_name(q.aa),
        samples: q.samples(),
        hdr: q.hdr,
        caps_hdr: caps.hdr,
        caps_msaa4: caps.msaa4,
        caps_msaa4_ldr: caps.msaa4_ldr,
        target_bytes: atlas_render::target_bytes(q, u64::from(bpp), size.width, size.height),
        reduced_from: (requested != q).then(|| (aa_name(requested.aa), requested.hdr)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse(""), Ok(RenderQuality::HIGH));
        assert_eq!(parse("high"), Ok(RenderQuality::HIGH));
        assert_eq!(parse("low"), Ok(RenderQuality::LOW));
        assert!(parse("hdr").is_ok_and(|q| q.hdr && q.aa == AntiAliasing::Off));
        assert!(parse("msaa").is_ok_and(|q| !q.hdr && q.aa == AntiAliasing::Msaa4));
        assert!(
            parse("ultra")
                .unwrap_err()
                .contains("high, hdr, msaa or low")
        );
    }
}
