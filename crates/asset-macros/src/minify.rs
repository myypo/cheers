use lightningcss::{
    printer::PrinterOptions,
    stylesheet::{ParserFlags, ParserOptions, StyleSheet},
};
use swc_common::{FileName, SourceMap, Spanned as _, sync::Lrc};
use swc_ecma_ast::EsVersion;
use swc_ecma_codegen::{
    Config, Emitter,
    text_writer::{JsWriter, omit_trailing_semi},
};
use swc_ecma_parser::{Syntax, error::Error, parse_file_as_script};

/// An error starts with its line and column.
pub fn css(source: &str) -> Result<String, String> {
    let options = ParserOptions {
        flags: ParserFlags::NESTING,
        ..Default::default()
    };
    let stylesheet = StyleSheet::parse(source, options).map_err(|error| match error.loc {
        Some(loc) => format!("{}:{}: {}", loc.line + 1, loc.column, error.kind),
        None => format!(" {}", error.kind),
    })?;
    let options = PrinterOptions {
        minify: true,
        ..Default::default()
    };
    stylesheet
        .to_css(options)
        .map(|css| css.code)
        .map_err(|error| format!(" {error}"))
}

/// Only shortens the syntax: inline handlers and other scripts may use any top-level name.
///
/// An error starts with its line and column.
pub fn js(source: &str) -> Result<String, String> {
    let source_map = Lrc::new(SourceMap::default());
    let file = source_map.new_source_file(FileName::Anon.into(), source.to_owned());
    let describe = |error: Error| {
        let loc = source_map.lookup_char_pos(error.span().lo);
        format!(
            "{}:{}: {}",
            loc.line,
            loc.col_display + 1,
            error.kind().msg()
        )
    };

    let mut errors = Vec::new();
    let script = parse_file_as_script(
        &file,
        Syntax::default(),
        EsVersion::latest(),
        None,
        &mut errors,
    )
    .map_err(describe)?;
    if let Some(error) = errors.into_iter().next() {
        return Err(describe(error));
    }

    let mut code = Vec::new();
    let writer = JsWriter::new(source_map.clone(), "\n", &mut code, None);
    Emitter {
        cfg: Config::default().with_minify(true),
        cm: source_map.clone(),
        comments: None,
        wr: Box::new(omit_trailing_semi(writer)),
    }
    .emit_script(&script)
    .map_err(|error| format!(" {error}"))?;
    String::from_utf8(code).map_err(|error| format!(" {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_is_minified_with_its_nesting() {
        assert_eq!(
            css("/* Card */\n.card {\n  color: black;\n  & > p { margin: 0px; }\n}\n"),
            Ok(".card{color:#000;&>p{margin:0}}".to_owned())
        );
    }

    #[test]
    fn js_keeps_every_top_level_name() {
        assert_eq!(
            js(
                "// Called from `onclick`.\nfunction openMenu(menu) {\n  return menu.open;\n}\n\nvar unused = 1;\n"
            ),
            Ok("function openMenu(menu){return menu.open}var unused=1;".to_owned())
        );
    }

    #[test]
    fn js_is_a_classic_script() {
        assert_eq!(js("var await = 010;"), Ok("var await=8;".to_owned()));
        assert!(js("import './other.js';").is_err());
        assert!(js("export const a = 1;").is_err());
    }

    #[test]
    fn errors_start_with_their_position() {
        for (result, position) in [
            (css("p { color: red; }\np } {"), "2:3: "),
            (js("let a = 1;\nlet b = ;"), "2:9: "),
        ] {
            let error = result.expect_err("the source should not parse");
            assert!(error.starts_with(position), "{error}");
        }
    }
}
