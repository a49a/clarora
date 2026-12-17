//! Nonblocking account work; rendering reads public snapshots only.
use super::*;
use clarora_gpui::chatgpt;
#[derive(Clone)]
pub(super) enum Command {
    Login(Option<String>),
    Cancel,
    Use(bool),
    /// UI only: switch the visible panel without touching the active service.
    SelectTab(bool),
    /// UI only: expand or collapse the low-frequency custom API fields.
    ToggleAdvanced,
    Profile(String),
    Model(String),
    ReasoningEffort(String),
    Refresh,
    SignOut,
    ImportLegacy,
    Usage,
}
enum Event {
    Open(String),
    Done {
        result: std::result::Result<(chatgpt::Snapshot, String), String>,
        /// Tab to sync after success; `None` for commands that must not move it.
        tab_sync: Option<bool>,
        /// Panel the user was viewing when the command started. A manual tab
        /// switch during the operation wins over this automatic sync.
        tab_at_start: bool,
    },
}
/// Silent model refresh kept separate from manual account work so it never
/// occupies the `busy()` lock or blocks settings buttons.
struct AutoRefresh {
    cancel: Cancel,
    events: mpsc::Receiver<std::result::Result<chatgpt::Snapshot, String>>,
}
const AUTO_REFRESH_INTERVAL: i64 = 6 * 3600;
pub(super) struct State {
    pub snapshot: chatgpt::Snapshot,
    pub status: String,
    pub error: String,
    /// Visible panel is independent from the active service so signed-out users
    /// can inspect the ChatGPT panel instead of hitting an error.
    pub view_tab_chatgpt: bool,
    pub custom_advanced_open: bool,
    /// Inline "save as a new configuration" bar under the custom API form.
    pub save_as_open: bool,
    cancel: Option<Cancel>,
    events: Option<mpsc::Receiver<Event>>,
    auto: Option<AutoRefresh>,
    auto_refreshed_profile: Option<String>,
}
impl State {
    pub(super) fn busy(&self) -> bool {
        self.cancel.is_some()
    }
    pub fn new(lib: &Library) -> Self {
        let result = chatgpt::snapshot(lib);
        let snapshot = result.as_ref().cloned().unwrap_or_default();
        Self {
            view_tab_chatgpt: snapshot.enabled,
            snapshot,
            status: String::new(),
            error: result.err().map(|e| e.to_string()).unwrap_or_default(),
            custom_advanced_open: false,
            save_as_open: false,
            cancel: None,
            events: None,
            auto: None,
            auto_refreshed_profile: None,
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::SeqCst);
        }
        if let Some(auto) = &self.auto {
            auto.cancel.store(true, Ordering::SeqCst);
        }
    }
}
/// Friendly reasoning-level labels shared by both AI service panels. Unknown
/// values pass through so a server-provided level is never hidden.
pub(super) fn reasoning_label(ui: UiLang, effort: &str) -> String {
    match (ui, effort) {
        (_, "") => ui.text("默认", "Predeterminado").into(),
        (UiLang::Zh, "none") => "关闭 (none)".into(),
        (UiLang::Es, "none") => "Desactivado (none)".into(),
        (UiLang::Zh, "minimal") => "极低 (minimal)".into(),
        (UiLang::Es, "minimal") => "Mínimo (minimal)".into(),
        (UiLang::Zh, "low") => "低 (low)".into(),
        (UiLang::Es, "low") => "Bajo (low)".into(),
        (UiLang::Zh, "medium") => "中 (medium)".into(),
        (UiLang::Es, "medium") => "Medio (medium)".into(),
        (UiLang::Zh, "high") => "高 (high)".into(),
        (UiLang::Es, "high") => "Alto (high)".into(),
        (UiLang::Zh, "xhigh") => "极高 (xhigh)".into(),
        (UiLang::Es, "xhigh") => "Muy alto (xhigh)".into(),
        (UiLang::Zh, "max") => "最高 (max)".into(),
        (UiLang::Es, "max") => "Máximo (max)".into(),
        _ => effort.to_string(),
    }
}

