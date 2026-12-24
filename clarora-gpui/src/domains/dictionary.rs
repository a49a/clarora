//! Local dictionary actions.
use super::*;

pub(super) enum Command {
    Lookup(String),
    Close,
    Remove,
}

impl Command {
    pub(super) fn effects(&self, _app: &AppView) -> Effects {
        Effects::default()
    }
    pub(super) fn execute(
        self,
        app: &mut AppView,
        window: &mut Window,
        cx: &mut Context<AppView>,
    ) -> Result<()> {
        match self {
            Command::Lookup(query) => {
                let position = app
                    .assistant
                    .offer
                    .as_ref()
                    .map(|(_, point)| *point)
                    .or(app.assistant.last_press);
                app.dictionary_lookup(query, position, window, cx)
            }
            Command::Close => {
                app.dictionary.close_lookup();
                cx.notify();
                Ok(())
            }
            Command::Remove => app.dictionary_remove(cx),
        }
    }
}
