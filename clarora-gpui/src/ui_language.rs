//! Phase 2 UI language. Translation target language is intentionally separate:
//! a user may keep English materials while reading the interface in Spanish.
use crate::data::Library;

pub const SETTING: &str = "ui_language";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiLang {
    Zh,
    Es,
}

impl UiLang {
    pub fn from_library(lib: &Library) -> Self {
        match lib
            .setting(SETTING)
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Ok("es" | "es-es") => Self::Es,
            _ => Self::Zh,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::Es => "es",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Zh => "中文 (简体)",
            Self::Es => "Español",
        }
    }

    pub fn text(self, zh: &'static str, es: &'static str) -> &'static str {
        match self {
            Self::Zh => zh,
            Self::Es => es,
        }
    }

    pub fn translation_name(self, lang: crate::language::TargetLang) -> &'static str {
        match lang {
            crate::language::TargetLang::Zh => self.text("中文", "chino"),
            crate::language::TargetLang::Es => self.text("西班牙语", "español"),
        }
    }

    pub fn retranslate(self, lang: crate::language::TargetLang) -> (String, &'static str) {
        let name = self.translation_name(lang);
        let title = match self {
            Self::Zh => format!("重新翻译{name}字幕？"),
            Self::Es => format!("¿Volver a traducir los subtítulos al {name}?"),
        };
        (title, self.text(
            "新译文会覆盖旧译文，英文字幕和时间轴保持不变。",
            "La nueva traducción sustituirá a la anterior y conservará el original y los tiempos.",
        ))
    }

    pub fn pair(
        self,
        zh: (&'static str, &'static str),
        es: (&'static str, &'static str),
    ) -> (&'static str, &'static str) {
        match self {
            Self::Zh => zh,
            Self::Es => es,
        }
    }

    pub fn page(self, key: &str) -> (&'static str, &'static str) {
        match key {
            "discover" => self.pair(
                ("随便学学", "打开就开始"),
                ("Aprender libremente", "Empieza ahora"),
            ),
            "flashcard" => self.pair(
                ("闪卡复习", "温习与计划"),
                ("Repaso de tarjetas", "Repasa y planifica"),
            ),
            "listening" => self.pair(
                ("音频学习", "逐句听懂"),
                ("Aprendizaje de audio", "Entiende frase a frase"),
            ),
            "video" => self.pair(
                ("视频学习", "精听与片段"),
                ("Aprendizaje de vídeo", "Escucha y guarda fragmentos"),
            ),
            "speaking" => self.pair(
                ("口语练习", "题库、草稿与录音"),
                ("Práctica oral", "Temas, borradores y grabación"),
            ),
            "writing" => self.pair(
                ("写作练习", "保存草稿与 AI 批改"),
                ("Práctica de escritura", "Borradores y corrección con IA"),
            ),
            "library" => self.pair(
                ("音频管理", "整理练习组"),
                ("Gestión de audio", "Organiza tus grupos"),
            ),
            "pdf" => self.pair(
                ("文档阅读", "PDF / EPUB / TXT"),
                ("Lectura de documentos", "PDF / EPUB / TXT"),
            ),
            "ocr" => self.pair(
                ("图转文字", "从图片提取"),
                ("Texto desde imagen", "Extrae texto de imágenes"),
            ),
            "saved" => self.pair(
                ("闪卡列表", "全部复习卡片"),
                ("Lista de tarjetas", "Todas tus tarjetas"),
            ),
            "plan" => self.pair(
                ("学习路线", "每日一站，按真实资料推进"),
                ("Ruta de estudio", "Una estación al día con tus materiales"),
            ),
            "skills" => self.pair(
                ("学习 Skill", "规则、例句与匹配写法"),
                (
                    "Skills de estudio",
                    "Reglas, ejemplos y formas de coincidencia",
                ),
            ),
            "stats" => self.pair(
                ("学习统计", "记录每一点进步"),
                ("Estadísticas", "Cada pequeño avance"),
            ),
            "meditation" => self.pair(
                ("冥想放松", "给专注留白"),
                ("Meditación", "Un espacio para concentrarte"),
            ),
            "settings" => self.pair(
                ("设置", "偏好、AI、转写与备份"),
                ("Ajustes", "Preferencias, IA, transcripción y copias"),
            ),
            "sentences" => self.pair(
                ("句型搜索", "搜遍音视频，逐句对照听"),
                ("Buscar frases", "Busca en audio y vídeo, frase a frase"),
            ),
            _ => ("", ""),
        }
    }

    pub fn section(self, key: &str) -> &'static str {
        match key {
            "listening" => self.text("学习空间", "Espacio de estudio"),
            "library" => self.text("资料库", "Biblioteca"),
            "plan" => self.text("我的", "Mi espacio"),
            "discover" => self.text("复习", "Repaso"),
            _ => "",
        }
    }
}
