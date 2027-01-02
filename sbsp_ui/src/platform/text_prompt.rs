// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2025 Keinsleif (https://github.com/Keinsleif)

//! Asking for a text through the browser.
//!
//! The web build draws on a canvas, which has no text field for the
//! on-screen keyboard of a touch screen to belong to. A tap on a text field
//! therefore asks the page (`window.sbspTextPrompt` in `index.html`) to show
//! its own `<dialog>` with a real `<input>` (or `<textarea>`), and the
//! answer comes back as the text.
//!
//! Only the web build can ask; everywhere else [`open`] answers `None`.

/// The keyboard to show: the `inputmode` attribute of the page's field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Text,
    Numeric,
    Decimal,
    Url,
}

impl InputMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Numeric => "numeric",
            Self::Decimal => "decimal",
            Self::Url => "url",
        }
    }
}

/// What to ask.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    /// The caption above the field.
    pub title: String,
    /// The text the field starts with.
    pub value: String,
    /// A password: the field hides what is typed.
    pub secure: bool,
    pub multiline: bool,
    pub input_mode: InputMode,
}

#[cfg(target_arch = "wasm32")]
mod js {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        /// Defined by the script of `index.html`.
        #[wasm_bindgen(js_namespace = window, js_name = sbspTextPrompt)]
        pub fn sbsp_text_prompt(options: &JsValue) -> js_sys::Promise;

        #[wasm_bindgen(js_namespace = window, js_name = sbspTextPromptCancel)]
        pub fn sbsp_text_prompt_cancel();
    }
}

/// Asks for a text: `Some` with what was entered, `None` when it was
/// cancelled (by the user or [`cancel`], or replaced by a newer question).
#[cfg(target_arch = "wasm32")]
pub async fn open(spec: Spec) -> Option<String> {
    use js::sbsp_text_prompt;
    use wasm_bindgen::JsValue;

    let options = js_sys::Object::new();
    let set = |key: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&options, &JsValue::from_str(key), &value);
    };
    set("title", JsValue::from_str(&spec.title));
    set("value", JsValue::from_str(&spec.value));
    set("secure", JsValue::from_bool(spec.secure));
    set("multiline", JsValue::from_bool(spec.multiline));
    set("inputMode", JsValue::from_str(spec.input_mode.as_str()));
    set("cancel", JsValue::from_str(&crate::fl!("general-cancel")));

    let answer = wasm_bindgen_futures::JsFuture::from(sbsp_text_prompt(&options))
        .await
        .ok()?;
    answer.as_string()
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn open(_spec: Spec) -> Option<String> {
    None
}

/// Cancels the question being asked, if there is one.
#[cfg(target_arch = "wasm32")]
pub fn cancel() {
    js::sbsp_text_prompt_cancel();
}

#[cfg(not(target_arch = "wasm32"))]
pub fn cancel() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_are_the_html_inputmode_names() {
        assert_eq!(InputMode::Text.as_str(), "text");
        assert_eq!(InputMode::Numeric.as_str(), "numeric");
        assert_eq!(InputMode::Decimal.as_str(), "decimal");
        assert_eq!(InputMode::Url.as_str(), "url");
    }

    #[test]
    fn outside_the_browser_nothing_is_answered() {
        let spec = Spec {
            title: String::new(),
            value: "x".to_owned(),
            secure: false,
            multiline: false,
            input_mode: InputMode::Text,
        };
        let answer = std::pin::pin!(open(spec));
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        assert_eq!(
            std::future::Future::poll(answer, &mut context),
            std::task::Poll::Ready(None)
        );
    }
}
