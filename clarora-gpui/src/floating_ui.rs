//! A separate nonactivating floating window observing focus and task state.
use super::*;

const COMPACT_WIDTH: f32 = 320.;
const COMPACT_HEIGHT: f32 = 60.;
const DETAILS_HEIGHT: f32 = 196.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FloatingPanel {
    Compact,
    Details,
}

struct FloatingWindow {
    owner: WeakEntity<AppView>,
    main: AnyWindowHandle,
    snapshot: FloatingSnapshot,
    panel: FloatingPanel,
    focus: FocusHandle,
    _changes: Subscription,
}
impl FloatingWindow {
    fn new(
        owner: Entity<AppView>,
        main: AnyWindowHandle,
        snapshot: FloatingSnapshot,
        cx: &mut Context<Self>,
    ) -> Self {
        let changes = cx.observe(&owner, |this, owner, cx| {
            this.snapshot = FloatingSnapshot::from_app(owner.read(cx));
            cx.notify();
        });
        Self {
            owner: owner.downgrade(),
            main,
            snapshot,
            panel: FloatingPanel::Compact,
            focus: cx.focus_handle(),
            _changes: changes,
        }
    }
    fn toggle_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = if self.panel == FloatingPanel::Details {
            FloatingPanel::Compact
        } else {
            FloatingPanel::Details
        };
        self.set_panel(panel, window, cx);
    }
    fn set_panel(&mut self, panel: FloatingPanel, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = panel;
        let height = match panel {
            FloatingPanel::Compact => COMPACT_HEIGHT,
            FloatingPanel::Details => DETAILS_HEIGHT,
        };
        window.resize(size(px(COMPACT_WIDTH), px(height)));
        cx.notify();
    }
    fn hide(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(owner) = self.owner.upgrade() {
            owner.update(cx, |app, cx| {
                app.floating_window_generation = app.floating_window_generation.wrapping_add(1);
                app.floating_window_opening = false;
                app.floating_window = None;
                let _ = app.lib.set_setting("floating_window_open", "false");
                cx.notify();
            });
        }
        window.remove_window();
    }
    fn show_main(&self, cx: &mut Context<Self>) {
        let main = self.main;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            });
        });
    }
    fn dispatch(&self, action: Action, activate: bool, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let main = self.main;
        // Return the floating view's lease before the owner's notification updates it.
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                if activate {
                    window.activate_window();
                    cx.activate(true);
                }
                let _ = owner.update(cx, |app, cx| app.handle(action, window, cx));
            });
        });
    }
}

#[derive(Clone)]
struct FloatingSnapshot {
    clock: Option<String>,
    focus_status: String,
    focus_label: String,
    focus_action: Action,
    goal_minutes: u64,
    caption: String,
    task_title: String,
    detail: String,
    failed: bool,
    busy: bool,
    cancelling: bool,
}
impl FloatingSnapshot {
    fn from_app(app: &AppView) -> Self {
        let busy = app.tasks.foreground.is_running();
        let cancelling = app
            .tasks
            .foreground
            .cancel_token()
            .is_some_and(|t| t.load(Ordering::SeqCst));
        let notice = app.tasks.notice.as_ref();
        let failed = !busy && notice.is_some_and(|n| n.state == TaskState::Failed);
        let clock = (app.timer.active_round() || !app.timer.focus())
            .then(|| clock(app.timer_seconds as f64));
        let focus_status = if app.focus_mode.active() {
            "电脑专注中"
        } else if app.timer.awaiting_focus() {
            "等待下一轮专注"
        } else if app.timer.is_running() && app.timer.focus() {
            "专注中"
        } else if app.timer.is_running() {
            "休息中"
        } else if app.timer.paused() && app.timer.focus() {
            "专注已暂停"
        } else if app.timer.paused() {
            "休息已暂停"
        } else {
            "等待开始专注"
        }
        .to_string();
        let caption = if cancelling {
            "正在取消任务"
        } else if busy {
            "任务进行中"
        } else if failed {
            "任务失败"
        } else if notice.is_some_and(|n| n.state == TaskState::Succeeded) {
            "任务完成"
        } else if notice.is_some_and(|n| n.state == TaskState::Cancelled) {
            "任务已取消"
        } else if app.focus_mode.active() {
            "电脑专注"
        } else {
            "专注计时"
        }
        .to_string();
        let (task_title, detail) = if busy {
            let title = notice.map(|n| n.title.clone()).unwrap_or("当前任务".into());
            let detail = if cancelling {
                "正在取消…".into()
            } else if !app.tasks.progress_label.trim().is_empty() {
                app.tasks.progress_label.clone()
            } else if let Some(notice) = notice {
                notice.detail.clone()
            } else {
                "任务正在后台执行。".into()
            };
            (title, detail)
        } else if let Some(notice) = notice {
            (notice.title.clone(), notice.detail.clone())
        } else if app.focus_mode.active() {
            (
                "电脑专注".into(),
                "专注模式进行中，主窗口会保持限制。".into(),
            )
        } else {
            (
                "专注与任务".into(),
                "在主窗口开始专注后，这里会同步计时；最近一次任务结果也会显示在这里。".into(),
            )
        };
        Self {
            clock,
            focus_status,
            focus_label: app.focus_control_label().to_string(),
            focus_action: app.focus_control_primary_action(),
            goal_minutes: app.timer.goal_seconds() / 60,
            caption,
            task_title,
            detail,
            failed,
            busy,
            cancelling,
        }
    }
}

