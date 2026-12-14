use std::collections::BTreeMap;
use std::ops::Index;

use clarora_gpui::ui_language::UiLang;
use gpui::{AppContext as _, Context, Entity, Window};
use gpui_component::input::InputState;

/// Compile-time typed keys for all `InputState` instances owned by `AppView`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum InputKey {
    Search,
    LibrarySearch,
    LibraryGroups,
    LibraryName,
    AudioNote,
    AudioAnnotation,
    VideoAnnotation,
    VideoAnnotationQuote,
    CardNote,
    CardAnnotationQuote,
    CardAnnotationNote,
    LibraryAudioName,
    Group,
    VideoGroupName,
    Front,
    Back,
    Question,
    SentenceQuery,
    Reference,
    SpeakingGroup,
    SpeakingGroupTag,
    SpeakingTitle,
    SpeakingAnswerDraft,
    SpeakingTargetWords,
    FocusNote,
    TtsText,
    TtsName,
    BaseUrl,
    Model,
    VisionModel,
    ChatKey,
    AiProvider,
    AiReasoningEffort,
    AiProfileName,
    StorageProfileName,
    LocalModel,
    Engine,
    Provider,
    Endpoint,
    Region,
    Bucket,
    AccessKey,
    SecretKey,
    SessionToken,
    Prefix,
    PathStyle,
    DailyLimit,
    DocumentUrl,
    PlanGoal,
    PlanDays,
    PlanHours,
}

impl InputKey {
    const ALL: [Self; 51] = [
        Self::Search,
        Self::LibrarySearch,
        Self::LibraryGroups,
        Self::LibraryName,
        Self::AudioNote,
        Self::AudioAnnotation,
        Self::VideoAnnotation,
        Self::VideoAnnotationQuote,
        Self::CardNote,
        Self::CardAnnotationQuote,
        Self::CardAnnotationNote,
        Self::LibraryAudioName,
        Self::Group,
        Self::VideoGroupName,
        Self::Front,
        Self::Back,
        Self::Question,
        Self::SentenceQuery,
        Self::Reference,
        Self::SpeakingGroup,
        Self::SpeakingGroupTag,
        Self::SpeakingTitle,
        Self::SpeakingAnswerDraft,
        Self::SpeakingTargetWords,
        Self::FocusNote,
        Self::TtsText,
        Self::TtsName,
        Self::BaseUrl,
        Self::Model,
        Self::VisionModel,
        Self::ChatKey,
        Self::AiProvider,
        Self::AiReasoningEffort,
        Self::AiProfileName,
        Self::StorageProfileName,
        Self::LocalModel,
        Self::Engine,
        Self::Provider,
        Self::Endpoint,
        Self::Region,
        Self::Bucket,
        Self::AccessKey,
        Self::SecretKey,
        Self::SessionToken,
        Self::Prefix,
        Self::PathStyle,
        Self::DailyLimit,
        Self::DocumentUrl,
        Self::PlanGoal,
        Self::PlanDays,
        Self::PlanHours,
    ];

