use super::volume_slider;
use iced::advanced::renderer;
use iced::widget::{mouse_area, slider};
use iced::{Element, Fill, Theme, mouse};
use std::ops::RangeInclusive;

pub(super) fn view<'a, Message: Clone + 'a, Renderer: renderer::Renderer + 'a>(
    range: RangeInclusive<f32>,
    step: f32,
    value: f32,
    on_change: impl Fn(f32) -> Message + Clone + 'a,
) -> Element<'a, Message, Theme, Renderer> {
    let (min, max) = (*range.start(), *range.end());
    let control = slider(range, value.clamp(min, max), on_change.clone())
        .step(step)
        .height(22)
        .width(Fill)
        .style(volume_slider::style);
    mouse_area(control)
        .on_scroll(move |delta| {
            let (mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. }) =
                delta;
            let change = if y.is_finite() && y != 0.0 {
                y.signum() * step
            } else {
                0.0
            };
            // Snap to the step grid so repeated wheel steps cannot drift off it.
            let next = ((value + change) / step).round() * step;
            on_change(next.clamp(min, max))
        })
        .into()
}

#[cfg(test)]
mod tests;