impl Render for FloatingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // This window has no inputs/dialogs: render directly on a transparent surface,
        // instead of Root's full rectangular background. Never read the owner here.
        window.set_rem_size(cx.theme().font_size);
        let FloatingSnapshot {
            clock,
            focus_status,
            focus_label,
            focus_action,
            goal_minutes,
            caption,
            task_title,
            detail,
            failed,
            busy,
            cancelling,
        } = self.snapshot.clone();
        let status = clock
            .as_ref()
            .map(|clock| format!("{clock} · {focus_status}"))
            .unwrap_or(focus_status);
        let tooltip_detail = detail.clone();
        let bar = div()
            .h(px(50.))
            .flex_shrink_0()
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("floating-drag")
                    .size(px(26.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(cx.theme().accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::OpenHand)
                    .window_control_area(WindowControlArea::Drag)
                    .tooltip(|window, cx| Tooltip::new("拖动悬浮窗").build(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, window, _| native::drag(window))
                    .child(design::icon("meditation", cx.theme().primary).size(px(17.))),
            )
            .child(
                div()
                    .id("floating-focus-status")
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .flex()
                    .flex_col()
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        Tooltip::new(tooltip_detail.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(if failed {
                                cx.theme().danger
                            } else {
                                cx.theme().muted_foreground
                            })
                            .truncate()
                            .child(caption),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(status.clone()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_details(window, cx))),
            )
            .child(
                Button::new("floating-focus")
                    .label(focus_label)
                    .primary()
                    .small()
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .tooltip("操作专注计时")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(focus_action.clone(), false, cx)
                    })),
            )
            .child(
                Button::new("floating-more")
                    .icon(if self.panel == FloatingPanel::Details {
                        IconName::ChevronUp
                    } else {
                        IconName::Ellipsis
                    })
                    .label(if self.panel == FloatingPanel::Details {
                        "收起"
                    } else {
                        "详情"
                    })
                    .ghost()
                    .small()
                    .h(px(28.))
                    .px_2()
                    .tooltip(if self.panel == FloatingPanel::Details {
                        "收起详情"
                    } else {
                        "详情与更多操作"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_details(window, cx))),
            );
        let details = (self.panel == FloatingPanel::Details).then(|| {
            div()
                .border_t_1()
                .border_color(cx.theme().border)
                .px_2()
                .pt_2()
                .pb_2()
                .min_h_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(design::icon("meditation", cx.theme().primary).size(px(14.)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("专注"),
                                )
                                .child(
                                    div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                                        format!("{} · 最低目标 {} 分钟", status, goal_minutes),
                                    ),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(task_title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .line_clamp(2)
                                        .text_color(if failed {
                                            cx.theme().danger
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(detail.clone()),
                                ),
                        )
                        .when(busy, |row| {
                            row.child(
                                Button::new("floating-cancel-task")
                                    .label(if cancelling {
                                        "取消中"
                                    } else {
                                        "取消任务"
                                    })
                                    .small()
                                    .outline()
                                    .h(px(28.))
                                    .disabled(cancelling)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(Action::Cancel, false, cx)
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            Button::new("floating-open-main")
                                .icon(IconName::ExternalLink)
                                .label("主窗口")
                                .outline()
                                .small()
                                .h(px(28.))
                                .px_3()
                                .on_click(cx.listener(|this, _, _, cx| this.show_main(cx))),
                        )
                        .child(
                            Button::new("floating-close")
                                .icon(IconName::EyeOff)
                                .label("隐藏")
                                .outline()
                                .small()
                                .h(px(28.))
                                .px_3()
                                .on_click(cx.listener(|this, _, window, cx| this.hide(window, cx))),
                        ),
                )
        });
        div()
            .id("floating-window")
            .track_focus(&self.focus)
            .key_context("Clarora")
            .size_full()
            .p(px(4.))
            .font_family(cx.theme().font_family.clone())
            .text_color(cx.theme().foreground)
            .on_action(
                cx.listener(|this, _: &ToggleFloatingWindow, window, cx| this.hide(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                let main = this.main;
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        window.dispatch_action(Box::new(Quit), cx)
                    });
                });
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if this.panel != FloatingPanel::Compact {
                        this.set_panel(FloatingPanel::Compact, window, cx);
                    } else {
                        this.hide(window, cx);
                    }
                    cx.stop_propagation();
                } else if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(if self.panel == FloatingPanel::Compact {
                        26.
                    } else {
                        16.
                    }))
                    .border_1()
                    .border_color(cx.theme().primary.opacity(0.22))
                    .bg(cx.theme().background)
                    .shadow_sm()
                    .child(bar)
                    .children(details),
            )
    }
}