    /// Exhaustive spec mapping: adding a new `InputKey` variant fails to compile
    /// until its placeholder and flags are defined here.
    fn spec(self, ui: UiLang) -> (&'static str, bool, bool) {
        match self {
            Self::Search => (ui.text("搜索内容", "Buscar contenido"), false, false),
            Self::LibrarySearch => (
                ui.text("搜索当前组的音频", "Buscar audio en el grupo"),
                false,
                false,
            ),
            Self::LibraryGroups => (ui.text("搜索练习组", "Buscar grupos"), false, false),
            Self::LibraryName => (ui.text("输入名称", "Introduce un nombre"), false, false),
            Self::AudioNote => (
                ui.text(
                    "这条音频的笔记、目标、生词…",
                    "Notas, objetivos o vocabulario…",
                ),
                true,
                false,
            ),
            Self::AudioAnnotation => (
                ui.text(
                    "写下批注，Enter 保存",
                    "Escribe una nota. Intro para guardar",
                ),
                false,
                false,
            ),
            Self::VideoAnnotation => (
                ui.text(
                    "写下这句字幕的批注，Enter 保存",
                    "Escribe una nota para esta frase. Intro para guardar",
                ),
                false,
                false,
            ),
            Self::VideoAnnotationQuote => (
                ui.text(
                    "目标短语或单词（如 flooring、returning an item）",
                    "Frase o palabra objetivo (p. ej., flooring)",
                ),
                false,
                false,
            ),
            Self::CardNote => (
                ui.text(
                    "记下助记法、用法、例句或易错点…",
                    "Anota reglas, ejemplos o errores comunes…",
                ),
                true,
                false,
            ),
            Self::CardAnnotationQuote => (
                ui.text(
                    "输入或粘贴原文中的单词/短语（如 take for granted）",
                    "Escribe o pega una palabra o frase del texto original…",
                ),
                false,
                false,
            ),
            Self::CardAnnotationNote => (
                ui.text(
                    "这条短语的批注或记忆提示…",
                    "Nota o pista para esta expresión…",
                ),
                true,
                false,
            ),
            Self::LibraryAudioName => (ui.text("音频名称", "Nombre del audio"), false, false),
            Self::Group => (ui.text("练习组名称", "Nombre del grupo"), false, false),
            Self::VideoGroupName => (
                ui.text("视频分组名称", "Nombre del grupo de vídeos"),
                false,
                false,
            ),
            Self::Front => (
                ui.text("原文 / 单词", "Texto original o palabra"),
                true,
                false,
            ),
            Self::Back => (
                ui.text("翻译 / 释义", "Traducción o definición"),
                true,
                false,
            ),
            Self::Question => (
                ui.text(
                    "输入问题或粘贴内容，Enter 换行…",
                    "Escribe una pregunta o pega texto. Intro para otra línea…",
                ),
                true,
                false,
            ),
            Self::SentenceQuery => (
                ui.text(
                    "例如 When、when is、Why did",
                    "Por ejemplo, When, when is, Why did",
                ),
                false,
                false,
            ),
            Self::Reference => (
                ui.text(
                    "输入或粘贴题目文字",
                    "Escribe o pega el texto del ejercicio",
                ),
                true,
                false,
            ),
            Self::SpeakingGroup => (ui.text("分组名称", "Nombre del grupo"), false, false),
            Self::SpeakingGroupTag => (
                ui.text("例如：托福、校园", "Por ejemplo, TOEFL o campus"),
                false,
                false,
            ),
            Self::SpeakingTitle => (
                ui.text("可选，方便查找题目", "Opcional, para localizar el tema"),
                false,
                false,
            ),
            Self::SpeakingAnswerDraft => (
                ui.text(
                    "写下或粘贴你的口语作答草稿",
                    "Escribe o pega el borrador de tu respuesta oral",
                ),
                true,
                false,
            ),
            Self::SpeakingTargetWords => (ui.text("不设目标", "Sin objetivo"), false, false),
            Self::FocusNote => (
                ui.text(
                    "记下此刻的想法、疑问或待办…",
                    "Anota ideas, preguntas o tareas…",
                ),
                true,
                false,
            ),
            Self::TtsText => (
                ui.text(
                    "输入要合成的中文或英文（最多 10,000 字）",
                    "Introduce el texto en chino o inglés (hasta 10.000 caracteres)",
                ),
                true,
                false,
            ),
            Self::TtsName => (
                ui.text("生成音频的名称", "Nombre del audio generado"),
                false,
                false,
            ),
            Self::BaseUrl => ("https://api.example.com/v1", false, false),
            Self::Model => (
                ui.text(
                    "聊天／转写共用模型 ID",
                    "ID compartido para chat y transcripción",
                ),
                false,
                false,
            ),
            Self::VisionModel => (ui.text("视觉模型", "Modelo visual"), false, false),
            Self::ChatKey => (ui.text("共用 API Key", "Clave API compartida"), false, true),
            Self::AiProvider => ("custom / opencode_go", false, false),
            Self::AiReasoningEffort => ("default / low / high", false, false),
            Self::AiProfileName => (
                ui.text(
                    "例如：DeepSeek、公司代理",
                    "Por ejemplo, DeepSeek o proxy de empresa",
                ),
                false,
                false,
            ),
            Self::StorageProfileName => (
                ui.text(
                    "例如：主存储、备用桶",
                    "Por ejemplo, almacén principal o bucket de respaldo",
                ),
                false,
                false,
            ),
            Self::LocalModel => ("base.en", false, false),
            Self::Engine => ("local / compatible", false, false),
            Self::Provider => ("s3 / oss", false, false),
            Self::Endpoint => ("https://s3.example.com", false, false),
            Self::Region => ("Region", false, false),
            Self::Bucket => ("Bucket", false, false),
            Self::AccessKey => ("Access Key ID", false, false),
            Self::SecretKey => ("Secret Access Key", false, true),
            Self::SessionToken => (
                ui.text("Session Token（可选）", "Token de sesión (opcional)"),
                false,
                true,
            ),
            Self::Prefix => ("clarora", false, false),
            Self::PathStyle => ("true / false", false, false),
            Self::DailyLimit => (
                ui.text(
                    "每日新卡上限，例如 20",
                    "Límite de tarjetas nuevas por día (p. ej., 20)",
                ),
                false,
                false,
            ),
            Self::DocumentUrl => (
                ui.text(
                    "X / Twitter 链接，例如 https://x.com/user/status/…",
                    "Enlace de X / Twitter, p. ej. https://x.com/user/status/…",
                ),
                false,
                false,
            ),
            Self::PlanGoal => (
                ui.text(
                    "目标说明，例如：托福首考冲 105+，优先精听与开口复述",
                    "Describe tu meta, p. ej., mejorar comprensión auditiva diaria",
                ),
                false,
                false,
            ),
            Self::PlanDays => (ui.text("天数（5–30）", "Días (5–30)"), false, false),
            Self::PlanHours => (
                ui.text(
                    "每日小时数（0.25–6，如 1.5）",
                    "Horas diarias (0,25–6; p. ej., 1,5)",
                ),
                false,
                false,
            ),
        }
    }
}

