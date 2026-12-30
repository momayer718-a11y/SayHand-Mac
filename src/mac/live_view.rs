//! Pick one view per ordinary Live request. Keep custom image sizes and
//! other providers intact. No secondary recognition or speculative click.
use super::*;

impl Agent {
    pub(super) fn live_view(&self, f: &Frame, small: bool, why: &str) -> (u32, u32) {
        let normal = self.vision.size(f, small);
        if !small
            || self.always().is_none()
            || self.vision.provider.api != crate::config::Api::OpenAi
            || self.vision.provider.small_height != 600
            || after_marks(why)
        {
            return normal;
        }
        let missed = self.task.steps.last().is_some_and(|s| s.unmoved);
        // An unresponsive target or a rejected stale region deserves the
        // existing sharp view on the next request, not another blind retry.
        if why == "stale" || (why == "next step" && missed) {
            return f.size_in(FULL);
        }
        let new_target = self.task.unseen.is_some()
            || self.feedback.pending.is_some()
            || matches!(
                why,
                "speech" | "display" | "switched" | "new words" | "correction" | "hands off"
            );
        if !new_target {
            return normal;
        }
        // Preserve at least 60% of the logical resolution on a normal desktop.
        // Bound the pixel budget even for ultra-wide and portrait displays.
        let height = ((f.w as f64 * f.h as f64 * 9.0 / 16.0).sqrt() * 0.60).ceil() as u32;
        f.size_in(height.clamp(600, 864))
    }
}
