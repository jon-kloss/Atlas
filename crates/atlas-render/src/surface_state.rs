//! What to do with each result of acquiring the next surface texture.
//!
//! Kept as a plain function over a plain enum so the policy is unit-tested
//! without a GPU.

/// The outcome of `Surface::get_current_texture`, without the texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceStatus {
    Success,
    Suboptimal,
    Timeout,
    Occluded,
    Outdated,
    Lost,
    Validation,
}

/// What the renderer does about a [`SurfaceStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceAction {
    /// Draw into the texture and present it.
    Render,
    /// Draw and present this still usable texture, then reconfigure so the
    /// next one matches the window. Never drops a frame, so a surface that
    /// stays suboptimal cannot leave the window blank.
    RenderThenReconfigure,
    /// Drop the texture, reconfigure the surface, draw on the next frame.
    Reconfigure,
    /// Create the surface again from the window, then configure it.
    Recreate,
    /// Draw nothing this frame and leave the surface as it is.
    Skip,
}

impl SurfaceStatus {
    pub(crate) fn from_wgpu(current: &wgpu::CurrentSurfaceTexture) -> Self {
        use wgpu::CurrentSurfaceTexture as C;
        match current {
            C::Success(_) => Self::Success,
            C::Suboptimal(_) => Self::Suboptimal,
            C::Timeout => Self::Timeout,
            C::Occluded => Self::Occluded,
            C::Outdated => Self::Outdated,
            C::Lost => Self::Lost,
            C::Validation => Self::Validation,
        }
    }
}

/// The surface policy: render on success; render a suboptimal texture and
/// then reconfigure; reconfigure when the surface is outdated; recreate it when lost; skip when the window is
/// hidden, the acquire timed out, or validation failed (already logged by
/// wgpu's error handler).
#[must_use]
pub fn surface_action(status: SurfaceStatus) -> SurfaceAction {
    match status {
        SurfaceStatus::Success => SurfaceAction::Render,
        SurfaceStatus::Suboptimal => SurfaceAction::RenderThenReconfigure,
        SurfaceStatus::Outdated => SurfaceAction::Reconfigure,
        SurfaceStatus::Lost => SurfaceAction::Recreate,
        SurfaceStatus::Timeout | SurfaceStatus::Occluded | SurfaceStatus::Validation => {
            SurfaceAction::Skip
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_has_the_planned_action() {
        let cases = [
            (SurfaceStatus::Success, SurfaceAction::Render),
            (
                SurfaceStatus::Suboptimal,
                SurfaceAction::RenderThenReconfigure,
            ),
            (SurfaceStatus::Outdated, SurfaceAction::Reconfigure),
            (SurfaceStatus::Lost, SurfaceAction::Recreate),
            (SurfaceStatus::Timeout, SurfaceAction::Skip),
            (SurfaceStatus::Occluded, SurfaceAction::Skip),
            (SurfaceStatus::Validation, SurfaceAction::Skip),
        ];
        for (status, action) in cases {
            assert_eq!(surface_action(status), action, "{status:?}");
        }
    }

    #[test]
    fn from_wgpu_maps_textureless_variants() {
        use wgpu::CurrentSurfaceTexture as C;
        assert_eq!(
            SurfaceStatus::from_wgpu(&C::Timeout),
            SurfaceStatus::Timeout
        );
        assert_eq!(
            SurfaceStatus::from_wgpu(&C::Occluded),
            SurfaceStatus::Occluded
        );
        assert_eq!(
            SurfaceStatus::from_wgpu(&C::Outdated),
            SurfaceStatus::Outdated
        );
        assert_eq!(SurfaceStatus::from_wgpu(&C::Lost), SurfaceStatus::Lost);
        assert_eq!(
            SurfaceStatus::from_wgpu(&C::Validation),
            SurfaceStatus::Validation
        );
    }
}