impl AppView {
    pub(super) fn close_floating_window(&mut self, persist: bool, cx: &mut Context<Self>) -> bool {
        self.floating_window_generation = self.floating_window_generation.wrapping_add(1);
        let was_opening = std::mem::take(&mut self.floating_window_opening);
        let closed = self.floating_window.take().is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.remove_window())
                .is_ok()
        });
        if persist && (was_opening || closed) {
            let _ = self.lib.set_setting("floating_window_open", "false");
        }
        was_opening || closed
    }

    pub(super) fn toggle_floating_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_floating_window(true, cx) {
            cx.notify();
            return;
        }
        if self.focus_mode.active() {
            return;
        }
        let generation = self.floating_window_generation;
        self.floating_window_opening = true;
        let owner = cx.entity();
        let snapshot = FloatingSnapshot::from_app(self);
        let main = window.window_handle();
        let display = window.display(cx);
        let screen = display
            .as_ref()
            .map(|d| d.bounds())
            .unwrap_or_else(|| window.bounds());
        let bounds = Bounds::new(
            point(
                screen.right() - px(COMPACT_WIDTH + 24.),
                screen.top() + px(80.),
            ),
            size(px(COMPACT_WIDTH), px(COMPACT_HEIGHT)),
        );
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::PopUp,
                focus: false,
                is_movable: true,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                display_id: display.map(|d| d.id()),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Clarora · 专注悬浮窗");
                native::configure(window);
                let view = cx.new(|cx| FloatingWindow::new(owner, main, snapshot, cx));
                let focus = view.read(cx).focus.clone();
                focus.focus(window, cx);
                view
            },
        );
        cx.spawn(async move |this, cx| match task.await {
            Ok(handle) => {
                let _ = this.update(cx, |this, cx| {
                    let alive = cx
                        .windows()
                        .iter()
                        .any(|w| w.window_id() == handle.window_id());
                    if alive
                        && this.floating_window_opening
                        && this.floating_window_generation == generation
                        && !this.focus_mode.active()
                    {
                        this.floating_window_opening = false;
                        this.floating_window = Some(handle.into());
                        let _ = this.lib.set_setting("floating_window_open", "true");
                        cx.notify();
                    } else {
                        if this.floating_window_generation == generation {
                            this.floating_window_opening = false;
                        }
                        if alive {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                });
            }
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    if this.floating_window_generation == generation {
                        this.floating_window_opening = false;
                        this.report_status(
                            FeedbackKind::Error,
                            format!("打开悬浮窗失败：{error:#}"),
                        );
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

mod native {
    use gpui::Window;
    #[cfg(windows)]
    pub fn configure(window: &Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            // GPUI popup styling alone is not topmost on Windows.
            unsafe {
                SetWindowPos(
                    handle.hwnd.get() as _,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    #[cfg(target_os = "macos")]
    pub fn configure(window: &Window) {
        use objc2::{msg_send, runtime::AnyObject};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            unsafe {
                let view = handle.ns_view.as_ptr() as *mut AnyObject;
                let panel: *mut AnyObject = msg_send![view, window];
                let _: () = msg_send![panel, setHidesOnDeactivate: false];
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn configure(_: &Window) {}
    #[cfg(target_os = "macos")]
    pub fn drag(window: &Window) {
        use objc2::{
            msg_send,
            runtime::{AnyClass, AnyObject},
        };
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            // GPUI 0.2.2's start_window_move is a no-op on macOS.
            unsafe {
                let view = handle.ns_view.as_ptr() as *mut AnyObject;
                let panel: *mut AnyObject = msg_send![view, window];
                if let Some(class) = AnyClass::get(c"NSApplication") {
                    let app: *mut AnyObject = msg_send![class, sharedApplication];
                    let event: *mut AnyObject = msg_send![app, currentEvent];
                    if !panel.is_null() && !event.is_null() {
                        let _: () = msg_send![panel, performWindowDragWithEvent: event];
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    pub fn drag(_: &Window) {}
}
