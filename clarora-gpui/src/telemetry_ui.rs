//! Layout observations use fixed screen and action identifiers only.
use super::*;
use clarora_gpui::telemetry::{Name, viewport_bucket};
use serde_json::{Value, json};

pub(super) struct State {
    page: String,
    entered: Instant,
    bucket: &'static str,
    pending_bucket: Option<&'static str>,
    bucket_revision: u64,
    preview_revision: u64,
    sidebar: bool,
    assistant_panel: bool,
    assistant: bool,
    dictionary: bool,
    pub nav_source: &'static str,
    pub preview_open: bool,
    pub pending_change: Option<std::sync::mpsc::Receiver<bool>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            page: String::new(),
            entered: Instant::now(),
            bucket: "",
            pending_bucket: None,
            bucket_revision: 0,
            preview_revision: 0,
            sidebar: true,
            assistant_panel: false,
            assistant: false,
            dictionary: false,
            nav_source: "other",
            preview_open: false,
            pending_change: None,
        }
    }
}

impl AppView {
    pub(super) fn telemetry_track(&self, name: Name, props: Value) {
        self.telemetry
            .track(name, &self.page, props, self.ui_lang.code(), self.dark);
    }

    pub(super) fn telemetry_shutdown(&mut self) {
        let page = std::mem::take(&mut self.telemetry_ui.page);
        if !page.is_empty() && self.telemetry.enabled() {
            let duration = self
                .telemetry_ui
                .entered
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            self.telemetry.track(
                Name::PageLeave,
                &page,
                json!({"duration_ms":duration}),
                self.ui_lang.code(),
                self.dark,
            );
        }
        self.telemetry.shutdown();
    }

    pub(super) fn telemetry_start(&mut self, window: &Window) {
        self.telemetry_ui.page = self.page.clone();
        self.telemetry_ui.entered = Instant::now();
        self.telemetry_ui.bucket = viewport_bucket(f32::from(window.viewport_size().width));
        self.telemetry_ui.pending_bucket = None;
        self.telemetry_ui.bucket_revision = self.telemetry_ui.bucket_revision.wrapping_add(1);
        self.telemetry_ui.sidebar = self.navigation_open;
        self.telemetry_ui.assistant_panel = self.assistant_open && self.assistant_embedded;
        self.telemetry_ui.assistant = self.assistant_open;
        self.telemetry_ui.dictionary = self.dictionary.lookup.is_some();
        if !self.telemetry.enabled() {
            return;
        }
        let has_ai = ai::load_config(&self.lib).is_ok_and(|config| {
            !config.base_url.is_empty()
                && !config.model.is_empty()
                && !config.credential_id.is_empty()
        });
        let has_cloud = self
            .lib
            .setting("storage_config")
            .ok()
            .and_then(|raw| serde_json::from_str::<backup::StorageConfig>(&raw).ok())
            .is_some_and(|config| {
                !config.endpoint.is_empty()
                    && !config.bucket.is_empty()
                    && !config.access_key_id.is_empty()
                    && !config.credential_id.is_empty()
            });
        self.telemetry_track(
            Name::AppSessionStart,
            json!({
                "viewport_bucket": self.telemetry_ui.bucket,
                "sidebar_open": self.navigation_open,
                "initial_screen": self.page,
                "has_ai_configured": has_ai,
                "has_cloud_configured": has_cloud,
            }),
        );
    }

    pub(super) fn telemetry_navigate(
        &mut self,
        page: String,
        source: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.telemetry_ui.nav_source = source;
        self.handle(Action::Page(page), window, cx);
        self.telemetry_ui.nav_source = "other";
    }

