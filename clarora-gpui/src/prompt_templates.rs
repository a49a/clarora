//! Persistent selection question templates and deterministic rendering.
use crate::data::Library;
use crate::language::TargetLang;
use crate::ui_language::UiLang;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SETTING_KEY: &str = "assistant_prompt_templates_v1";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_TEMPLATES: usize = 12;
pub const MAX_NAME_CHARS: usize = 24;
pub const MAX_BODY_CHARS: usize = 2_000;
pub const MAX_INTERPOLATED_SELECTION_CHARS: usize = 500;
pub const MAX_RENDERED_QUESTION_CHARS: usize = 10_000;
pub const SELECTION_VARIABLE: &str = "{selection}";
pub const BUILTIN_EXPLAIN_ID: &str = "builtin-explain";
pub const BUILTIN_TRANSLATE_ID: &str = "builtin-translate";
pub const BUILTIN_EXAMPLES_ID: &str = "builtin-examples";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinKind {
    Explain,
    Translate,
    Examples,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<BuiltinKind>,
    /// Built-in templates follow the active UI/target language until edited.
    #[serde(default)]
    pub customized: bool,
}

impl PromptTemplate {
    pub fn is_unmodified_builtin(&self) -> bool {
        self.builtin.is_some() && !self.customized
    }

    pub fn effective_name(&self, ui: UiLang, target: TargetLang) -> String {
        match self.builtin {
            Some(BuiltinKind::Explain) if !self.customized => {
                ui.text("解释用法", "Explicar el uso").to_string()
            }
            Some(BuiltinKind::Translate) if !self.customized => match (ui, target) {
                (UiLang::Zh, TargetLang::Zh) => "翻译成中文".to_string(),
                (UiLang::Zh, TargetLang::Es) => "翻译成西班牙语".to_string(),
                (UiLang::Es, TargetLang::Zh) => "Traducir al chino".to_string(),
                (UiLang::Es, TargetLang::Es) => "Traducir al español".to_string(),
            },
            Some(BuiltinKind::Examples) if !self.customized => {
                ui.text("举个例子", "Dar un ejemplo").to_string()
            }
            _ => {
                let name = self.name.trim();
                if name.is_empty() {
                    ui.text("未命名模板", "Plantilla sin título").to_string()
                } else {
                    name.to_string()
                }
            }
        }
    }

    pub fn effective_body(&self, ui: UiLang, target: TargetLang) -> String {
        match self.builtin {
            Some(BuiltinKind::Explain) if !self.customized => ui
                .text(
                    "请解释选中的文字，说明重点词语和用法。",
                    "Explica el texto seleccionado, sus palabras clave y su uso.",
                )
                .to_string(),
            Some(BuiltinKind::Translate) if !self.customized => {
                target.selection_translation_prompt().to_string()
            }
            Some(BuiltinKind::Examples) if !self.customized => ui
                .text(
                    "请解释选中的表达，并给出两个使用例句。",
                    "Explica la expresión seleccionada y da dos ejemplos de uso.",
                )
                .to_string(),
            _ => self.body.trim().to_string(),
        }
    }

    pub fn builtin_button_key(&self) -> Option<&'static str> {
        match self.builtin {
            Some(BuiltinKind::Explain) => Some("prompt-explain"),
            Some(BuiltinKind::Translate) => Some("prompt-translate"),
            Some(BuiltinKind::Examples) => Some("prompt-examples"),
            None => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateStore {
    #[serde(default = "schema_version")]
    pub version: u32,
    #[serde(default)]
    pub default_id: Option<String>,
    #[serde(default)]
    pub templates: Vec<PromptTemplate>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for TemplateStore {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            default_id: None,
            templates: builtin_templates(),
        }
    }
}

pub fn builtin_templates() -> Vec<PromptTemplate> {
    [
        (BUILTIN_EXPLAIN_ID, BuiltinKind::Explain),
        (BUILTIN_TRANSLATE_ID, BuiltinKind::Translate),
        (BUILTIN_EXAMPLES_ID, BuiltinKind::Examples),
    ]
    .into_iter()
    .map(|(id, kind)| PromptTemplate {
        id: id.to_string(),
        name: String::new(),
        body: String::new(),
        builtin: Some(kind),
        customized: false,
    })
    .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateFieldError {
    Name,
    Body,
}

pub fn validate_fields(name: &str, body: &str) -> Result<(), TemplateFieldError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(TemplateFieldError::Name);
    }
    let body = body.trim();
    if body.is_empty() || body.chars().count() > MAX_BODY_CHARS {
        return Err(TemplateFieldError::Body);
    }
    Ok(())
}

impl TemplateStore {
    /// Defensive cleanup for externally edited or migrated rows.
    pub fn sanitize(&mut self) {
        for template in &mut self.templates {
            template.id = template.id.trim().to_string();
            template.name = bounded_chars(template.name.trim(), MAX_NAME_CHARS);
            template.body = bounded_chars(template.body.trim(), MAX_BODY_CHARS);
        }
        let mut seen = BTreeSet::new();
        self.templates
            .retain(|template| !template.id.is_empty() && seen.insert(template.id.clone()));
        self.templates.truncate(MAX_TEMPLATES);
        if self
            .default_id
            .as_deref()
            .is_some_and(|id| !self.templates.iter().any(|template| template.id == id))
        {
            self.default_id = None;
        }
    }

