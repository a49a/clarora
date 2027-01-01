//! Keyboard shortcut reference, discoverable from the app menu and F1.
use super::*;

impl AppView {
    pub(super) fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.telemetry_track(
            clarora_gpui::telemetry::Name::ModalOrPanel,
            serde_json::json!({"panel": "shortcuts", "open": true}),
        );
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            let owner = owner.clone();
            let modifier = if cfg!(target_os = "macos") {
                "Cmd / Ctrl"
            } else {
                "Ctrl"
            };
            let mut rows = vec![
                ("学习助手", format!("{modifier} + J")),
                ("展开或收起导航", format!("{modifier} + B")),
                (
                    "返回上一页",
                    if cfg!(target_os = "macos") {
                        "⌘ + [".into()
                    } else {
                        "Alt + ←".into()
                    },
                ),
                ("选区问 AI", format!("{modifier} + Shift + U")),
                ("发送问题", format!("{modifier} + Enter")),
                ("导入 / 悬浮窗", format!("{modifier} + Shift + I")),
                ("生成视频字幕", format!("{modifier} + Shift + T")),
                ("视频全屏 / 退出", "F11".into()),
                ("视频快退 / 快进 2 秒", "← / →".into()),
                ("视频上一句 / 下一句", "Shift + ← / →".into()),
                ("音频上一条 / 下一条", format!("{modifier} + ← / →")),
                ("分段精听：上一段 / 下一段", "← / →".into()),
                ("播放 / 暂停 / 播完重播（纯文字闪卡为翻面）", "Space".into()),
                ("闪卡翻面 / 显示答案（盲听时先显示文字）", "Enter".into()),
                ("闪卡收起答案", "Esc".into()),
                ("闪卡上一张 / 下一张", "Shift + ← / →".into()),
                ("闪卡媒体快退 / 快进", "← / →".into()),
                ("闪卡重播本卡音频", "R".into()),
                ("闪卡评分：忘了 / 模糊 / 认识", "1 / 2 / 3".into()),
                ("闪卡短时撤销上一评分", format!("{modifier} + Z")),
                (
                    "闪卡范围：全部 / 单词 / 句子 / 音频 / 视频 / AI",
                    "Alt + 1…6".into(),
                ),
            ];
            if cfg!(target_os = "macos") {
                rows.push(("退出电脑专注", "Ctrl + Shift + Esc".into()));
            }
            rows.push(("打开本页", "F1".into()));
            let mut list = div().flex().flex_col().gap_2().text_sm();
            for (action, keys) in rows {
                list = list.child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_4()
                        .child(action)
                        .child(div().text_color(cx.theme().muted_foreground).child(keys)),
                );
            }
            dialog
                .title("键盘快捷键")
                .confirm()
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |this, _| {
                        this.telemetry_track(
                            clarora_gpui::telemetry::Name::ModalOrPanel,
                            serde_json::json!({"panel": "shortcuts", "open": false}),
                        );
                    });
                })
                .w((window.viewport_size().width - px(32.)).min(px(520.)))
                .button_props(DialogButtonProps::default().ok_text("知道了"))
                .child(list)
        });
    }
}
