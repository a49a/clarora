//! Shared study-panel controls reused by both the audio and video learning views.
use crate::*;

impl AppView {
    /// Whether the current media session has a valid A–B loop (`loop_b > loop_a`).
    pub(crate) fn study_loop_valid(&self) -> bool {
        self.media
            .session
            .loop_a
            .zip(self.media.session.loop_b)
            .is_some_and(|(a, b)| b > a)
    }

    /// Format the A/B loop marker button label from the active playback session.
    pub(crate) fn study_loop_mark_label(
        &self,
        is_start: bool,
        prefix: &str,
        empty_label: &str,
        format_time: fn(f64) -> String,
    ) -> String {
        let point = if is_start {
            self.media.session.loop_a
        } else {
            self.media.session.loop_b
        };
        format!(
            "{prefix}{}",
            point
                .map(format_time)
                .unwrap_or_else(|| empty_label.to_string())
        )
    }

    /// Shared playback speed dropdown menu used by both audio and video study controls.
    pub(crate) fn study_speed_menu(
        &self,
        id: &'static str,
        rates: &[f64],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let options = rates
            .iter()
            .copied()
            .map(|r| {
                (
                    format!("{r}×"),
                    Action::Rate(r),
                    (self.media.rate - r).abs() < 0.001,
                    false,
                )
            })
            .collect();
        self.player_menu(id, format!("{}× ▾", self.media.rate), options, cx)
    }

    /// Shared mute icon + volume slider cluster used by both audio and video controls.
    pub(crate) fn study_volume_control(
        &self,
        mute_id: &'static str,
        tooltip: impl Into<SharedString>,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let cluster = if compact {
            div().flex().items_center().gap_1()
        } else {
            div().flex().items_center().gap_2()
        };
        cluster
            .child(self.player_icon(
                mute_id,
                if self.media.volume == 0. {
                    "muted"
                } else {
                    "volume"
                },
                tooltip,
                Action::Mute,
                cx,
            ))
            .child(self.player_volume(cx))
    }

    /// Shared `Front` / `Back` clip flashcard editor fields for audio and video study panels.
    pub(crate) fn study_clip_editor_fields(&self, horizontal: bool, front_es: &'static str) -> Div {
        let ui = self.ui_lang;
        let front = self.field(crate::InputKey::Front, ui.text("片段原文", front_es));
        let back = self.field(
            crate::InputKey::Back,
            ui.text("片段翻译", "Traducción del fragmento"),
        );
        if horizontal {
            div()
                .flex()
                .gap_3()
                .child(div().flex_1().min_w_0().child(front))
                .child(div().flex_1().min_w_0().child(back))
        } else {
            div().flex().flex_col().gap_5().child(front).child(back)
        }
    }
}