    pub fn needs_builtin_restore(&self) -> bool {
        builtin_templates().iter().any(|default| {
            !self.templates.iter().any(|template| {
                template.id == default.id
                    && template.builtin == default.builtin
                    && !template.customized
            })
        })
    }

    /// Restore missing or edited built-ins without touching user templates.
    /// Returns the number of templates that must be removed when the restored
    /// set would exceed `MAX_TEMPLATES`; on error the store is left unchanged.
    pub fn restore_builtins(&mut self) -> Result<(), usize> {
        let defaults = builtin_templates();
        let mut restored = self.templates.clone();
        for template in &mut restored {
            if let Some(default) = defaults
                .iter()
                .find(|default| default.builtin == template.builtin)
            {
                *template = default.clone();
            }
        }
        for default in defaults {
            if !restored
                .iter()
                .any(|template| template.builtin == default.builtin)
            {
                restored.push(default);
            }
        }
        if restored.len() > MAX_TEMPLATES {
            return Err(restored.len() - MAX_TEMPLATES);
        }
        self.templates = restored;
        self.sanitize();
        Ok(())
    }
}

pub fn load(lib: &Library) -> Result<TemplateStore, String> {
    let raw = lib
        .setting(SETTING_KEY)
        .map_err(|error| error.to_string())?;
    if raw.trim().is_empty() {
        return Ok(TemplateStore::default());
    }
    let mut store: TemplateStore =
        serde_json::from_str(&raw).map_err(|error| format!("模板数据格式无效：{error}"))?;
    if store.version == 0 || store.version > SCHEMA_VERSION {
        return Err(format!("不支持的模板数据版本：{}", store.version));
    }
    store.sanitize();
    Ok(store)
}

pub fn save(lib: &Library, store: &TemplateStore) -> anyhow::Result<()> {
    lib.set_setting(SETTING_KEY, &serde_json::to_string(store)?)?;
    Ok(())
}

pub fn default_template(
    store: &TemplateStore,
    ui: UiLang,
    target: TargetLang,
) -> Option<&PromptTemplate> {
    let id = store.default_id.as_deref()?;
    let template = store.templates.iter().find(|template| template.id == id)?;
    (!template.effective_body(ui, target).trim().is_empty()).then_some(template)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedTemplate {
    pub text: String,
    pub selection_truncated: bool,
}

fn bounded_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn clean_selection(text: &str) -> (String, bool) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    let mut protected = trimmed.to_string();
    while protected.contains("\n\n<reference>") {
        protected = protected.replace("\n\n<reference>", "\n<reference>");
    }
    let truncated = protected.chars().count() > MAX_INTERPOLATED_SELECTION_CHARS;
    let text = if truncated {
        let mut out: String = protected
            .chars()
            .take(MAX_INTERPOLATED_SELECTION_CHARS)
            .collect();
        out.push('…');
        out
    } else {
        protected
    };
    (text, truncated)
}

/// Render with one non-recursive pass over `{selection}`. When the placeholder
/// is absent the body is returned as-is because references already carry text.
pub fn render_template(
    template: &PromptTemplate,
    selection: Option<&str>,
    ui: UiLang,
    target: TargetLang,
) -> Option<RenderedTemplate> {
    let raw_body = template.effective_body(ui, target);
    let raw_body = raw_body.trim();
    if raw_body.is_empty() {
        return None;
    }
    if !raw_body.contains(SELECTION_VARIABLE) {
        return Some(RenderedTemplate {
            text: raw_body.to_string(),
            selection_truncated: false,
        });
    }
    let (selection_text, selection_truncated) = match selection
        .map(str::trim)
        .filter(|selection| !selection.is_empty())
    {
        Some(selection) => clean_selection(selection),
        None => (
            ui.text("选中内容", "el texto seleccionado").to_string(),
            false,
        ),
    };
    let mut rendered = String::new();
    let mut rest = raw_body;
    while let Some(index) = rest.find(SELECTION_VARIABLE) {
        rendered.push_str(&rest[..index]);
        rendered.push_str(&selection_text);
        rest = &rest[index + SELECTION_VARIABLE.len()..];
    }
    rendered.push_str(rest);
    Some(RenderedTemplate {
        text: bounded_chars(&rendered, MAX_RENDERED_QUESTION_CHARS),
        selection_truncated,
    })
}

pub fn preview_text(template: &PromptTemplate, ui: UiLang, target: TargetLang) -> String {
    let body = template.effective_body(ui, target);
    let line = body.lines().next().unwrap_or_default().trim();
    if line.chars().count() > 80 {
        let mut out: String = line.chars().take(79).collect();
        out.push('…');
        out
    } else {
        line.to_string()
    }
}