impl AppView {
    fn cancel_auto_refresh(&mut self) {
        if let Some(auto) = self.chatgpt.auto.take() {
            auto.cancel.store(true, Ordering::SeqCst);
        }
    }
    /// Refresh a stale model catalog quietly at startup and when opening settings.
    /// At most one automatic attempt per profile per session; failures keep the
    /// cached catalog and never surface an error.
    pub(super) fn maybe_refresh_chatgpt_models(&mut self) {
        if self.chatgpt.busy() || self.chatgpt.auto.is_some() {
            return;
        }
        if self.chat.running
            || self.tasks.foreground.is_running()
            || self.tasks.audio_subtitles.lane.is_running()
            || self.tasks.video_job.is_some()
        {
            return;
        }
        let now = chatgpt::current_unix_secs();
        let Some(p) = self.chatgpt.snapshot.current() else {
            return;
        };
        if !(p.connected && p.sharing) {
            return;
        }
        if self.chatgpt.auto_refreshed_profile.as_deref() == Some(p.id.as_str()) {
            return;
        }
        if !p.models.is_empty() && now.saturating_sub(p.models_updated_at) < AUTO_REFRESH_INTERVAL {
            return;
        }
        let profile = p.id.clone();
        let client = chatgpt::Client::new(&self.lib);
        let cancel = process::cancel_token();
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.chatgpt.auto_refreshed_profile = Some(profile);
        self.chatgpt.auto = Some(AutoRefresh { cancel, events: rx });
        std::thread::spawn(move || {
            let result = client
                .refresh_models(&token)
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
    }
    fn poll_chatgpt_auto(&mut self) -> bool {
        let finished = match self.chatgpt.auto.as_ref() {
            Some(auto) => match auto.events.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(String::new())),
            },
            None => None,
        };
        let Some(result) = finished else {
            return false;
        };
        self.chatgpt.auto = None;
        match result {
            Ok(state) => {
                let added = state.models_added;
                self.chatgpt.snapshot = state;
                if added > 0 {
                    self.chatgpt.status = format!("已同步最新 ChatGPT 模型（新增 {added} 个）");
                }
                true
            }
            // Offline/proxy failures stay silent; the cached catalog remains usable.
            Err(_) => false,
        }
    }
    pub(super) fn handle_chatgpt(
        &mut self,
        mut command: Command,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if matches!(command, Command::Usage) {
            cx.open_url("https://chatgpt.com/#settings");
            return Ok(());
        }
        if matches!(command, Command::ToggleAdvanced) {
            self.chatgpt.custom_advanced_open = !self.chatgpt.custom_advanced_open;
            return Ok(());
        }
        // Switching panels is pure UI. Only an active-service change goes through
        // the busy/task guards below, so signed-out users never get an error here.
        if let Command::SelectTab(chatgpt) = command {
            self.chatgpt.view_tab_chatgpt = chatgpt;
            if self.chatgpt.busy() {
                return Ok(());
            }
            let ready = self
                .chatgpt
                .snapshot
                .current()
                .is_some_and(|p| p.connected && p.sharing && !p.model.is_empty());
            let enabled = self.chatgpt.snapshot.enabled;
            command = if chatgpt && ready && !enabled {
                Command::Use(true)
            } else if !chatgpt && enabled {
                Command::Use(false)
            } else {
                // Leaving ChatGPT keeps the custom panel free of stale account
                // messages; returning later still shows the last real feedback.
                if !chatgpt {
                    self.chatgpt.status.clear();
                }
                return Ok(());
            };
        }
        // A manual command always takes priority over a silent refresh.
        self.cancel_auto_refresh();
        if matches!(command, Command::Login(_) | Command::Profile(_)) {
            self.chatgpt.auto_refreshed_profile = None;
        }
        if matches!(command, Command::Cancel) {
            if let Some(c) = &self.chatgpt.cancel {
                c.store(true, Ordering::SeqCst);
                self.chatgpt.status = "正在取消 ChatGPT 操作…".into();
            }
            return Ok(());
        }
        ensure!(
            self.chatgpt.cancel.is_none(),
            "请先完成或取消当前 ChatGPT 操作"
        );
        ensure!(
            !self.chat.running
                && !self.tasks.foreground.is_running()
                && !self.tasks.audio_subtitles.lane.is_running()
                && self.tasks.video_job.is_none(),
            "请先完成或取消正在使用 AI 的任务，再更改服务或账户"
        );
        if matches!(command, Command::Login(_)) {
            ensure!(
                !self.focus_mode.active(),
                "请先退出电脑专注，再打开浏览器登录 ChatGPT"
            );
        }
        let client = chatgpt::Client::new(&self.lib);
        let lib = self.lib.clone();
        let cancel = process::cancel_token();
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.chatgpt.cancel = Some(cancel);
        self.chatgpt.events = Some(rx);
        self.chatgpt.error.clear();
        self.chatgpt.status = if matches!(command, Command::Login(_)) {
            "正在准备浏览器登录…"
        } else {
            "正在更新 ChatGPT 设置…"
        }
        .into();
        let tab_sync = match &command {
            Command::Login(_) | Command::Use(true) => Some(true),
            Command::Use(false) => Some(false),
            _ => None,
        };
        let tab_at_start = self.chatgpt.view_tab_chatgpt;
        std::thread::spawn(move || {
            let result = (|| -> Result<(chatgpt::Snapshot, String)> {
                let (state, message) = match command {
                    Command::Login(profile) => {
                        let state = client.sign_in(profile.as_deref(), &token, |address| {
                            tx.send(Event::Open(address.into()))
                                .map_err(|_| anyhow::anyhow!("应用已关闭"))
                        })?;
                        let message = match state.current() {
                            Some(p) if !p.sharing => "已登录，但尚未授权会员使用；可点击重新授权",
                            Some(p) if p.models.is_empty() => {
                                "已登录，暂未读到可用模型，请点击刷新模型"
                            }
                            _ => "已连接 ChatGPT，学习助手将使用所选会员账户",
                        };
                        (state, message.into())
                    }
                    Command::Use(enabled) => (
                        chatgpt::set_enabled(&lib, enabled)?,
                        if enabled {
                            "已切换到 ChatGPT 会员"
                        } else {
                            "已切换到自定义 AI 服务，使用你配置的地址和模型"
                        }
                        .into(),
                    ),
                    Command::Profile(id) => {
                        let state = client.select_profile(&id)?;
                        if state.current().is_some_and(|p| p.connected && p.sharing) {
                            (
                                client.refresh_models(&token)?,
                                "已切换 ChatGPT 账户并更新模型".into(),
                            )
                        } else {
                            (state, "已选择账户，请重新登录或授权会员使用".into())
                        }
                    }
                    Command::Model(model) => {
                        (client.select_model(&model)?, "已更新 ChatGPT 模型".into())
                    }
                    Command::ReasoningEffort(effort) => {
                        let state = client.select_reasoning_effort(&effort)?;
                        (
                            state,
                            if effort.is_empty() {
                                "已使用模型默认思考强度"
                            } else {
                                "已更新 ChatGPT 思考强度"
                            }
                            .into(),
                        )
                    }
                    Command::Refresh => (
                        client.refresh_models(&token)?,
                        "已更新当前账户的模型目录".into(),
                    ),
                    Command::SignOut => {
                        let (state, revoked) = client.sign_out(&token)?;
                        (
                            state,
                            if revoked {
                                "已退出 ChatGPT 并撤销本次登录；原账户注册保留"
                            } else {
                                "已清除本机登录；远端撤销未确认，请到 ChatGPT 设置断开 Clarora 授权"
                            }
                            .into(),
                        )
                    }
                    Command::ImportLegacy => (
                        chatgpt::import_legacy(&lib)?,
                        "已导入旧 ChatGPT 登录，后续按所选密钥存储方式读取".into(),
                    ),
                    Command::Cancel
                    | Command::Usage
                    | Command::SelectTab(_)
                    | Command::ToggleAdvanced => unreachable!(),
                };
                Ok((state, message))
            })()
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Event::Done {
                result,
                tab_sync,
                tab_at_start,
            });
        });
        Ok(())
    }
    pub(super) fn poll_chatgpt(&mut self, cx: &mut Context<Self>) -> bool {
        let auto_changed = self.poll_chatgpt_auto();
        let events = self
            .chatgpt
            .events
            .as_ref()
            .map(|r| r.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let mut changed = !events.is_empty();
        changed |= auto_changed;
        for event in events {
            match event {
                Event::Open(address) => {
                    if self
                        .chatgpt
                        .cancel
                        .as_ref()
                        .is_some_and(|c| !c.load(Ordering::SeqCst))
                    {
                        cx.open_url(&address);
                        self.chatgpt.status =
                            "请在浏览器完成 ChatGPT 登录与授权，可继续切换栏目学习。".into();
                    }
                }
                Event::Done {
                    result,
                    tab_sync,
                    tab_at_start,
                } => {
                    self.chatgpt.cancel = None;
                    self.chatgpt.events = None;
                    match result {
                        Ok((state, message)) => {
                            // A manual tab switch during the operation wins.
                            if let Some(target) = tab_sync
                                && self.chatgpt.view_tab_chatgpt == tab_at_start
                            {
                                self.chatgpt.view_tab_chatgpt = target && state.enabled;
                            }
                            self.chatgpt.snapshot = state;
                            self.chatgpt.status = message;
                            self.chatgpt.error.clear();
                        }
                        Err(error) => {
                            if let Ok(state) = chatgpt::snapshot(&self.lib) {
                                self.chatgpt.snapshot = state;
                            }
                            self.chatgpt.error = error;
                            self.chatgpt.status.clear();
                        }
                    }
                }
            }
        }
        changed
    }
    pub(super) fn chatgpt_settings(&self, cx: &Context<Self>) -> AnyElement {
        let ui = self.ui_lang;
        let state = &self.chatgpt.snapshot;
        let busy = self.chatgpt.busy();
        let locked = busy
            || self.chat.running
            || self.tasks.foreground.is_running()
            || self.tasks.audio_subtitles.lane.is_running()
            || self.tasks.video_job.is_some();
        let action = |c| Action::ChatGpt(c);
        let muted = cx.theme().muted_foreground;
        let mut panel = panel(cx)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ui.text("AI 服务", "Servicio de IA")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                self.button(
                                    "chatgpt-use",
                                    ui.text("ChatGPT 会员", "Suscripción de ChatGPT"),
                                    action(Command::SelectTab(true)),
                                    cx,
                                )
                                .outline()
                                .selected(self.chatgpt.view_tab_chatgpt),
                            )
                            .child(
                                self.button(
                                    "chatgpt-compatible",
                                    ui.text("自定义 API 服务", "Servicio de API personalizado"),
                                    action(Command::SelectTab(false)),
                                    cx,
                                )
                                .outline()
                                .selected(!self.chatgpt.view_tab_chatgpt),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_full()
                            .bg(cx.theme().primary.opacity(0.14))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .child(if state.enabled {
                                ui.text(
                                    "✓ 当前生效：ChatGPT 会员",
                                    "✓ Vigente: Suscripción de ChatGPT",
                                )
                            } else {
                                ui.text("✓ 当前生效：自定义 API", "✓ Vigente: API personalizada")
                            }),
                    ),
            );
        if self.chatgpt.view_tab_chatgpt {
            if state.needs_legacy_import {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_sm().child(
                            ui.text("旧登录保存在钥匙串中，默认不读取。可以重新登录，或主动授权导入一次。", "Hay un inicio de sesión anterior en el llavero. Puedes iniciar sesión o autorizar su importación."),
                        ))
                        .child(
                            self.button(
                                "chatgpt-import-legacy",
                                ui.text("导入旧 ChatGPT 登录（需钥匙串授权）", "Importar el acceso anterior a ChatGPT (requiere permiso)"),
                                action(Command::ImportLegacy),
                                cx,
                            )
                            .outline()
                            .disabled(locked),
                        ),
                );
            }
            match state.current().filter(|p| p.connected) {
                Some(p) => {
                    let account = if p.email.is_empty() {
                        "ChatGPT".to_string()
                    } else {
                        p.email.clone()
                    };
                    panel = panel.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if p.sharing {
                                match ui {
                                    UiLang::Zh => format!("✓ 已连接 · {account}"),
                                    UiLang::Es => format!("✓ Conectado · {account}"),
                                }
                            } else {
                                ui.text(
                                    "✓ 已连接 · 尚未授权会员使用",
                                    "✓ Conectado · Autorización pendiente",
                                )
                                .into()
                            }),
                    );
                    if !p.sharing {
                        panel = panel.child(
                            self.button(
                                "chatgpt-reconnect",
                                ui.text("重新登录 / 授权", "Iniciar sesión o autorizar"),
                                action(Command::Login(Some(p.id.clone()))),
                                cx,
                            )
                            .primary()
                            .tooltip(ui.text(
                                "同意会员使用权限后，ChatGPT 会员即可驱动学习助手、字幕翻译与学习路线",
                                "Autoriza el uso de la suscripción para el asistente, los subtítulos y la ruta de estudio",
                            ))
                            .disabled(locked || self.focus_mode.active()),
                        );
                    }
                    let models = p
                        .models
                        .iter()
                        .map(|m| {
                            (
                                m.display_name.clone(),
                                action(Command::Model(m.slug.clone())),
                                m.slug == p.model,
                                locked || !p.connected,
                            )
                        })
                        .collect();
                    let model_label = {
                        let model = p
                            .models
                            .iter()
                            .find(|m| m.slug == p.model)
                            .map(|m| m.display_name.as_str())
                            .unwrap_or(ui.text("请先刷新模型", "Actualiza los modelos primero"));
                        match ui {
                            UiLang::Zh => format!("模型：{model} ▾"),
                            UiLang::Es => format!("Modelo: {model} ▾"),
                        }
                    };
                    // Old cached catalogs have no levels; keep the menu usable
                    // with the common set instead of hiding the setting.
                    let mut effort_levels = p
                        .models
                        .iter()
                        .find(|m| m.slug == p.model)
                        .map(|m| m.reasoning_levels.clone())
                        .filter(|levels| !levels.is_empty())
                        .unwrap_or_else(|| {
                            ["low", "medium", "high", "xhigh"]
                                .iter()
                                .map(|level| level.to_string())
                                .collect()
                        });
                    if !p.reasoning_effort.is_empty()
                        && !effort_levels.iter().any(|l| l == &p.reasoning_effort)
                    {
                        effort_levels.push(p.reasoning_effort.clone());
                    }
                    let mut efforts = vec![(
                        ui.text("默认", "Predeterminado").to_string(),
                        action(Command::ReasoningEffort(String::new())),
                        p.reasoning_effort.is_empty(),
                        locked || !p.connected,
                    )];
                    efforts.extend(effort_levels.iter().map(|level| {
                        (
                            reasoning_label(ui, level),
                            action(Command::ReasoningEffort(level.clone())),
                            p.reasoning_effort == *level,
                            locked || !p.connected,
                        )
                    }));
                    let effort_label = reasoning_label(ui, &p.reasoning_effort);
                    let effort_menu_label = match ui {
                        UiLang::Zh => format!("思考强度：{effort_label} ▾"),
                        UiLang::Es => format!("Intensidad: {effort_label} ▾"),
                    };
                    let mut accounts: Vec<(String, Action, bool, bool)> = vec![];
                    if state.profiles.len() > 1 {
                        accounts.extend(state.profiles.iter().map(|profile| {
                            (
                                format!(
                                    "{}{}",
                                    profile.label(),
                                    if profile.connected {
                                        ""
                                    } else {
                                        " · 需登录"
                                    }
                                ),
                                action(Command::Profile(profile.id.clone())),
                                profile.id == state.active,
                                locked,
                            )
                        }));
                    }
                    accounts.push((
                        ui.text("添加其他账户", "Añadir otra cuenta").into(),
                        action(Command::Login(None)),
                        false,
                        locked || self.focus_mode.active(),
                    ));
                    accounts.push((
                        ui.text("重新登录 / 授权", "Iniciar sesión o autorizar")
                            .into(),
                        action(Command::Login(Some(p.id.clone()))),
                        false,
                        locked || self.focus_mode.active(),
                    ));
                    accounts.push((
                        ui.text("查看会员用量与授权", "Ver uso y permisos").into(),
                        action(Command::Usage),
                        false,
                        false,
                    ));
                    accounts.push((
                        ui.text("退出当前账户", "Cerrar sesión").into(),
                        action(Command::SignOut),
                        false,
                        locked || !p.connected,
                    ));
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(self.surface_menu("chatgpt-model", model_label, models, cx))
                            .child(self.surface_menu(
                                "chatgpt-reasoning",
                                effort_menu_label,
                                efforts,
                                cx,
                            ))
                            .child(
                                self.button(
                                    "chatgpt-refresh",
                                    ui.text("刷新模型", "Actualizar modelos"),
                                    action(Command::Refresh),
                                    cx,
                                )
                                .outline()
                                .disabled(locked || !p.connected || !p.sharing),
                            )
                            .child(self.surface_menu(
                                "chatgpt-account-menu",
                                ui.text("账户管理 ▾", "Cuenta y permisos ▾").into(),
                                accounts,
                                cx,
                            ))
                            .when(busy, |row| {
                                row.child(
                                    self.button(
                                        "chatgpt-cancel",
                                        ui.text("取消操作", "Cancelar operación"),
                                        action(Command::Cancel),
                                        cx,
                                    )
                                    .outline(),
                                )
                            }),
                    );
                }
                None => {
                    panel = panel.child(div().text_sm().text_color(muted).child(
                        ui.text("用你的 ChatGPT 会员额度驱动学习助手、字幕翻译与学习路线，无需填写 API Key。", "Usa tu suscripción de ChatGPT para el asistente, la traducción de subtítulos y la ruta de estudio sin escribir una clave API."),
                    ));
                    let mut row = div().flex().items_center().gap_2().flex_wrap().child(
                        self.button(
                            "chatgpt-login",
                            "Continue with ChatGPT",
                            action(Command::Login(state.login_profile().map(|p| p.id.clone()))),
                            cx,
                        )
                        .primary()
                        .tooltip(ui.text(
                            "继续所选账户或上次未完成的登录，复用已有应用注册",
                            "Continúa con la cuenta elegida o con el último inicio pendiente",
                        ))
                        .disabled(locked || self.focus_mode.active()),
                    );
                    if !state.profiles.is_empty() {
                        let mut registrations = state
                            .profiles
                            .iter()
                            .map(|p| {
                                (
                                    format!(
                                        "{}{}",
                                        p.label(),
                                        if p.connected { "" } else { " · 需登录" }
                                    ),
                                    action(Command::Profile(p.id.clone())),
                                    p.id == state.active,
                                    locked,
                                )
                            })
                            .collect::<Vec<_>>();
                        registrations.push((
                            ui.text("添加其他账户", "Añadir otra cuenta").into(),
                            action(Command::Login(None)),
                            false,
                            locked || self.focus_mode.active(),
                        ));
                        row = row.child(
                            self.surface_menu(
                                "chatgpt-account",
                                ui.text(
                                    "选择已有的 ChatGPT 注册 ▾",
                                    "Elegir un registro de ChatGPT ▾",
                                )
                                .into(),
                                registrations,
                                cx,
                            ),
                        );
                    }
                    if busy {
                        row = row.child(
                            self.button(
                                "chatgpt-cancel",
                                ui.text("取消操作", "Cancelar operación"),
                                action(Command::Cancel),
                                cx,
                            )
                            .outline(),
                        );
                    }
                    panel = panel.child(row);
                }
            }
            if !self.chatgpt.status.is_empty() {
                panel = panel.child(div().text_sm().child(self.chatgpt.status.clone()));
            }
            if !self.chatgpt.error.is_empty() {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div().text_sm().text_color(cx.theme().danger).child(
                                self.chatgpt
                                    .error
                                    .split("\n诊断：")
                                    .next()
                                    .unwrap_or("")
                                    .to_string(),
                            ),
                        )
                        .child(
                            div().child(
                                self.button(
                                    "chatgpt-copy-error",
                                    ui.text("复制错误详情", "Copiar detalles del error"),
                                    Action::CopySelection(self.chatgpt.error.clone()),
                                    cx,
                                )
                                .outline()
                                .small(),
                            ),
                        ),
                );
            }
            panel = panel
                .child(div().text_xs().text_color(muted).child(ui.text("登录凭证在本机加密保存，不进入资料备份；可在「本机与安全 → 密钥存储」开启系统凭证库。", "Las credenciales se cifran en este equipo y no entran en las copias de seguridad; puedes activar el almacén del sistema en «Equipo y seguridad → Almacén de claves».")))
                .child(div().text_xs().text_color(muted).child(ui.text("若使用远端语音转写或独立视觉 OCR，可在「AI 服务」切到「自定义 API 服务」配置，并在「语音转写」分区选择远端转写。", "Para transcripción remota de voz u OCR visual independiente, usa «Servicio de API personalizado» en «Servicio de IA» y elige la transcripción remota en «Transcripción».")));
        } else {
            let provider = self.value(crate::InputKey::AiProvider, cx);
            let base_url = self.value(crate::InputKey::BaseUrl, cx);
            let selected = match provider.as_str() {
                ai::PROVIDER_OPENCODE_GO => ai::PROVIDER_OPENCODE_GO,
                ai::PROVIDER_DEEPSEEK => ai::PROVIDER_DEEPSEEK,
                _ => ai::PROVIDER_CUSTOM,
            };
            // Metadata-only: rendering must never reach the keychain.
            let saved_key = ai::key_status(self.data.saved_ai.as_ref(), &provider, &base_url);
            // Empty means the provider default, which keeps every compatible
            // third-party API working without an extra parameter.
            let reasoning = self.value(crate::InputKey::AiReasoningEffort, cx);
            let mut efforts = vec![(
                ui.text("默认", "Predeterminado").to_string(),
                Action::AiReasoningEffort(String::new()),
                reasoning.is_empty(),
                locked,
            )];
            for level in ["low", "medium", "high", "xhigh", "max"] {
                efforts.push((
                    reasoning_label(ui, level),
                    Action::AiReasoningEffort(level.into()),
                    reasoning == level,
                    locked,
                ));
            }
            let reasoning_menu_label = match ui {
                UiLang::Zh => format!("思考强度：{} ▾", reasoning_label(ui, &reasoning)),
                UiLang::Es => format!("Intensidad: {} ▾", reasoning_label(ui, &reasoning)),
            };
            let controls = div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(self.surface_menu(
                    "ai-provider",
                    match ui {
                        UiLang::Zh => format!("服务类型：{} ▾", ai::provider_label(selected)),
                        UiLang::Es => format!("Proveedor: {} ▾", ai::provider_label(selected)),
                    },
                    vec![
                        (
                            ai::provider_label(ai::PROVIDER_CUSTOM).into(),
                            Action::SelectAiProvider(ai::PROVIDER_CUSTOM.into()),
                            selected == ai::PROVIDER_CUSTOM,
                            locked,
                        ),
                        (
                            ai::provider_label(ai::PROVIDER_OPENCODE_GO).into(),
                            Action::SelectAiProvider(ai::PROVIDER_OPENCODE_GO.into()),
                            selected == ai::PROVIDER_OPENCODE_GO,
                            locked,
                        ),
                        (
                            ai::provider_label(ai::PROVIDER_DEEPSEEK).into(),
                            Action::SelectAiProvider(ai::PROVIDER_DEEPSEEK.into()),
                            selected == ai::PROVIDER_DEEPSEEK,
                            locked,
                        ),
                    ],
                    cx,
                ))
                .child(self.surface_menu("ai-reasoning-effort", reasoning_menu_label, efforts, cx));
            if !self.data.ai_profiles.is_empty() {
                let count = self.data.ai_profiles.len();
                let mut chips = div().flex().items_center().gap_2().flex_wrap();
                for profile in &self.data.ai_profiles {
                    let active = profile.id == self.data.active_ai_profile;
                    let name = ai::display_profile_name(profile);
                    chips = chips.child(
                        self.button(
                            format!("ai-profile-{}", profile.id),
                            format!(
                                "{}{}",
                                if active { "✓ " } else { "" },
                                crate::ui::chip_label(&name)
                            ),
                            Action::SelectAiProfile(profile.id.clone()),
                            cx,
                        )
                        .tooltip(name)
                        .outline()
                        .small()
                        .selected(active)
                        .disabled(locked),
                    );
                }
                let title = match ui {
                    UiLang::Zh if count > 1 => format!("已保存配置（{count}）"),
                    UiLang::Zh => "已保存配置".into(),
                    UiLang::Es if count > 1 => format!("Configuraciones guardadas ({count})"),
                    UiLang::Es => "Configuraciones guardadas".into(),
                };
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_xs().text_color(muted).child(title))
                        .child(chips),
                );
            }
            panel = panel.child(controls);
            if selected == ai::PROVIDER_OPENCODE_GO {
                panel = panel.child(div().text_sm().text_color(muted).child(match ui {
                    UiLang::Zh => format!(
                        "固定地址：{} · 模型示例：deepseek-v4.1-flash、glm-5.3、kimi-k3 · 仅支持聊天，远端转写请使用本地模型。",
                        ai::OPENCODE_GO_BASE_URL
                    ),
                    UiLang::Es => format!(
                        "Dirección fija: {} · Modelos: deepseek-v4.1-flash, glm-5.3, kimi-k3 · Solo chat; para transcripción remota usa un modelo local.",
                        ai::OPENCODE_GO_BASE_URL
                    ),
                }));
            } else if selected == ai::PROVIDER_DEEPSEEK {
                panel = panel.child(div().text_sm().text_color(muted).child(match ui {
                    UiLang::Zh => format!(
                        "固定地址：{} · 模型示例：deepseek-flash、deepseek-v4-pro · 仅支持聊天，远端转写请使用本地模型。",
                        ai::DEEPSEEK_BASE_URL
                    ),
                    UiLang::Es => format!(
                        "Dirección fija: {} · Modelos: deepseek-flash, deepseek-v4-pro · Solo chat; para transcripción remota usa un modelo local.",
                        ai::DEEPSEEK_BASE_URL
                    ),
                }));
            } else {
                panel = panel.child(self.field(
                    crate::InputKey::BaseUrl,
                    ui.text("API Base URL", "URL base de la API"),
                ));
            }
            let vision_model = self.value(crate::InputKey::VisionModel, cx);
            panel = panel
                .child(self.field(
                    crate::InputKey::Model,
                    ui.text(
                        "模型 ID（聊天与远端转写共用）",
                        "ID del modelo (chat y transcripción remota)",
                    ),
                ))
                .child({
                    let (badge, badge_bg, badge_fg) = match &saved_key {
                        ai::KeyStatus::Configured { hint } if hint.is_empty() => (
                            ui.text("✓ 已配置", "✓ Configurada").to_string(),
                            cx.theme().primary.opacity(0.14),
                            cx.theme().primary,
                        ),
                        ai::KeyStatus::Configured { hint } => (
                            match ui {
                                UiLang::Zh => format!("✓ 已配置 · {hint}"),
                                UiLang::Es => format!("✓ Configurada · {hint}"),
                            },
                            cx.theme().primary.opacity(0.14),
                            cx.theme().primary,
                        ),
                        ai::KeyStatus::NeedsReentry => (
                            ui.text("需重新填写", "Requiere clave nueva").to_string(),
                            cx.theme().danger.opacity(0.12),
                            cx.theme().danger,
                        ),
                        ai::KeyStatus::Missing => (
                            ui.text("未配置", "Sin configurar").to_string(),
                            cx.theme().muted,
                            muted,
                        ),
                    };
                    let explanation = match &saved_key {
                        ai::KeyStatus::Configured { .. } => ui.text(
                            "留空保留已保存密钥，输入新密钥可覆盖",
                            "Déjala vacía para conservar la clave guardada o escribe una nueva.",
                        ),
                        ai::KeyStatus::NeedsReentry => ui.text(
                            "切换服务或地址后不沿用旧密钥，请重新输入",
                            "Al cambiar de proveedor o dirección debes introducir la clave de nuevo.",
                        ),
                        ai::KeyStatus::Missing => ui.text(
                            "请填写当前服务商提供的 API Key",
                            "Introduce la clave API de este proveedor.",
                        ),
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .flex_wrap()
                                .child(div().text_sm().child("API Key"))
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded_full()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .bg(badge_bg)
                                        .text_color(badge_fg)
                                        .child(badge),
                                ),
                        )
                        .child(Input::new(&self.inputs[crate::InputKey::ChatKey]))
                        .child(div().text_xs().text_color(muted).child(explanation))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            self.button(
                                "ai-advanced",
                                if self.chatgpt.custom_advanced_open {
                                    ui.text("收起视觉模型 ▴", "Ocultar modelo visual ▴")
                                } else {
                                    ui.text(
                                        "视觉模型（OCR，可选）▾",
                                        "Modelo visual (OCR, opcional) ▾",
                                    )
                                },
                                action(Command::ToggleAdvanced),
                                cx,
                            )
                            .outline()
                            .selected(self.chatgpt.custom_advanced_open),
                        )
                        .when(
                            !self.chatgpt.custom_advanced_open && !vision_model.trim().is_empty(),
                            |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(ui.text("已保留视觉模型", "Modelo visual guardado")),
                                )
                            },
                        ),
                );
            if self.chatgpt.custom_advanced_open {
                panel = panel.child(self.field(
                    crate::InputKey::VisionModel,
                    ui.text(
                        "视觉模型（可选，留空使用共用模型）",
                        "Modelo visual (opcional)",
                    ),
                ));
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        self.button(
                            "save-ai",
                            ui.text("保存 AI 服务", "Guardar servicio de IA"),
                            Action::SaveAi,
                            cx,
                        )
                        .primary()
                        .disabled(self.tasks.foreground.is_running()),
                    )
                    .child(
                        self.button(
                            "save-ai-profile",
                            ui.text("另存为新配置", "Guardar como nueva configuración"),
                            Action::ToggleSaveAiProfile(!self.chatgpt.save_as_open),
                            cx,
                        )
                        .outline()
                        .selected(self.chatgpt.save_as_open)
                        .disabled(locked),
                    ),
            );
            if self.chatgpt.save_as_open {
                panel = panel.child(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().accent.opacity(0.35))
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(self.field(
                            crate::InputKey::AiProfileName,
                            ui.text("新配置名称", "Nombre de la nueva configuración"),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(
                                    self.button(
                                        "save-ai-profile-confirm",
                                        ui.text("确认另存", "Confirmar"),
                                        Action::SaveAiProfile,
                                        cx,
                                    )
                                    .primary()
                                    .small()
                                    .disabled(locked),
                                )
                                .child(
                                    self.button(
                                        "save-ai-profile-cancel",
                                        ui.text("取消", "Cancelar"),
                                        Action::ToggleSaveAiProfile(false),
                                        cx,
                                    )
                                    .outline()
                                    .small(),
                                ),
                        ),
                );
            }
            if !self.chatgpt.status.is_empty() {
                panel = panel.child(div().text_sm().child(self.chatgpt.status.clone()));
            }
        }
        panel.into_any_element()
    }
}
