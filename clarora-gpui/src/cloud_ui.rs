//! App-wide cloud operations and opt-in scheduling; all network work is background.
use super::*;

pub(super) struct State {
    pub versions: Vec<backup::BackupVersion>,
    pub plan: Option<backup::CleanupPlan>,
    pub retention: backup::Retention,
    pub automatic: bool,
    pub last_attempt: Instant,
    pub status: String,
}
impl State {
    pub fn new(lib: &Library) -> Self {
        let retention =
            serde_json::from_str(&lib.setting("cloud_retention_v3").unwrap_or_default())
                .unwrap_or_default();
        Self {
            versions: vec![],
            plan: None,
            retention,
            automatic: lib.setting("cloud_auto_sync_v3").ok().as_deref() == Some("true"),
            last_attempt: Instant::now(),
            status: String::new(),
        }
    }
}
impl AppView {
    pub(super) fn cloud_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        ensure!(!self.tasks.cloud.is_running(), "请先完成当前云任务再同步");
        self.flush_writing(cx)?;
        self.cloud.last_attempt = Instant::now();
        #[cfg(feature = "probes")]
        let fixture = self.tasks.backup_fixture;
        let started = self.begin_cloud("正在同步云端资料…", move |lib, cancel, tx| {
            #[cfg(feature = "probes")]
            let storage = if let Some(address) = fixture {
                backup::Storage::loopback_fixture(address)?
            } else {
                backup::Storage::load(&lib)?
            };
            #[cfg(not(feature = "probes"))]
            let storage = backup::Storage::load(&lib)?;
            let result = storage.synchronize(&lib, &cancel, move |progress| {
                let _ = tx.send(TaskUpdate::BackupProgress(progress));
            })?;
            let videos = video_library::Collection::load(&lib)?;
            Ok(Outcome::CloudSynced(result, videos))
        });
        if !started {
            return Ok(());
        }
        self.tasks.backup_progress = Some(backup::UploadProgress {
            stage: backup::UploadStage::Preparing,
            bytes_sent: 0,
            bytes_total: 0,
            bytes_reused: 0,
            files_done: 0,
            files_total: 0,
            current_name: String::new(),
        });
        let _ = window;
        Ok(())
    }
    pub(super) fn poll_auto_cloud_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.cloud.automatic
            || self.cloud.last_attempt.elapsed() < Duration::from_secs(300)
            || self.tasks.foreground.is_running()
            || self.chat.running
            || self.assistant_open
            || self.composer_open
            || !matches!(
                self.page.as_str(),
                "video" | "listening" | "meditation" | "settings"
            )
        {
            return;
        }
        // Active editors keep their unsaved in-memory text. Try when focus returns
        // to the page rather than reloading an editor under the user's cursor.
        if !self.focus.is_focused(window) {
            return;
        }
        self.cloud.last_attempt = Instant::now();
        if let Err(error) = self.cloud_sync(window, cx) {
            self.cloud.status = format!("自动同步未开始：{error:#}");
        }
    }
    pub(super) fn cloud_sync_primary(
        &self,
        cx: &Context<Self>,
        storage_form_open: bool,
    ) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let sync = self
            .button(
                "cloud-sync-now",
                ui.text("立即同步", "Sincronizar ahora"),
                Action::CloudSync,
                cx,
            )
            .disabled(busy);
        let sync = if storage_form_open {
            sync.outline()
        } else {
            sync.primary()
        };
        let view = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(sync)
                    .child(
                        self.button(
                            "cloud-sync-auto",
                            if self.cloud.automatic {
                                ui.text("自动同步：开 · 5分钟", "Sincronización automática cada 5 min")
                            } else {
                                ui.text("自动同步：关", "Sincronización automática desactivada")
                            },
                            Action::CloudAutoSync,
                            cx,
                        )
                        .outline()
                        .selected(self.cloud.automatic)
                        .disabled(busy),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(ui.text(
                        "备份按内容分块去重，恢复前校验完整内容；同步按资料最后修改时间处理覆盖和删除。",
                        "Las copias eliminan bloques duplicados y verifican su integridad antes de restaurar. La sincronización aplica cambios y eliminaciones según la última modificación.",
                    )),
            )
            .when(!self.cloud.status.is_empty(), |v| {
                v.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(div().text_sm().child(self.cloud.status.clone()))
                        .when(
                            !busy
                                && !self
                                    .cloud
                                    .status
                                    .contains(ui.text("同步完成", "Sincronización completada")),
                            |row| {
                                row.child(
                                    self.button(
                                        "cloud-sync-retry",
                                        ui.text("重试同步", "Reintentar sincronización"),
                                        Action::CloudSync,
                                        cx,
                                    )
                                    .small()
                                    .outline(),
                                )
                            },
                        ),
                )
            });
        view.into_any_element()
    }

    pub(super) fn cloud_retention_body(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let busy = self.tasks.foreground.is_running();
        let menu = |which: u8, values: &[usize], unit: &str, current: usize| {
            values
                .iter()
                .map(|value| {
                    (
                        format!("{value}{unit}"),
                        Action::CloudRetention(which, *value),
                        *value == current,
                        false,
                    )
                })
                .collect()
        };
        let mut view = div()
            .flex()
            .flex_col()
            .gap_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .pt_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.surface_menu(
                        "cloud-retain-count",
                        match ui {
                            UiLang::Zh => format!(
                                "至少留 {} 份 ▾",
                                self.cloud.retention.keep_last
                            ),
                            UiLang::Es => format!(
                                "Conservar al menos {} copias ▾",
                                self.cloud.retention.keep_last
                            ),
                        },
                        menu(
                            0,
                            &[1, 3, 5, 10, 20, 50],
                            ui.text("份", "copias"),
                            self.cloud.retention.keep_last,
                        ),
                        cx,
                    ))
                    .child(self.surface_menu(
                        "cloud-retain-days",
                        match ui {
                            UiLang::Zh => format!(
                                "保留近 {} 天 ▾",
                                self.cloud.retention.keep_days
                            ),
                            UiLang::Es => format!(
                                "Conservar los últimos {} días ▾",
                                self.cloud.retention.keep_days
                            ),
                        },
                        menu(
                            1,
                            &[0, 7, 30, 90, 365],
                            ui.text("天", "días"),
                            self.cloud.retention.keep_days as usize,
                        ),
                        cx,
                    ))
                    .child(self.surface_menu(
                        "cloud-orphan-days",
                        match ui {
                            UiLang::Zh => format!(
                                "孤立附件宽限 {} 天 ▾",
                                self.cloud.retention.orphan_days
                            ),
                            UiLang::Es => format!(
                                "Plazo para archivos sin referencias: {} días ▾",
                                self.cloud.retention.orphan_days
                            ),
                        },
                        menu(
                            2,
                            &[1, 7, 30],
                            ui.text("天", "días"),
                            self.cloud.retention.orphan_days as usize,
                        ),
                        cx,
                    )),
            )
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(ui.text(
                "最近份数与保留天数同时生效；仍被备份、同步状态或活动任务引用的附件不会清理。先预览，再确认执行。",
                "Se aplican el número de copias y la antigüedad. Se conservan los archivos que usan copias, sincronizaciones o tareas activas. Revisa la previsualización antes de confirmar.",
            )))
            .child(
                self.button(
                    "cloud-cleanup-preview",
                    ui.text("预览可清理内容", "Previsualizar limpieza"),
                    Action::CloudCleanupPreview,
                    cx,
                )
                .outline()
                .disabled(busy),
            );
        if let Some(plan) = &self.cloud.plan {
            view = view.child(
                div()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(match ui {
                        UiLang::Zh => format!(
                            "将清理 {} 个旧版本、{} 个未引用对象，约 {:.1} MiB。",
                            plan.snapshots.len(),
                            plan.objects.len(),
                            plan.bytes as f64 / 1048576.
                        ),
                        UiLang::Es => format!(
                            "Se eliminarán {} versiones antiguas y {} objetos sin referencias, unos {:.1} MiB.",
                            plan.snapshots.len(),
                            plan.objects.len(),
                            plan.bytes as f64 / 1048576.
                        ),
                    })
                    .child(
                        self.button(
                            "cloud-cleanup-apply",
                            ui.text("确认按预览清理", "Confirmar limpieza"),
                            Action::CloudCleanup,
                            cx,
                        )
                        .danger()
                        .disabled(busy || plan.snapshots.is_empty() && plan.objects.is_empty()),
                    ),
            );
        }
        view.into_any_element()
    }
}
