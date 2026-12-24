//! Support macros for `cheers::include_css!` and `cheers::include_js_bundle!`.
//!
//! They are not part of `cheers-macros` so that its other macros don't wait for the minifiers to
//! compile.

mod minify;

use std::{env, fs};

use quote::{quote, quote_spanned};
use syn::{
    Expr, ExprLit, Lit, LitStr, Token, parse_macro_input, punctuated::Punctuated, spanned::Spanned,
};

/// Like `include_str!`, with the CSS minified.
#[proc_macro]
pub fn include_minified_css(file: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = parse_macro_input!(file as Expr);
    include(&file, minify::css, Output::Minified).into()
}

/// Like `include_str!`, for CSS that [`include_minified_css!`] takes.
#[proc_macro]
pub fn include_checked_css(file: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = parse_macro_input!(file as Expr);
    include(&file, minify::css, Output::Original).into()
}

/// Like `include_str!`, with the classic script minified.
#[proc_macro]
pub fn include_minified_js(file: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = parse_macro_input!(file as Expr);
    include(&file, minify::js, Output::Minified).into()
}

/// Like `include_str!`, for a classic script that [`include_minified_js!`] takes.
#[proc_macro]
pub fn include_checked_js(file: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let file = parse_macro_input!(file as Expr);
    include(&file, minify::js, Output::Original).into()
}

enum Output {
    Minified,
    Original,
}

fn include(
    file: &Expr,
    minify: fn(&str) -> Result<String, String>,
    output: Output,
) -> proc_macro2::TokenStream {
    // Only the tokens inside are spanned to the caller of the `macro_rules!` in between.
    let mut file = file;
    while let Expr::Group(group) = file {
        file = &group.expr;
    }
    // Has the crate compiled again when the file changes.
    let original = quote!(::core::include_str!(#file));

    // Rust Analyzer and doctests may have no source file.
    let span = file.span().unwrap();
    let Some(source_path) = span.local_file() else {
        return original;
    };
    let name = match file_name(file) {
        Ok(name) => name,
        Err(error) => return error.to_compile_error(),
    };
    // `include_str!` reports the files that can't be read.
    let source = fs::read_to_string(source_path.with_file_name(&name)).unwrap_or_default();
    let minified = match minify(&source) {
        Ok(minified) => minified,
        Err(error) => {
            return syn::Error::new_spanned(file, format!("{name}:{error}")).to_compile_error();
        }
    };
    let contents = match output {
        Output::Minified => quote!(#minified),
        Output::Original => quote!(ORIGINAL),
    };

    // `include_str!` and `file!` go by the outermost macro call instead, which stable Rust doesn't
    // tell procedural macros.
    let source_file = span.file();
    let message = format!(
        "`{name}` is put together by a macro in another directory than its caller; have the caller \
         pass the whole path"
    );
    let check = quote_spanned! {file.span()=>
        ::core::assert!(
            same(::core::file!(), #source_file) || same(ORIGINAL, #source),
            #message
        )
    };
    quote!({
        const ORIGINAL: &::core::primitive::str = #original;
        const fn same(a: &::core::primitive::str, b: &::core::primitive::str) -> bool {
            let (a, b) = (a.as_bytes(), b.as_bytes());
            let mut i = 0;
            while i < a.len() && i < b.len() && a[i] == b[i] {
                i += 1;
            }
            i == a.len() && i == b.len()
        }
        #[allow(long_running_const_eval)]
        const _: () = #check;
        #contents
    })
}

/// Evaluates the expressions `include_str!` takes, which macros are given unexpanded.
fn file_name(file: &Expr) -> syn::Result<String> {
    match file {
        Expr::Lit(ExprLit {
            lit: Lit::Str(name),
            ..
        }) => return Ok(name.value()),
        Expr::Group(group) => return file_name(&group.expr),
        Expr::Macro(call) => match call.mac.path.segments.last() {
            Some(name) if name.ident == "concat" => {
                return call
                    .mac
                    .parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)?
                    .iter()
                    .map(file_name)
                    .collect();
            }
            Some(name) if name.ident == "env" => {
                let name: LitStr = call.mac.parse_body()?;
                return env::var(name.value())
                    .map_err(|error| syn::Error::new_spanned(&name, error));
            }
            _ => {}
        },
        _ => {}
    }
    Err(syn::Error::new_spanned(
        file,
        "the file has to be a string literal, or a `concat!` of string literals and `env!`",
    ))
}
