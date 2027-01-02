use std::collections::BTreeMap;
use std::ops::Index;

use crate::gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use clarora_gpui::ui_language::UiLang;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, SharedString,
    Subscription, Window,
};

/// Compile-time typed keys for all `InputState` instances owned by `AppView`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum InputKey {
    Search,
    LibrarySearch,
    AudioDiscoverSearch,
    VideoDiscoverSearch,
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
    VideoDirectorySearch,
    VideoGroupName,
    Front,
    Back,
    ClipFront,
    ClipBack,
    Question,
    SentenceQuery,
    Reference,
    SpeakingGroup,
    SpeakingGroupTag,
    SpeakingTitle,
    SpeakingAudioSearch,
    SpeakingAnswerDraft,
    SpeakingTargetWords,
    FocusNote,
    FocusNoteEdit,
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
    SkillSearch,
    SkillTitle,
    SkillBody,
    SkillExamples,
    SkillPatterns,
    SkillAntiExamples,
    SkillPromptConstraints,
    SkillHeuristicPrompt,
    SkillRewriteFeedback,
    TemplateName,
    TemplateBody,
}

impl InputKey {
    const ALL: [Self; 69] = [
        Self::Search,
        Self::LibrarySearch,
        Self::AudioDiscoverSearch,
        Self::VideoDiscoverSearch,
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
        Self::VideoDirectorySearch,
        Self::VideoGroupName,
        Self::Front,
        Self::Back,
        Self::ClipFront,
        Self::ClipBack,
        Self::Question,
        Self::SentenceQuery,
        Self::Reference,
        Self::SpeakingGroup,
        Self::SpeakingGroupTag,
        Self::SpeakingTitle,
        Self::SpeakingAudioSearch,
        Self::SpeakingAnswerDraft,
        Self::SpeakingTargetWords,
        Self::FocusNote,
        Self::FocusNoteEdit,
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
        Self::SkillSearch,
        Self::SkillTitle,
        Self::SkillBody,
        Self::SkillExamples,
        Self::SkillPatterns,
        Self::SkillAntiExamples,
        Self::SkillPromptConstraints,
        Self::SkillHeuristicPrompt,
        Self::SkillRewriteFeedback,
        Self::TemplateName,
        Self::TemplateBody,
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
            Self::AudioDiscoverSearch => (
                ui.text(
                    "搜索播客或粘贴 RSS 链接",
                    "Busca podcasts en inglés o pega un enlace RSS…",
                ),
                false,
                false,
            ),
            Self::VideoDiscoverSearch => (
                ui.text(
                    "搜索视频关键词",
                    "Buscar vídeos",
                ),
                false,
                false,
            ),
            Self::LibraryGroups => (ui.text("搜索练习组", "Buscar grupos"), false, false),
            Self::LibraryName => (ui.text("输入名称", "Introduce un nombre"), false, false),
            Self::AudioNote => (
                ui.text(
                    "记录题目、选项、答案、生词与文稿要点（支持 Markdown）…",
                    "Escribe preguntas, respuestas, vocabulario y notas (admite Markdown)…",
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
            Self::VideoDirectorySearch => (ui.text("搜索视频", "Buscar vídeo"), false, false),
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
            Self::ClipFront => (
                ui.text("片段原文", "Texto del fragmento"),
                true,
                false,
            ),
            Self::ClipBack => (
                ui.text("片段翻译", "Traducción del fragmento"),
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
            Self::SpeakingAudioSearch => (
                ui.text("搜索音频名称…", "Buscar audio por nombre…"),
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
            Self::FocusNoteEdit => (
                ui.text(
                    "修改这条想法的内容…",
                    "Edita el contenido de esta idea…",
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
                    "网页文章或 X / Twitter 链接，例如 https://example.com/article 或 https://x.com/user/status/…",
                    "Artículo web o enlace de X / Twitter, p. ej. https://example.com/article o https://x.com/user/status/…",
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
            Self::SkillSearch => (
                ui.text(
                    "搜索 Skill、批注或笔记",
                    "Buscar Skills, anotaciones o notas",
                ),
                false,
                false,
            ),
            Self::SkillTitle => (
                ui.text(
                    "Skill 标题，例如：look forward to + 名词 / -ing",
                    "Título de la Skill, p. ej.: look forward to + sustantivo / -ing",
                ),
                false,
                false,
            ),
            Self::SkillBody => (
                ui.text(
                    "用法（1 句精简说明含义、结构或搭配）",
                    "Uso (una frase breve: significado, estructura o combinación)",
                ),
                true,
                false,
            ),
            Self::SkillExamples => (
                ui.text(
                    "例句（0–5 条，每条简短，每行一条）",
                    "Ejemplos (0–5, breves, uno por línea)",
                ),
                true,
                false,
            ),
            Self::SkillAntiExamples => (ui.text("反例（排除易混句型）", "Contraejemplos (estructuras confundibles)"), true, false),
            Self::SkillPatterns => (
                ui.text(
                    "匹配写法，每行一条（仅这些参与标记）",
                    "Formas de coincidencia, una por línea (solo estas se marcan)",
                ),
                true,
                false,
            ),
            Self::SkillPromptConstraints => (
                ui.text(
                    "Skill 生成提示词约束（最多 2000 字符）",
                    "Restricciones para generar Skills (máx. 2000 caracteres)",
                ),
                true,
                false,
            ),
            Self::SkillHeuristicPrompt => (
                ui.text(
                    "本地规则编译 Prompt（QuickJS），保存后下次编译立即生效",
                    "Prompt de compilación de reglas locales (QuickJS); se aplica al recompilar",
                ),
                true,
                false,
            ),
            Self::SkillRewriteFeedback => (
                ui.text(
                    "输入修改意见，如“例句带中文”“补上动词变形”…",
                    "Escribe una sugerencia, p. ej. «ejemplos con chino»…",
                ),
                false,
                false,
            ),
            Self::TemplateName => (
                ui.text(
                    "例如：词根 + 例句",
                    "Por ejemplo: raíces y ejemplos",
                ),
                false,
                false,
            ),
            Self::TemplateBody => (
                ui.text(
                    "输入提问内容，可用 {selection} 代表选中词句",
                    "Escribe la pregunta; puedes usar {selection} para el texto elegido",
                ),
                true,
                false,
            ),
        }
    }
}

pub(crate) struct AppInputs {
    singles: BTreeMap<InputKey, Entity<InputState>>,
    multis: BTreeMap<InputKey, Entity<TextareaState>>,
}

impl AppInputs {
    pub(crate) fn new<V: 'static>(
        ui_lang: UiLang,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let mut singles = BTreeMap::new();
        let mut multis = BTreeMap::new();
        for key in InputKey::ALL {
            let (placeholder, multi, masked) = key.spec(ui_lang);
            if multi {
                multis.insert(
                    key,
                    cx.new(|cx| {
                        let input = TextareaState::new(window, cx).placeholder(placeholder);
                        if key == InputKey::Question {
                            input.auto_grow(1, 6).soft_wrap(true)
                        } else if key == InputKey::Reference {
                            input.rows(3).soft_wrap(true)
                        } else if key == InputKey::AudioNote {
                            input.auto_grow(18, 48).soft_wrap(true)
                        } else if key == InputKey::SkillPromptConstraints {
                            input.auto_grow(12, 26).soft_wrap(true)
                        } else if key == InputKey::SkillHeuristicPrompt {
                            input.auto_grow(8, 18).soft_wrap(true)
                        } else if matches!(key, InputKey::CardNote | InputKey::TemplateBody) {
                            input.rows(4).soft_wrap(true)
                        } else {
                            input.rows(3)
                        }
                    }),
                );
            } else {
                singles.insert(
                    key,
                    cx.new(|cx| {
                        let mut input = InputState::new(window, cx).placeholder(placeholder);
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
        }
        debug_assert_eq!(singles.len() + multis.len(), InputKey::ALL.len());
        Self { singles, multis }
    }

    pub(crate) fn textarea(&self, key: InputKey) -> &Entity<TextareaState> {
        &self.multis[&key]
    }

    pub(crate) fn value(&self, key: InputKey, cx: &App) -> String {
        if let Some(input) = self.multis.get(&key) {
            input.read(cx).value().to_string()
        } else {
            self.singles[&key].read(cx).value().to_string()
        }
    }

    pub(crate) fn set(
        &self,
        key: InputKey,
        value: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(input) = self.multis.get(&key) {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        } else {
            self.singles[&key].update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    pub(crate) fn focus(&self, key: InputKey, window: &mut Window, cx: &mut App) {
        if let Some(input) = self.multis.get(&key) {
            input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.singles[&key].update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(crate) fn render(&self, key: InputKey) -> AnyElement {
        if let Some(input) = self.multis.get(&key) {
            Textarea::new(input).into_any_element()
        } else {
            Input::new(&self.singles[&key]).into_any_element()
        }
    }

    pub(crate) fn subscribe<V: 'static>(
        &self,
        key: InputKey,
        cx: &mut Context<V>,
        f: impl Fn(&mut V, &InputEvent, &mut Context<V>) + 'static,
    ) -> Subscription {
        if let Some(input) = self.multis.get(&key) {
            cx.subscribe(input, move |this, _, event, cx| f(this, event, cx))
        } else {
            cx.subscribe(&self.singles[&key], move |this, _, event, cx| {
                f(this, event, cx)
            })
        }
    }

    pub(crate) fn update_placeholders<V: 'static>(
        &self,
        ui_lang: UiLang,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        for key in InputKey::ALL {
            let (placeholder, _, _) = key.spec(ui_lang);
            if let Some(input) = self.multis.get(&key) {
                input.update(cx, |input, cx| {
                    input.set_placeholder(placeholder, window, cx)
                });
            } else {
                self.singles[&key].update(cx, |input, cx| {
                    input.set_placeholder(placeholder, window, cx)
                });
            }
        }
    }
}

impl Index<InputKey> for AppInputs {
    type Output = Entity<InputState>;

    fn index(&self, key: InputKey) -> &Self::Output {
        &self.singles[&key]
    }
}