    pub(super) fn telemetry_page_changed(&mut self, window: &Window) {
        let state = &mut self.telemetry_ui;
        if state.page == self.page {
            return;
        }
        let previous = std::mem::replace(&mut state.page, self.page.clone());
        let duration = state.entered.elapsed().as_millis().min(u64::MAX as u128) as u64;
        state.entered = Instant::now();
        let source = state.nav_source;
        let bucket = viewport_bucket(f32::from(window.viewport_size().width));
        if !self.telemetry.enabled() {
            return;
        }
        self.telemetry.track(
            Name::PageLeave,
            &previous,
            json!({
                "duration_ms": duration, "next_screen": self.page, "nav_source": source,
                "sidebar_open": self.navigation_open, "viewport_bucket": bucket,
            }),
            self.ui_lang.code(),
            self.dark,
        );
        self.telemetry_track(
            Name::PageEnter,
            json!({
                "from_screen": previous, "nav_source": source,
                "sidebar_open": self.navigation_open, "viewport_bucket": bucket,
            }),
        );
        if self.page == "sentences" {
            self.telemetry_track(Name::UiAction, json!({"action": "search.open"}));
        }
    }

    pub(super) fn request_telemetry_change(&mut self, enabled: Option<bool>) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.telemetry_ui.pending_change.is_none(),
            "正在更新统计设置"
        );
        self.telemetry_ui.pending_change = self.telemetry.request_change(enabled);
        anyhow::ensure!(
            self.telemetry_ui.pending_change.is_some(),
            "无法更新统计设置，请重试"
        );
        Ok(())
    }

    pub(super) fn telemetry_refresh_preview(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(result) = &self.telemetry_ui.pending_change {
            match result.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(true) => {
                    if self.telemetry.enabled() {
                        self.telemetry_start(window);
                    }
                }
                _ => self.report_status(FeedbackKind::Error, "无法完成统计设置更新，请重试".into()),
            }
            self.telemetry_ui.pending_change = None;
            cx.notify();
        }
        if self.page == "settings" && self.telemetry_ui.preview_open {
            let revision = self.telemetry.preview_revision();
            if revision != self.telemetry_ui.preview_revision {
                self.telemetry_ui.preview_revision = revision;
                cx.notify();
            }
        }
    }

    pub(super) fn telemetry_observe(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        assistant_panel: bool,
    ) {
        if !self.telemetry.enabled() {
            return;
        }
        self.telemetry_page_changed(window);
        let bucket = viewport_bucket(f32::from(window.viewport_size().width));
        if bucket != self.telemetry_ui.bucket && self.telemetry_ui.pending_bucket != Some(bucket) {
            self.telemetry_ui.pending_bucket = Some(bucket);
            self.telemetry_ui.bucket_revision = self.telemetry_ui.bucket_revision.wrapping_add(1);
            let revision = self.telemetry_ui.bucket_revision;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |this, _| {
                    if this.telemetry_ui.bucket_revision == revision
                        && this.telemetry_ui.pending_bucket == Some(bucket)
                    {
                        let previous = std::mem::replace(&mut this.telemetry_ui.bucket, bucket);
                        this.telemetry_ui.pending_bucket = None;
                        this.telemetry_track(
                            Name::LayoutChange,
                            json!({
                                "control": "viewport", "viewport_bucket": bucket,
                                "previous_viewport_bucket": previous,
                            }),
                        );
                    }
                });
            })
            .detach();
        } else if bucket == self.telemetry_ui.bucket {
            self.telemetry_ui.pending_bucket = None;
        }
        for (control, changed, open) in [
            (
                "sidebar",
                self.telemetry_ui.sidebar != self.navigation_open,
                self.navigation_open,
            ),
            (
                "assistant_panel",
                self.telemetry_ui.assistant_panel != assistant_panel,
                assistant_panel,
            ),
        ] {
            if changed {
                self.telemetry_track(
                    Name::LayoutChange,
                    json!({
                        "control": control, "open": open, "viewport_bucket": bucket,
                    }),
                );
            }
        }
        self.telemetry_ui.sidebar = self.navigation_open;
        self.telemetry_ui.assistant_panel = assistant_panel;
        for (panel, changed, open) in [
            (
                "assistant",
                self.telemetry_ui.assistant != self.assistant_open,
                self.assistant_open,
            ),
            (
                "dictionary",
                self.telemetry_ui.dictionary != self.dictionary.lookup.is_some(),
                self.dictionary.lookup.is_some(),
            ),
        ] {
            if changed {
                self.telemetry_track(Name::ModalOrPanel, json!({"panel": panel, "open": open}));
            }
        }
        self.telemetry_ui.assistant = self.assistant_open;
        self.telemetry_ui.dictionary = self.dictionary.lookup.is_some();
    }
}
