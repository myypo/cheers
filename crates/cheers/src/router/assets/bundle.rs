//! Bundles the Cheers runtime into the scripts in `runtime`, which are committed so that apps don't
//! compile a bundler.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::{Context, Error, anyhow, bail};
use swc_bundler::{Bundler, Hook, Load, ModuleData, ModuleRecord};
use swc_common::{FileName, GLOBALS, Globals, Mark, SourceMap, Span, sync::Lrc};
use swc_ecma_ast::*;
use swc_ecma_codegen::{
    Emitter,
    text_writer::{JsWriter, WriteJs, omit_trailing_semi},
};
use swc_ecma_loader::{resolve::Resolve, resolvers::lru::CachingResolver};
use swc_ecma_minifier::option::{CompressOptions, ExtraOptions, MangleOptions, MinifyOptions};
use swc_ecma_parser::{Syntax, parse_file_as_module};
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_typescript::typescript;
use swc_ecma_visit::VisitMutWith;

type VirtualModule = (&'static str, String);

struct PseudoResolver {
    virtual_modules: HashSet<&'static str>,
}

fn resolve_datastar_alias(module_specifier: &str) -> Option<swc_ecma_loader::resolve::Resolution> {
    if module_specifier == "@engine" {
        return Some(swc_ecma_loader::resolve::Resolution {
            filename: FileName::Real("engine/engine".into()),
            slug: None,
        });
    }

    let resolved = if let Some(rest) = module_specifier.strip_prefix("@engine/") {
        Some(format!("engine/{rest}"))
    } else if let Some(rest) = module_specifier.strip_prefix("@utils/") {
        Some(format!("utils/{rest}"))
    } else {
        module_specifier
            .strip_prefix("@plugins/")
            .map(|rest| format!("plugins/{rest}"))
    };

    resolved.map(|filename| swc_ecma_loader::resolve::Resolution {
        filename: FileName::Real(filename.into()),
        slug: None,
    })
}

fn resolve_relative_specifier(base: &str, module_specifier: &str) -> Result<String, Error> {
    let mut parts = base
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();

    let Some(_) = parts.pop() else {
        bail!(
            "resolve relative module specifier `{module_specifier}` from `{base}`: missing base module name"
        );
    };

    for segment in module_specifier.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                let Some(_) = parts.pop() else {
                    bail!(
                        "resolve relative module specifier `{module_specifier}` from `{base}`: walked past the virtual root"
                    );
                };
            }
            _ => parts.push(segment),
        }
    }

    if parts.is_empty() {
        bail!(
            "resolve relative module specifier `{module_specifier}` from `{base}`: resolved to an empty module name"
        );
    }

    Ok(parts.join("/"))
}

fn is_relative_specifier(module_specifier: &str) -> bool {
    module_specifier == "."
        || module_specifier == ".."
        || module_specifier.starts_with("./")
        || module_specifier.starts_with("../")
}

fn normalize_virtual_specifier(
    virtual_modules: &HashSet<&'static str>,
    module_specifier: &str,
) -> Option<String> {
    if virtual_modules.contains(module_specifier) {
        return Some(module_specifier.to_owned());
    }

    if let Some(module_specifier) = module_specifier.strip_suffix(".ts")
        && virtual_modules.contains(module_specifier)
    {
        return Some(module_specifier.to_owned());
    }

    let module_specifier_with_ts = format!("{module_specifier}.ts");
    if virtual_modules.contains(module_specifier_with_ts.as_str()) {
        return Some(module_specifier_with_ts);
    }

    None
}

