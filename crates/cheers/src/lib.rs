extern crate self as cheers;

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
mod readme_doctests {}

#[cfg(doctest)]
#[doc = include_str!("../../../skills/cheers/SKILL.md")]
mod skill_doctests {}

#[cfg(doctest)]
mod macro_doctests {
    #[doc = include_str!("../../macros/docs/action.md")]
    mod action {}

    #[doc = include_str!("../../macros/docs/attribute.md")]
    mod attribute {}

    #[doc = include_str!("../../macros/docs/cheers.md")]
    mod cheers {}

    #[doc = include_str!("../../macros/docs/datastar_object.md")]
    mod datastar_object {}

    #[doc = include_str!("../../macros/docs/datastar_source.md")]
    mod datastar_source {}

    #[doc = include_str!("../../macros/docs/html.md")]
    mod html {}

    #[doc = include_str!("../../macros/docs/js_script.md")]
    mod js_script {}

    #[doc = include_str!("../../macros/docs/scoped_signal.md")]
    mod scoped_signal {}

    #[doc = include_str!("../../macros/docs/svg.md")]
    mod svg {}
}

mod async_stream;
mod bundle;
pub mod components;
mod context;
pub mod csp;
pub mod css;
mod custom_event;
pub mod datastar_object;
pub mod events;
mod internal;
#[cfg(all(feature = "pi-extension", debug_assertions))]
mod pi_extension;
mod reference;
mod render;
mod response;
pub mod router;
mod signal_object;
mod signal_path;
pub mod subsecond;
#[cfg(feature = "test")]
pub mod test;
mod test_utils;
pub mod track;

#[doc(hidden)]
/// Re-exported for macro expansions such as `html!`, `svg!`, and `attribute!`.
/// Not part of the stable public API.
pub mod validation;
#[doc(hidden)]
/// Support module for generated code from `#[derive(Cheers)]`, `action`, and other Cheers
/// macros. Not part of the stable public API.
pub mod __internal {
    pub use crate::internal::*;
}

pub mod macros {
    pub use macros::{
        Cheers, action, attribute, datastar_object, datastar_source, html, js_script,
        scoped_signal, svg,
    };
}

pub mod prelude {
    pub use macros::{
        Cheers, action, attribute, datastar_object, datastar_source, html, js_script,
        scoped_signal, svg,
    };

    pub use crate::{
        context::{AttributeValue, DatastarSource, Element, ScriptSource, StyleSource},
        css::{CssIdent, CssString},
        custom_event::EventTarget,
        events::{
            EventBatch, EventSender, EventStream, ExecuteScript, IntoEvent, PatchElements,
            PatchElementsMode, PatchSignals, SendError, ViewTransition,
        },
        include_css, include_js_bundle, include_svg_sprite,
        reference::{ElementId, FormName, Signal},
        render::{
            Buffer, Lazy, LazyAttribute, LazyScript, LazyStyle, RawDatastarSource, RawScript,
            RawStyle, Render, RenderExt as _,
        },
        response::{AsyncLazy, AsyncRender},
        router::{
            Action, ActionCancellation, ActionDef, ActionOptions, ActionRetry, ActionRouterExt as _,
        },
        track::TrackAction,
    };
}
pub use custom_event::EventTarget;
pub use render::{Raw, RawAttribute, RawDatastarSource, RawScript, RawStyle, Rendered};
pub use router::{
    Action, ActionCancellation, ActionDef, ActionOptions, ActionRetry, ActionRouterExt,
};