pub(crate) struct AppInputs(BTreeMap<InputKey, Entity<InputState>>);

impl AppInputs {
    pub(crate) fn new<V: 'static>(
        ui_lang: UiLang,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let mut map = BTreeMap::new();
        for key in InputKey::ALL {
            let (placeholder, multi, masked) = key.spec(ui_lang);
            map.insert(
                key,
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx).placeholder(placeholder);
                    if key == InputKey::Question {
                        input = input.auto_grow(4, 10).soft_wrap(true);
                    } else if key == InputKey::Reference {
                        input = input.multi_line(true).rows(3).soft_wrap(true);
                    } else if key == InputKey::AudioNote {
                        input = input.multi_line(true).rows(5);
                    } else if key == InputKey::CardNote {
                        input = input.multi_line(true).rows(4).soft_wrap(true);
                    } else if multi {
                        input = input.multi_line(true).rows(3);
                    }
                    if key == InputKey::SpeakingTargetWords {
                        input = input.validate(|value, _| {
                            value.is_empty()
                                || (value.bytes().all(|byte| byte.is_ascii_digit())
                                    && value.parse::<usize>().is_ok_and(|count| {
                                        (1..=clarora_gpui::speaking::MAX_TARGET_WORDS)
                                            .contains(&count)
                                    }))
                        });
                    }
                    if masked {
                        input = input.masked(true);
                    }
                    input
                }),
            );
        }
        debug_assert_eq!(map.len(), InputKey::ALL.len());
        Self(map)
    }

    pub(crate) fn update_placeholders<V: 'static>(
        &self,
        ui_lang: UiLang,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        for key in InputKey::ALL {
            let (placeholder, _, _) = key.spec(ui_lang);
            self[key].update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }
    }
}

impl Index<InputKey> for AppInputs {
    type Output = Entity<InputState>;

    fn index(&self, key: InputKey) -> &Self::Output {
        &self.0[&key]
    }
}