impl Resolve for PseudoResolver {
    fn resolve(
        &self,
        base: &FileName,
        module_specifier: &str,
    ) -> Result<swc_ecma_loader::resolve::Resolution, Error> {
        if let Some(resolution) = resolve_datastar_alias(module_specifier) {
            return Ok(resolution);
        }

        if is_relative_specifier(module_specifier) {
            let base = match base {
                FileName::Custom(name) => name.clone(),
                FileName::Real(path) => path.to_string_lossy().into_owned(),
                _ => bail!("unsupported base filename type: {base}"),
            };

            let resolved = resolve_relative_specifier(&base, module_specifier)?;
            if let Some(virtual_module) =
                normalize_virtual_specifier(&self.virtual_modules, &resolved)
            {
                return Ok(swc_ecma_loader::resolve::Resolution {
                    filename: FileName::Custom(virtual_module),
                    slug: None,
                });
            }

            return Ok(swc_ecma_loader::resolve::Resolution {
                filename: FileName::Real(resolved.into()),
                slug: None,
            });
        }

        if let Some(virtual_module) =
            normalize_virtual_specifier(&self.virtual_modules, module_specifier)
        {
            return Ok(swc_ecma_loader::resolve::Resolution {
                filename: FileName::Custom(virtual_module),
                slug: None,
            });
        }

        if let FileName::Custom(_) = base {
            return Ok(swc_ecma_loader::resolve::Resolution {
                filename: FileName::Real(module_specifier.into()),
                slug: None,
            });
        }

        bail!(
            "unsupported module specifier `{}` for base filename `{}`",
            module_specifier,
            base
        );
    }
}

struct NoopHook;

impl Hook for NoopHook {
    fn get_import_meta_props(&self, _: Span, _: &ModuleRecord) -> Result<Vec<KeyValueProp>, Error> {
        Ok(Vec::new())
    }
}

struct Loader {
    cm: Lrc<SourceMap>,
    virtual_modules: HashMap<&'static str, String>,
}

impl Load for Loader {
    fn load(&self, filename: &FileName) -> Result<ModuleData, Error> {
        let source_file = match filename {
            FileName::Real(path) => {
                let name = path.to_string_lossy();
                let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("vendor/datastar/src")
                    .join(format!("{name}.ts"));
                let content = std::fs::read_to_string(&path)
                    .with_context(|| format!("read datastar module: {}", path.display()))?;
                self.cm
                    .new_source_file(FileName::Custom(format!("datastar/{name}")).into(), content)
            }
            FileName::Custom(name) => {
                let content = self
                    .virtual_modules
                    .get(name.as_str())
                    .with_context(|| format!("unknown virtual module: {name}"))?;
                self.cm
                    .new_source_file(filename.clone().into(), content.clone())
            }
            _ => return Err(anyhow!("unexpected filename: {filename}")),
        };

        let module = parse_file_as_module(
            &source_file,
            Syntax::Typescript(Default::default()),
            EsVersion::Es2020,
            None,
            &mut Vec::new(),
        )
        .map_err(|e| anyhow!("parse: {:?}", e))?;

        let mut program = Program::Module(module);
        let mut ts_pass = typescript(Default::default(), Mark::new(), Mark::new());
        ts_pass.process(&mut program);

        let module = match program {
            Program::Module(m) => m,
            _ => unreachable!(),
        };

        Ok(ModuleData {
            fm: source_file,
            module,
            helpers: Default::default(),
        })
    }
}

