use crate::ui::*;

pub struct Files;

impl Files {
    pub fn new(_: Option<String>, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(PAD)).child("Files")
    }
}
