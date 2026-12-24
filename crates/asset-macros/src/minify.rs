use lightningcss::{
    printer::PrinterOptions,
    stylesheet::{ParserFlags, ParserOptions, StyleSheet},
};
use swc_common::{BytePos, FileName, SourceMap, Spanned as _, sync::Lrc};
use swc_ecma_ast::{Class, Decl, EsVersion, FunctionBody, IfStmt, Script, Stmt};
use swc_ecma_codegen::{
    Config, Emitter,
    text_writer::{JsWriter, omit_trailing_semi},
};
use swc_ecma_parser::{
    EsSyntax, Syntax,
    error::{Error, SyntaxError},
    parse_file_as_script,
};
use swc_ecma_visit::{Visit, VisitWith};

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

    let syntax = Syntax::Es(EsSyntax {
        explicit_resource_management: true,
        ..Default::default()
    });
    let mut errors = Vec::new();
    let script = parse_file_as_script(&file, syntax, EsVersion::latest(), None, &mut errors)
        .map_err(describe)?;
    let mut branches = FunctionBranches::default();
    if !errors.is_empty() {
        script.visit_with(&mut branches);
    }
    let error = errors.into_iter().find(|error| {
        !matches!(error.kind(), SyntaxError::DeclNotAllowed)
            || !branches.positions.contains(&error.span().lo)
    });
    if let Some(error) = error {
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

/// Finds functions declared as a branch of an `if`, as in `if (a) function f() {}`. SWC reports them,
/// but browsers take them outside of strict mode.
#[derive(Default)]
struct FunctionBranches {
    strict: bool,
    positions: Vec<BytePos>,
}

impl FunctionBranches {
    fn visit_scope(&mut self, strict: bool, node: &impl VisitWith<Self>) {
        let outer = self.strict;
        self.strict |= strict;
        node.visit_children_with(self);
        self.strict = outer;
    }
}

impl Visit for FunctionBranches {
    fn visit_script(&mut self, script: &Script) {
        self.visit_scope(has_use_strict(&script.body), script);
    }

    fn visit_function_body(&mut self, body: &FunctionBody) {
        self.visit_scope(has_use_strict(&body.stmts), body);
    }

    fn visit_class(&mut self, class: &Class) {
        self.visit_scope(true, class);
    }

    fn visit_if_stmt(&mut self, stmt: &IfStmt) {
        for branch in [Some(&stmt.cons), stmt.alt.as_ref()].into_iter().flatten() {
            if let Stmt::Decl(Decl::Fn(declaration)) = &**branch
                && !self.strict
                && !declaration.function.is_generator
            {
                self.positions.push(declaration.function.span.lo);
            }
        }
        stmt.visit_children_with(self);
    }
}

fn has_use_strict(body: &[Stmt]) -> bool {
    body.iter()
        .take_while(|stmt| stmt.can_precede_directive())
        .any(Stmt::is_use_strict)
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
    fn js_takes_resource_management() {
        assert_eq!(
            js("function f() { using r = open(); }"),
            Ok("function f(){using r=open()}".to_owned())
        );
    }

    #[test]
    fn js_takes_functions_as_branches_outside_of_strict_mode() {
        assert_eq!(
            js("if (a) function f() {} else function g() {}"),
            Ok("if(a)function f(){}else function g(){}".to_owned())
        );
        for source in [
            "'use strict'; if (a) function f() {}",
            "function f() { 'use strict'; if (a) function g() {} }",
            "a = { get b() { 'use strict'; if (a) function f() {} } }",
            "class A { b() { if (a) function f() {} } }",
            "if (a) function* f() {}",
            "if (a) class A {}",
            "while (a) function f() {}",
        ] {
            assert!(js(source).is_err(), "{source}");
        }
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