fn bundle(
    entry_specifier: &str,
    virtual_modules: impl IntoIterator<Item = VirtualModule>,
) -> Result<String, Error> {
    let virtual_modules = HashMap::from_iter(virtual_modules);
    let cm = Lrc::new(SourceMap::new(swc_common::FilePathMapping::empty()));

    let resolver = PseudoResolver {
        virtual_modules: virtual_modules.keys().copied().collect(),
    };
    let loader = Loader {
        cm: cm.clone(),
        virtual_modules,
    };

    let globals = Globals::new();

    let mut bundler = Bundler::new(
        &globals,
        cm.clone(),
        &loader,
        CachingResolver::new(4096, resolver),
        swc_bundler::Config {
            require: false,
            disable_inliner: false,
            external_modules: Default::default(),
            disable_fixer: true,
            disable_hygiene: true,
            disable_dce: false,
            module: Default::default(),
        },
        Box::new(NoopHook),
    );

    let entries = HashMap::from([(
        "datastar".to_owned(),
        FileName::Custom(entry_specifier.to_owned()),
    )]);

    let mut bundles = bundler.bundle(entries)?.into_iter();
    let mut bundle = bundles.next().with_context(|| "create a single bundle")?;
    if bundles.next().is_some() {
        bail!("expected one bundle but got more");
    }

    bundle = GLOBALS.set(&globals, || {
        bundle.module = swc_ecma_minifier::optimize(
            bundle.module.into(),
            cm.clone(),
            None,
            None,
            &MinifyOptions {
                compress: Some(CompressOptions::default()),
                mangle: Some(MangleOptions {
                    top_level: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &ExtraOptions {
                unresolved_mark: Mark::new(),
                top_level_mark: Mark::new(),
                mangle_name_cache: None,
            },
        )
        .module()
        .expect("expected a module to come out of optimizing module");

        bundle.module.visit_mut_with(&mut fixer(None));
        bundle
    });

    let mut buf = Vec::new();
    {
        let wr = JsWriter::new(cm.clone(), "\n", &mut buf, None);
        let mut emitter = Emitter {
            cfg: swc_ecma_codegen::Config::default().with_minify(true),
            cm: cm.clone(),
            comments: None,
            wr: Box::new(omit_trailing_semi(wr)) as Box<dyn WriteJs>,
        };
        emitter.emit_module(&bundle.module)?;
    }

    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn bundle_runtime(debug: bool, track: bool) -> Result<String, Error> {
    // `diagnose` is first, so it hears what the modules after it report while they load.
    let imports = [
        ("./diagnose", debug),
        ("./csp-nonce", true),
        ("./datastar-entry", true),
        ("./ssr-stream", true),
        ("./form-submit-warning", debug),
        ("./ssr-stream-subsecond", debug),
        ("./track-plugin", track),
    ];
    let entry = imports
        .into_iter()
        .filter(|(_, included)| *included)
        .map(|(module, _)| format!("import '{module}';\n"))
        .collect();
    let diagnose = if debug {
        include_str!("diagnose.ts")
    } else {
        "export const diagnose = () => {};"
    };

    let bundle = bundle(
        "cheers/runtime-entry",
        [
            ("cheers/runtime-entry", entry),
            ("cheers/diagnose", diagnose.to_owned()),
            ("cheers/csp-nonce", include_str!("csp-nonce.ts").to_owned()),
            (
                "cheers/datastar-entry",
                include_str!("datastar-entry.ts").to_owned(),
            ),
            (
                "cheers/ssr-stream",
                include_str!("ssr-stream.ts").to_owned(),
            ),
            (
                "cheers/form-submit-warning",
                include_str!("form-submit-warning.ts").to_owned(),
            ),
            (
                "cheers/ssr-stream-subsecond",
                include_str!("ssr-stream-subsecond.ts").to_owned(),
            ),
            (
                "cheers/track-plugin",
                include_str!("track-plugin.ts").to_owned(),
            ),
        ],
    )?;
    // Classic scripts share their top-level names, and the bundler gives these short ones. A page may
    // run the script again, such as when it renders `Scripts` twice.
    Ok(format!(
        "(()=>{{if(window.__ssrStream)return;{bundle}}})();\n"
    ))
}

#[test]
fn committed_runtimes_are_up_to_date() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/router/assets/runtime");
    let update = std::env::var_os("UPDATE_RUNTIME").is_some();

    for (name, debug, track) in [
        ("release", false, false),
        ("release-track", false, true),
        ("debug", true, false),
        ("debug-track", true, true),
    ] {
        let bundle = bundle_runtime(debug, track).expect("the runtime should bundle");
        let path = dir.join(format!("{name}.js"));
        if update {
            std::fs::write(&path, bundle).expect("the runtime should be written");
            continue;
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == bundle,
            "{} is out of date; update it with `UPDATE_RUNTIME=1 cargo test -p cheers --lib \
             committed_runtimes_are_up_to_date`",
            path.display()
        );
    }
}
