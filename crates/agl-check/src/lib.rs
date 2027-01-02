//! Package checks for AGL: modules, imports, items, visibility, deprecation,
//! local names and types (spec sections 3 to 7; design notes 006 to 008).
//!
//! The crate does no I/O. [`check_package`] takes the manifest and the
//! source files of one package in memory and returns each file's
//! diagnostics: the lexer's and the parser's, E0010, and the names pass.
//! The names pass runs only when the manifest is valid and every file
//! parses, so it never reports on a broken tree.

pub mod api;
pub mod build;
pub mod cache;
mod closest;
mod consts_eval;
mod deprecate;
mod doc_examples;
mod foreign;
mod imports;
mod inline;
mod items;
mod lower;
mod manifest;
mod modules;
mod old_impl;
pub mod oracle;
pub mod query;
mod release;
mod relied;
mod scope;
mod std_lib;
mod syntax;
mod test_fns;
mod types;

use agl_syntax::{Diagnostic, Parsed, SourceFile, Span, diag, fmt, load_source, parse_file};
use std::collections::HashMap;

pub use lower::Checks;
pub use modules::is_source_path;

/// Every std member and module function the checker types, as
/// `(owner, name)`: `("Int", "abs")`, `("math", "gcd")`. The interpreter's
/// natives are keyed the same way.
pub fn std_members() -> Vec<(String, String)> {
    types::StdSigs::load().listing()
}

/// One package: `agl.toml` and every source file, each with its
/// package-relative path written with `/`, such as `src/quotes/quote.agl`.
/// The source files are those [`is_source_path`] accepts: `src/**/*.agl`
/// and `spec/**/*.agl`.
#[derive(Clone, Debug, Default)]
pub struct PackageSource {
    pub manifest: Vec<u8>,
    pub files: Vec<(String, Vec<u8>)>,
}

/// One file and its diagnostics, sorted.
#[derive(Debug)]
pub struct FileReport {
    pub file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
}

/// The result of a check: `agl.toml` first, then the source files by path.
/// `internal` holds formatter failures that are not the input's fault.
#[derive(Debug, Default)]
pub struct Report {
    pub files: Vec<FileReport>,
    pub internal: Vec<String>,
    /// The limits the package's tests run under: the defaults, with its
    /// `[bootstrap.limits]` (decision TL-9).
    pub limits: agl_interp::Limits,
    /// The package's `[foreign]` build table (spec section 8 rule 3), for
    /// the build to compile and link. Empty when the manifest is unreadable
    /// or the table is malformed.
    pub foreign_build: ForeignBuild,
}

impl Report {
    /// No diagnostic in any file and no internal error.
    pub fn is_clean(&self) -> bool {
        self.internal.is_empty() && self.files.iter().all(|f| f.diagnostics.is_empty())
    }
}

/// A package's `[foreign]` table: the C sources to compile and the
/// libraries to link, each in written order (design 350). Every source is
/// a package-relative path of plain-name segments joined by `/`, and every
/// library one plain name, `[A-Za-z0-9_][A-Za-z0-9_.+-]*`; neither list
/// repeats an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeignBuild {
    pub sources: Vec<String>,
    pub link: Vec<String>,
}

/// One loaded source file.
pub(crate) struct Unit {
    pub(crate) file: SourceFile,
    /// `None` when the bytes could not be decoded.
    pub(crate) parsed: Option<Parsed>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// For the unit that holds another's doc-comment examples, that link.
    pub(crate) synthetic: Option<doc_examples::Synthetic>,
    /// The words of this unit's examples that did not parse: an import
    /// they name counts as used.
    pub(crate) example_words: Vec<String>,
    /// The package of the program it belongs to: 0 for the one being
    /// checked (design 62).
    pub(crate) package: usize,
}

/// A dependency that loaded, as one package of the program that checks
/// a package using it (design 62).
pub(crate) struct Dep {
    pub(crate) source: PackageSource,
    /// Its declared handles, each with the index in the program of its
    /// package when that loaded (the checked package is 0, `deps[i]` is
    /// `i + 1`).
    pub(crate) handles: HashMap<String, Option<usize>>,
    /// Whether a dependency it gives by a path did not load, which the
    /// root's check reports.
    pub(crate) path_unloaded: bool,
    /// Its directory relative to the root, for a report that names one of
    /// its files.
    pub(crate) dir: String,
}

/// A dependency as the root's `[grants] foreign` judges it (design 62,
/// decisions LK-24, LK-27, LK-51).
pub(crate) struct Grant {
    /// Its index in the program.
    pub(crate) package: usize,
    /// Its identity, `path+…` or `git+…`.
    pub(crate) identity: String,
    /// The root's `[dependencies]` entry through which it is reached.
    pub(crate) at: Span,
    /// The root's handles whose entry names it; none when it is only
    /// reached through another package.
    pub(crate) handles: Vec<String>,
}

impl Unit {
    /// What kind of file the unit is: its path's, or the kind of the test
    /// file a synthetic unit stands for.
    pub(crate) fn kind(&self) -> modules::FileKind {
        match &self.synthetic {
            Some(s) => s.kind,
            None => modules::FileKind::of(self.file.name()),
        }
    }

    pub(crate) fn ast(&self) -> Option<syntax::Ast<'_>> {
        self.parsed.as_ref().map(|parsed| syntax::Ast {
            src: self.file.text(),
            parsed,
        })
    }
}

/// What a run produces beside the report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Check,
    Api,
    /// The program, with the checks it runs.
    Lower(Checks),
    /// The index `agl query` answers from (design 632): a file that does
    /// not decode or parse is left out, and the rest are checked.
    Query,
}

/// What [`run_program`] produces.
pub(crate) struct Ran {
    pub(crate) report: Report,
    pub(crate) files: Vec<api::ApiFile>,
    pub(crate) program: Option<agl_ir::Program>,
    pub(crate) index: Option<query::Index>,
    /// What the type pass found at [`Ask::interval_at`].
    pub(crate) interval: Option<query::interval::Answer>,
    /// With [`Ask::copies`], one for each file of the program.
    pub(crate) copies: Vec<query::copies::FileCopies>,
    /// With [`Ask::safeguards`], when the names pass ran.
    pub(crate) safeguards: Option<oracle::Summary>,
}

/// What a run is asked about beyond `want` (#644): each checker-backed
/// query that needs more of the passes than the index says so here and has
/// its answer in its own field of [`Ran`], so none adds a parameter to them.
#[derive(Clone, Copy, Default)]
pub(crate) struct Ask<'a> {
    /// A root source file's path and a byte offset in it: what `agl
    /// query interval` finds there (design 633).
    pub(crate) interval_at: Option<(&'a str, u32)>,
    /// Whether `agl query copies` asks (design 1000): it leaves out what
    /// `format-element-copy-redundant` reports.
    pub(crate) copies: bool,
    /// Whether [`oracle::summarise`] asks for the root package's summary
    /// (design 1092).
    pub(crate) safeguards: bool,
}

/// Checks one package. Total: every input gives a report.
pub fn check_package(src: PackageSource) -> Report {
    run(src, Want::Check).report
}

/// Checks one package and lowers it to the intermediate form (design
/// 028). Canonical form is not checked: the report holds no `format`
/// diagnostic (spec section 14). The program is `None` when the check
/// reports any other diagnostic or an internal error. Lowering recurses
/// over the syntax, so call this on a large stack (`agl-interp`'s
/// `STACK_SIZE`).
pub fn lower_package(src: PackageSource) -> (Report, Option<agl_ir::Program>) {
    let Ran {
        report, program, ..
    } = run(src, Want::Lower(Checks::All));
    let clean = report.is_clean();
    (report, program.filter(|_| clean))
}

/// Checks one package and renders its interface files (design 026).
/// Canonical form is not checked (spec section 14). The files are `None`
/// when the check reports any diagnostic or an internal
/// error: an interface of code that does not check is no oracle.
pub fn api_package(src: PackageSource) -> (Report, Option<Vec<api::ApiFile>>) {
    let Ran { report, files, .. } = run(src, Want::Api);
    let clean = report.is_clean();
    (report, clean.then_some(files))
}

/// The check, and the interface files or the program when `want` asks
/// for them and the names pass ran.
fn run(src: PackageSource, want: Want) -> Ran {
    run_program(
        src,
        HashMap::new(),
        Vec::new(),
        want,
        Ask::default(),
        Some(Vec::new()),
        None,
    )
}

/// The check of `src` as one program with the dependencies in `deps`
/// (design 62): `handles` maps each of its handles whose package loaded
/// to that package's index. A dependency's files, named by its directory
/// relative to the root, are not format-checked;
/// one of its files is reported only
/// when the program places a diagnostic in it, which is a compiler bug
/// (decision LK-33). `grants`, `None` in a dependency's own check, whose
/// `[grants]` are not judged (decision SI-10), else the dependencies those
/// `[grants]` judge besides `src` (decision LK-51). `cache` spares the run
/// what an earlier one found, and gets what this one finds; only a check
/// or a lowering has one.
pub(crate) fn run_program(
    src: PackageSource,
    handles: HashMap<String, usize>,
    deps: Vec<Dep>,
    want: Want,
    ask: Ask<'_>,
    grants: Option<Vec<Grant>>,
    mut cache: Option<&mut cache::Cache>,
) -> Ran {
    let mut report = Report::default();
    let (manifest_file, load_error) = load_source("agl.toml", src.manifest);
    let mut manifest_diags = Vec::new();
    let manifest = match load_error {
        Some(d) => {
            manifest_diags.push(d);
            None
        }
        None => {
            let (m, d) = manifest::read(&manifest_file);
            manifest_diags = d;
            m
        }
    };

    let mut files = src.files;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut units = Vec::with_capacity(files.len());
    let mut broken = false;
    // The files a query leaves out, each with why.
    let mut skipped = Vec::new();
    for (path, bytes) in files {
        let (file, load_error) = load_source(&path, bytes);
        if load_error.is_some() && want == Want::Query {
            skipped.push(format!("{path} does not decode"));
            continue;
        }
        if let Some(d) = load_error {
            broken = true;
            units.push(Unit {
                file,
                parsed: None,
                diagnostics: vec![d],
                synthetic: None,
                example_words: Vec::new(),
                package: 0,
            });
            continue;
        }
        let parsed = parse_file(file.text());
        if !parsed.diagnostics.is_empty() && want == Want::Query {
            skipped.push(format!("{path} does not parse"));
            continue;
        }
        if !parsed.diagnostics.is_empty() {
            broken = true;
            let diagnostics = parsed.diagnostics.clone();
            units.push(Unit {
                file,
                parsed: Some(parsed),
                diagnostics,
                synthetic: None,
                example_words: Vec::new(),
                package: 0,
            });
            continue;
        }
        // Canonical form is validation of the text, not part of the
        // program: only `agl check` reports it (spec section 14).
        let canonical = (cache.as_deref_mut()).is_some_and(|c| c.is_canonical(file.text()));
        let diagnostics = match want {
            Want::Lower(_) | Want::Api | Want::Query => Vec::new(),
            Want::Check if canonical => Vec::new(),
            Want::Check => {
                let judged = fmt::check_file(file.text());
                if let Some(c) = &mut cache {
                    c.judged(file.text(), judged.as_ref().is_ok_and(Vec::is_empty));
                }
                judged.unwrap_or_else(|m| {
                    report.internal.push(format!("{}: {m}", file.name()));
                    Vec::new()
                })
            }
        };
        units.push(Unit {
            file,
            parsed: Some(parsed),
            diagnostics,
            synthetic: None,
            example_words: Vec::new(),
            package: 0,
        });
    }

    // Doc-comment examples are checked once every file parses: a
    // synthetic test unit beside each file that has some.
    let mut example_errors = Vec::new();
    // A query answers from the code, not from its examples.
    if !broken && want != Want::Query {
        (units, example_errors) = doc_examples::add(units);
    }
    let own = units.len();
    let mut members = vec![modules::Member {
        name: manifest
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_default(),
        handles: manifest
            .iter()
            .flat_map(|m| &m.dependencies)
            .map(|d| (d.handle.clone(), handles.get(&d.handle).copied()))
            .collect(),
        dir: String::new(),
        path_unloaded: (manifest.iter().flat_map(|m| &m.dependencies)).any(|d| {
            !matches!(d.source, Some(manifest::DependencySource::Git { .. }))
                && !handles.contains_key(&d.handle)
        }),
    }];
    let mut dirs = Vec::with_capacity(deps.len());
    for dep in deps {
        let package = members.len();
        dirs.push(dep.dir.clone());
        let dir = dep.dir.clone();
        members.push(modules::Member {
            name: dependency_name(&dep.source.manifest),
            handles: dep.handles,
            dir: dep.dir,
            path_unloaded: dep.path_unloaded,
        });
        let mut files = dep.source.files;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut own_units = Vec::with_capacity(files.len());
        for (path, bytes) in files {
            // A loaded dependency checked clean, so each file decodes and
            // parses; one that does not is left out.
            let (file, None) = load_source(&path, bytes) else {
                skipped.push(format!("{dir}/{path} does not decode"));
                continue;
            };
            let parsed = parse_file(file.text());
            if !parsed.diagnostics.is_empty() {
                skipped.push(format!("{dir}/{path} does not parse"));
                continue;
            }
            own_units.push(Unit {
                file,
                parsed: Some(parsed),
                diagnostics: Vec::new(),
                synthetic: None,
                example_words: Vec::new(),
                package,
            });
        }
        // Its doc-comment examples, as in its own check, so an import only
        // they use counts as used. It checked clean: none fails to parse.
        // A query loads a dependency unchecked and answers from its code.
        let base = units.len();
        let own_units = if want == Want::Query {
            own_units
        } else {
            doc_examples::add(own_units).0
        };
        units.extend(own_units.into_iter().map(|mut u| {
            if let Some(s) = &mut u.synthetic {
                s.original += base;
            }
            u
        }));
    }
    old_impl::rewrite(&mut units, &members);
    let mut named = Named::default();
    if let Some(manifest) = &manifest {
        report.limits = manifest.limits.apply(agl_interp::Limits::DEFAULT);
        report.foreign_build = manifest.foreign_build.clone();
    }
    if let (Some(manifest), false) = (&manifest, broken) {
        named = names(
            manifest,
            members,
            grants.as_deref(),
            &mut units,
            How {
                want,
                ask,
                cache: cache.map(|c| (c, manifest_file.text())),
            },
            &mut report.internal,
        );
        manifest_diags.append(&mut named.foreign);
    } else if let (Some(c), Some(_)) = (cache, &grants) {
        // A dependency's own check that ends here costs only its own kept
        // results: were it noted, the root's old ones would pile up.
        c.cut_short();
    }
    if let Some(index) = &mut named.index {
        index.skipped = skipped;
    }

    let dep_units = units.split_off(own.min(units.len()));
    let units = doc_examples::fold(units, example_errors);
    diag::sort(&mut manifest_diags);
    report.files.push(FileReport {
        file: manifest_file,
        diagnostics: manifest_diags,
    });
    for mut u in units {
        diag::sort(&mut u.diagnostics);
        report.files.push(FileReport {
            file: u.file,
            diagnostics: u.diagnostics,
        });
    }
    // Kept, never dropped: the root's program has no business here.
    for mut u in dep_units.into_iter().filter(|u| !u.diagnostics.is_empty()) {
        diag::sort(&mut u.diagnostics);
        let dir = dirs
            .get(u.package.wrapping_sub(1))
            .map_or("", String::as_str);
        report.files.push(FileReport {
            file: SourceFile::new(format!("{dir}/{}", u.file.name()), u.file.text()),
            diagnostics: u.diagnostics,
        });
    }
    Ran {
        report,
        files: named.files,
        program: named.program,
        index: named.index,
        interval: named.interval,
        copies: named.copies,
        safeguards: named.safeguards,
    }
}

/// What [`names`] produces: the products of [`Ran`] that `want` and the
/// [`Ask`] call for, and the diagnostics that belong to the manifest.
#[derive(Default)]
struct Named {
    files: Vec<api::ApiFile>,
    program: Option<agl_ir::Program>,
    index: Option<query::Index>,
    interval: Option<query::interval::Answer>,
    copies: Vec<query::copies::FileCopies>,
    safeguards: Option<oracle::Summary>,
    foreign: Vec<Diagnostic>,
}

/// How [`names`] runs.
struct How<'a> {
    want: Want,
    ask: Ask<'a>,
    /// What earlier runs kept, and the text of the manifest.
    cache: Option<(&'a mut cache::Cache, &'a str)>,
}

/// The `[protect] paths` of a manifest, as written; none when it does not
/// read as one, which a check reports.
pub fn protected_paths(manifest: &[u8]) -> Vec<String> {
    let text = std::str::from_utf8(manifest).unwrap_or_default();
    let (manifest, _) = manifest::read(&SourceFile::new("agl.toml", text));
    manifest.map(|m| m.protect).unwrap_or_default()
}

/// The `[package] name` of a dependency's manifest; empty when it has
/// none, which a loaded dependency always has.
fn dependency_name(manifest: &[u8]) -> String {
    let Ok(text) = std::str::from_utf8(manifest) else {
        return String::new();
    };
    manifest::read(&SourceFile::new("agl.toml", text))
        .0
        .map(|m| m.name)
        .unwrap_or_default()
}

/// The names and type passes over a package whose files all parse. With
/// `Want::Api`, also the interface files; with `Want::Lower`, the program
/// when nothing was reported. Only `Want::Check` judges canonical form.
/// `grants`, when the `[grants]` are judged, holds the grant facts of
/// each dependency they judge. With `Want::Query`, the index `agl query`
/// answers from (design 632); with [`Ask::interval_at`], what `agl query
/// interval` finds there (design 633).
fn names(
    manifest: &manifest::Manifest,
    members: Vec<modules::Member>,
    grants: Option<&[Grant]>,
    units: &mut [Unit],
    how: How<'_>,
    internal: &mut Vec<String>,
) -> Named {
    let How { want, ask, cache } = how;
    let api = want == Want::Api;
    // The unit of the root package with the asked path, and the offset.
    let interval_at = ask.interval_at.and_then(|(path, off)| {
        units
            .iter()
            .position(|u| u.package == 0 && u.synthetic.is_none() && u.file.name() == path)
            .map(|i| (i, off))
    });
    let mut pkg = modules::build(members, units);
    let mut extra: Vec<Vec<Diagnostic>> = units.iter().map(|_| Vec::new()).collect();
    for (i, d) in std::mem::take(&mut pkg.diagnostics) {
        if let Some(v) = extra.get_mut(i) {
            v.push(d);
        }
    }
    let item_tables = items::build(&pkg, units, &mut extra);
    let mut file_imports = imports::resolve(manifest, &pkg, &item_tables, units, &mut extra);
    let std = types::std_sigs::StdSigs::load();
    let relied = relied::build(&pkg, units, &item_tables, &file_imports, &std);
    let deps = deprecate::build(
        &pkg,
        units,
        &item_tables,
        &file_imports,
        &std,
        &relied,
        &mut extra,
    );
    let cx = scope::Context {
        pkg: &pkg,
        tables: &item_tables,
        deps: &deps,
        deepest: pkg.deepest_path(),
    };
    let mut resolved: Vec<Option<scope::Resolved>> = units.iter().map(|_| None).collect();
    for (i, u) in units.iter().enumerate() {
        let (Some(ast), Some(module), Some(imps), Some(out)) = (
            u.ast(),
            pkg.module_of.get(i).copied(),
            file_imports.get_mut(i),
            extra.get_mut(i),
        ) else {
            continue;
        };
        let res = scope::check_file(&ast, i, module, &cx, imps, out);
        if let Some(slot) = resolved.get_mut(i) {
            *slot = Some(res);
        }
    }
    doc_examples::share_imports(units, &mut file_imports);
    let mut env = types::Env {
        pkg: &pkg,
        tables: &item_tables,
        units,
        imports: &file_imports,
        deps: &deps,
        relied: &relied,
        impls: Vec::new(),
        impls_by_key: Default::default(),
        strays: Default::default(),
        inert_ops: Default::default(),
        bound_memo: Default::default(),
        wraps_memo: Default::default(),
        holds_memo: Default::default(),
        refine_memo: Default::default(),
        lacks_memo: Default::default(),
        value_memo: Default::default(),
        json_home: Default::default(),
        api,
        format: want == Want::Check,
        std,
        bad_bounds: Default::default(),
        cyclic: Default::default(),
        endless: Default::default(),
        too_large: Default::default(),
        deep_uses: Default::default(),
        bound_members: Default::default(),
        interval_at,
        copies: ask.copies,
        safeguards: ask.safeguards,
    };
    env.index_impls();
    let refined = types::refine_decl::check(&env, &mut extra);
    env.bad_bounds = refined.bad;
    env.cyclic = refined.cyclic;
    env.endless = refined.endless;
    env.too_large = refined.too_large;
    types::deep_uses::check(&env, &mut extra);
    // A bound lowered before a written type in it was found too deep
    // would keep that type, and name it in full in an E0240. `impls` and
    // `bad_bounds` keep the types they were built with on purpose: no
    // diagnostic reads a too-deep type out of them, so redoing them
    // would change nothing a user sees.
    if !env.deep_uses.borrow().is_empty() {
        env.bound_memo.borrow_mut().clear();
    }
    types::type_bounds(&mut env, &resolved, &refined.untyped, &mut extra);
    let mut manifest_diags = Vec::new();
    foreign::check(&env, manifest, grants, &mut extra, &mut manifest_diags);
    // Only written `law` blocks ask for `Data`: the operator table's prose
    // laws put no bound on an implementing type (decision GN-18).
    let mut laws = Vec::new();
    let mut reach = vec![Vec::new(); units.len()];
    let mut facts: Vec<types::Facts> = units.iter().map(|_| types::Facts::default()).collect();
    let mut kept =
        cache.map(|(cache, manifest)| cache::TypePass::new(cache, manifest, &env, env.units));
    for (i, res) in resolved.iter().enumerate() {
        if let (Some(res), Some(out)) = (res, extra.get_mut(i)) {
            let (l, r, f) = type_file(&env, i, res, out, kept.as_mut());
            laws.extend(l);
            if let Some(slot) = reach.get_mut(i) {
                *slot = r;
            }
            if let Some(slot) = facts.get_mut(i) {
                *slot = f;
            }
        }
    }
    let bad_clauses = types::invariant::settle(&env, &facts, &mut extra);
    let interval = interval_at.and_then(|(i, _)| facts.get_mut(i)?.interval.take());
    let copies = if ask.copies {
        (units.iter().zip(&facts).enumerate())
            .map(|(i, (u, f))| query::copies::FileCopies {
                own: u.package == 0
                    && u.synthetic.is_none()
                    && pkg.kind.get(i) == Some(&modules::FileKind::Shipped),
                reported: (f.item_changes.iter())
                    .map(|s| (u.file.line_col(s.start), u.file.line_col(s.end)))
                    .collect(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let safeguards = ask.safeguards.then(|| {
        oracle::summary(&oracle::Input {
            pkg: &pkg,
            units,
            resolved: &resolved,
            facts: &facts,
            env: &env,
        })
    });
    #[cfg(test)]
    tests::API_ONLY.with(|c| {
        let mut kinds: Vec<String> = reach
            .iter()
            .flatten()
            .filter(|(_, r)| r.api_only())
            .map(|(_, r)| {
                format!("{r:?}")
                    .split('(')
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        kinds.sort();
        kinds.dedup();
        c.replace(kinds);
    });
    types::consts::check(&env, &reach, &mut extra);
    let grown = types::inst_cycle::check_types(&env, env.units, &mut extra);
    types::inst_cycle::check(&env, env.units, &facts, &grown, &mut extra);
    types::noalloc_instances(&env, &facts, &bad_clauses, &mut extra);
    let graph = api.then(|| {
        api::graph::build(
            &env,
            env.units,
            &reach,
            &facts,
            !manifest.dependencies.is_empty(),
            manifest
                .foreign
                .iter()
                .flatten()
                .any(|g| *g != manifest.name),
        )
    });
    types::law_data(&env, &laws, &mut extra);
    imports::finish(&pkg, &item_tables, units, &file_imports, &mut extra);
    test_fns::check(&pkg, &item_tables, units, &relied, &resolved, &mut extra);
    test_fns::benches(&pkg, units, &mut extra);
    if !pkg.members.iter().any(|m| m.path_unloaded) {
        types::notrap_unknowns(units, &facts, &mut extra);
    }
    types::methods::settle(&env, &mut extra);
    let index = (want == Want::Query).then(|| {
        query::build(&query::Input {
            resolved: &resolved,
            facts: &facts,
            env: &env,
        })
    });
    let clean = units.iter().all(|u| u.diagnostics.is_empty())
        && extra.iter().all(Vec::is_empty)
        && want != Want::Query;
    // Constants are evaluated at compile time (E0261, E0262, and an
    // E0260 the static pass cannot follow), which needs the lowered program: only a package that
    // is otherwise clean gets that far (decision TL-5).
    let lowered = |checks| {
        let (mut program, decls) = lower::program(&lower::Input {
            pkg: &pkg,
            units,
            resolved: &resolved,
            facts: &facts,
            env: &env,
            tests: matches!(want, Want::Lower(_)),
            checks,
        });
        // A dependency's file is named as the root's report names it.
        for (name, u) in program.files.iter_mut().zip(units.iter()) {
            match pkg.members.get(u.package) {
                Some(m) if u.package != 0 => *name = format!("{}/{name}", m.dir),
                _ => {}
            }
        }
        (program, decls)
    };
    let program = clean.then(|| {
        let (program, decls) = lowered(Checks::All);
        #[cfg(test)]
        tests::LAW_TESTS.with(|c| c.set(program.law_tests.len()));
        let limits = manifest.limits.apply(agl_interp::Limits::COMPILE_TIME);
        consts_eval::check(&program, &decls, units, limits, &mut extra, internal);
        program
    });
    // They are judged with every clause, whatever the program will check
    // (design 956): what `agl check` rejects a release rejects too.
    let program = match want {
        Want::Lower(Checks::All) => program,
        Want::Lower(checks) => program.map(|_| lowered(checks).0),
        Want::Check | Want::Api | Want::Query => None,
    };
    // The `wire` block's types (design 167): from a second lowering, of
    // shipped code only.
    let wire = if api && clean {
        let roots = lower::json_roots(&lower::Input {
            pkg: &pkg,
            units,
            resolved: &resolved,
            facts: &facts,
            env: &env,
            tests: false,
            checks: Checks::All,
        });
        api::wire::reached(&env, &roots)
    } else {
        std::collections::BTreeMap::new()
    };
    for (u, d) in units.iter_mut().zip(extra) {
        u.diagnostics.extend(d);
    }
    let files = graph
        .map(|g| api::render(&pkg, units, &file_imports, &g, &wire, &deps, internal))
        .unwrap_or_default();
    Named {
        files,
        program,
        index,
        interval,
        copies,
        safeguards,
        foreign: manifest_diags,
    }
}

/// Types unit `i`, or takes what an earlier run kept of it. A result
/// stands only for a file no pass has reported anything in so far, this
/// one included; the passes after it run on it either way.
fn type_file(
    env: &types::Env<'_>,
    i: usize,
    res: &scope::Resolved,
    out: &mut Vec<Diagnostic>,
    kept: Option<&mut cache::TypePass<'_>>,
) -> types::FileTypes {
    let (Some(kept), Some(u)) = (kept, env.units.get(i)) else {
        return types::check_file(env, i, res, out);
    };
    let key = kept.key(i, u.file.text());
    let silent = out.is_empty();
    if silent && let Some(typed) = kept.kept(key) {
        return typed;
    }
    let typed = types::check_file(env, i, res, out);
    kept.typed(key, (silent && out.is_empty()).then_some(&typed));
    typed
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &[u8] = b"[package]\nname = \"app\"\n";

    /// The `contract-allocation-forbidden` reports for `boxed(c)` calling
    /// `f0(c)`, where marked generic `f0` .. `f{last}` call each the next
    /// and only `f{last}` builds an `Option<T>`.
    fn noalloc_chain_reports(last: usize) -> usize {
        let mut src = String::from(
            "module app\n\npub type Chain = { value: Int, next: Option<Chain> }\n\n\
             @noalloc\npub fn boxed(c: Chain) -> Bool {\n  f0(c)\n}\n",
        );
        for i in 0..last {
            let next = i + 1;
            src.push_str(&format!(
                "\n@noalloc\npub fn f{i}<T>(x: T) -> Bool {{\n  f{next}(x)\n}}\n"
            ));
        }
        src.push_str(&format!(
            "\n@noalloc\npub fn f{last}<T>(x: T) -> Bool {{\n  Some(x).is_some()\n}}\n"
        ));
        noalloc_codes(&src)
            .iter()
            .filter(|c| *c == "contract-allocation-forbidden")
            .count()
    }

    /// The codes `src`, as `src/main.agl` of package `app`, is reported
    /// with.
    fn noalloc_codes(src: &str) -> Vec<String> {
        check_package(PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        })
        .files
        .iter()
        .flat_map(|f| f.diagnostics.iter())
        .map(|d| d.code.to_string())
        .collect()
    }

    /// How many `contract-allocation-forbidden` reports `body`, after a
    /// `Chain`, a `P<A, B>` and a marked `wrap<T>`, gets.
    fn noalloc_reports(body: &str) -> usize {
        let src = format!(
            "module app\n\npub type Chain = {{ value: Int, next: Option<Chain> }}\n\n\
             pub type P<A, B> = {{ a: A, b: B }}\n\n\
             @noalloc\npub fn wrap<T>(x: T) -> Option<T> {{\n  Some(x)\n}}\n{body}"
        );
        noalloc_codes(&src)
            .iter()
            .filter(|c| *c == "contract-allocation-forbidden")
            .count()
    }

    /// Design 842 (NA-18): a generic instance is judged through the
    /// marked generic functions it reaches, 32 deep; past that, accepted.
    #[test]
    fn a_noalloc_instance_is_followed_32_functions_deep() {
        assert_eq!(noalloc_chain_reports(31), 1);
        assert_eq!(noalloc_chain_reports(32), 0);
    }

    /// Design 842: type arguments that double at each of 40 marked
    /// functions are charged by their nodes, so the walk stops early
    /// rather than building types of 2^40 nodes.
    #[test]
    fn a_noalloc_instance_of_doubling_type_arguments_finishes() {
        let mut body = String::from("\n@noalloc\npub fn boxed(c: Chain) -> Bool {\n  f0(c)\n}\n");
        for i in 0..40 {
            let next = i + 1;
            body.push_str(&format!(
                "\n@noalloc\npub fn f{i}<T>(x: T) -> Bool {{\n  f{next}(P(a: x, b: x))\n}}\n"
            ));
        }
        body.push_str("\n@noalloc\npub fn f40<T>(x: T) -> Bool {\n  wrap(x).is_some()\n}\n");
        let started = std::time::Instant::now();
        assert_eq!(noalloc_reports(&body), 0);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// Design 842: a function reached again under the same type arguments
    /// is not walked again, so 2^15 paths through `g0` .. `g14` cost 15
    /// functions and the walk still reaches `wrap`.
    #[test]
    fn a_noalloc_instance_walks_each_function_once_per_type_arguments() {
        let mut body = String::from(
            "\n@noalloc\npub fn boxed(c: Chain) -> Bool {\n  top(c)\n}\n\n\
             @noalloc\npub fn top<T>(x: T) -> Bool {\n  g0(x) && wrap(x).is_some()\n}\n",
        );
        for i in 0..14 {
            let next = i + 1;
            body.push_str(&format!(
                "\n@noalloc\npub fn g{i}<T>(x: T) -> Bool {{\n  g{next}(x) && g{next}(x)\n}}\n"
            ));
        }
        body.push_str("\n@noalloc\npub fn g14<T>(x: T) -> Bool {\n  true\n}\n");
        assert_eq!(noalloc_reports(&body), 1);
    }

    /// Design 842: a cycle that comes back with its type arguments swapped
    /// is followed until they repeat, so `g` passing `f`'s `B` as its `A`
    /// is seen to build an `Option<Chain>`.
    #[test]
    fn a_noalloc_instance_follows_a_cycle_that_swaps_type_arguments() {
        let body = "\n@noalloc\npub fn top(c: Chain) -> Bool {\n  f(1, c, 1)\n}\n\n\
             @noalloc\npub fn f<A, B>(a: A, b: B, n: Int) -> Bool {\n  \
             if n == 0 { Some(a).is_some() } else { g(b, a, n - 1) }\n}\n\n\
             @noalloc\npub fn g<A, B>(a: A, b: B, n: Int) -> Bool {\n  f(a, b, n)\n}\n";
        assert_eq!(noalloc_reports(body), 1);
    }

    /// Design 842: past 4,096 nodes of type arguments passed on,
    /// the walk stops and the instance is accepted; short of it, the build
    /// in `wrap` is reported.
    #[test]
    fn a_noalloc_instance_walk_stops_past_its_node_budget() {
        let fan = |n: usize| {
            let calls: String = (0..n)
                .map(|i| format!("k{i}(P(a: P(a: x, b: x), b: P(a: x, b: x))) && "))
                .collect();
            let mut body = format!(
                "\n@noalloc\npub fn boxed(c: Chain) -> Bool {{\n  top(c)\n}}\n\n\
                 @noalloc\npub fn top<T>(x: T) -> Bool {{\n  {calls}wrap(x).is_some()\n}}\n"
            );
            for i in 0..n {
                body.push_str(&format!(
                    "\n@noalloc\npub fn k{i}<T>(x: T) -> Bool {{\n  true\n}}\n"
                ));
            }
            noalloc_reports(&body)
        };
        assert_eq!(fan(10), 1);
        assert_eq!(fan(600), 0);
    }

    /// Design 842: a call whose type arguments hold an unresolved type,
    /// which has its own diagnostic, is not judged.
    #[test]
    fn a_noalloc_instance_with_an_unresolved_type_argument_is_not_judged() {
        let src = "module app\n\npub type Rec<T> = { v: T, next: Option<Rec<T>> }\n\n\
             @noalloc\npub fn wrap<T>(x: T) -> Option<T> {\n  Some(x)\n}\n\n\
             @noalloc\npub fn bad(r: Rec<Nope>) -> Bool {\n  wrap(r).is_some()\n}\n";
        let codes = noalloc_codes(src);
        assert!(!codes.is_empty(), "the unresolved type is reported");
        assert!(
            !codes.iter().any(|c| c == "contract-allocation-forbidden"),
            "{codes:?}"
        );
    }

    thread_local! {
        /// The kinds of api-only reach site the last run's type pass
        /// recorded, sorted.
        pub(super) static API_ONLY: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
        /// How many law tests the last run's lowering made.
        pub(super) static LAW_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Design 167: a codec root whose codec is not built (`Small`'s check
    /// does not run, its bound being no constant lowering folds) still
    /// puts every part on the wire.
    #[test]
    fn an_unbuilt_codec_still_lists_its_parts() {
        let src = b"module app\n\nimport std.json\n\nfn lim() -> Int { 10 }\n\nlet top: Int = lim()\n\ntype Small = Int in 0..=top\n\ntype Secret = { k: Int }\n\ntype Rec = { s: Small, x: Secret }\n\npub fn load(text: String) -> Bool {\n  json.decode<Rec>(text).is_ok()\n}\n";
        let (report, files) = api_package(PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.to_vec())],
        });
        assert!(report.internal.is_empty(), "{:?}", report.internal);
        let text = files.and_then(|f| f.into_iter().next()).map(|f| f.text);
        let wire = text
            .as_deref()
            .and_then(|t| t.split_once("\nwire\n"))
            .map(|(_, w)| w);
        assert_eq!(
            wire,
            Some(
                "\ntype Rec = { s: Small, x: Secret }\n\ntype Secret = { k: Int }\n\ntype Small = Int in 0..=top\n"
            )
        );
    }

    /// Design 466 (#467): law tests are lowered for `agl test` only, not
    /// for the constant evaluation of `agl check`.
    #[test]
    fn only_a_test_run_lowers_law_tests() {
        let src = b"module app\n\npub interface Sized {\n  fn size(self) -> Int\n\n  law never_negative(a: Self) {\n    a.size() >= 0\n  }\n}\n\npub type Up = { n: Int }\n\npub fn Up.size(self) -> Int { 0 }\n\nimpl Sized for Up\n";
        let source = || PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.to_vec())],
        };
        LAW_TESTS.with(|c| c.set(usize::MAX));
        let report = check_package(source());
        assert!(report.files.iter().all(|f| f.diagnostics.is_empty()));
        assert_eq!(LAW_TESTS.with(std::cell::Cell::get), 0);
        let (_, program) = lower_package(source());
        assert_eq!(program.map(|p| p.law_tests.len()), Some(1));
        assert_eq!(LAW_TESTS.with(std::cell::Cell::get), 1);
    }

    /// Spec section 14: canonical form is reported by the check alone; a
    /// lowering neither reports nor stops on a `format` diagnostic.
    #[test]
    fn only_the_check_judges_canonical_form() {
        let src = b"module app\n\nfn f(n:Int)->Int { Int(n) }\n";
        let source = || PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.to_vec())],
        };
        let mut checked: Vec<_> = check_package(source())
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .collect();
        checked.sort_unstable();
        assert_eq!(
            checked,
            ["format-conversion-redundant", "format-file-not-canonical"]
        );
        let (report, program) = lower_package(source());
        assert!(report.is_clean(), "{report:?}");
        assert!(program.is_some());
        let (report, files) = api_package(source());
        assert!(report.is_clean(), "{report:?}");
        assert!(files.is_some_and(|f| !f.is_empty()));
    }

    /// D-62: the `format-return-redundant` fix, applied once and alone,
    /// leaves the file canonical: an atom `fn` body goes on one line, as
    /// the formatter prints it (F-3), and any other keeps its lines.
    #[test]
    fn the_return_fix_alone_leaves_canonical_layout() {
        let src = "module app\n\ntype User = { n: Int }\n\nfn User.kind(self) -> String {\n  return \"user\"\n}\n\nfn zero() -> Int {\n  return 0\n}\n\nfn one() -> Int {\n  return ((1))\n}\n\nfn double(n: Int) -> Int {\n  return n * 2\n}\n\nfn kept() -> Int {\n  // why\n  return 0\n}\n\nfn main() {\n  let _ = User(1).kind()\n  let _ = zero() + one() + double(1) + kept()\n}\n";
        let report = check_package(PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let mut edits: Vec<_> = report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            // `return ((1))` has redundant parentheses too: the layout fix's.
            .filter(|d| d.code == "format-return-redundant")
            .flat_map(|d| d.fixes.iter().flat_map(|f| f.edits.clone()))
            .collect();
        assert_eq!(edits.len(), 5);
        edits.sort_by_key(|e| std::cmp::Reverse(e.span.start));
        let mut fixed = src.to_string();
        for e in edits {
            fixed.replace_range(e.span.start as usize..e.span.end as usize, &e.replace);
        }
        assert_eq!(agl_syntax::fmt::check_file(&fixed), Ok(vec![]), "{fixed}");
        assert!(fixed.contains("fn zero() -> Int { 0 }\n"), "{fixed}");
        assert!(fixed.contains("fn one() -> Int { 1 }\n"), "{fixed}");
        assert!(fixed.contains("String { \"user\" }\n"), "{fixed}");
    }

    /// A lowering never produces a `format` diagnostic, so none stands in
    /// for a later one: a redundant conversion as a block's tail does not
    /// hide the missing `return` (spec section 14).
    #[test]
    fn a_lowering_reports_what_a_format_spelling_would_hide() {
        let source = |src: &[u8]| PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.to_vec())],
        };
        let missing = b"module app\n\nfn f(n: Int) -> Int {\n  let _ = n\n  Int(n)\n}\n";
        let (report, program) = lower_package(source(missing));
        let codes: Vec<_> = report
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .collect();
        assert_eq!(codes, ["call-return-missing"]);
        assert!(program.is_none());
        let literal = b"module app\n\nfn f() -> Int8 {\n  let y = Int8(-5)\n  return y\n}\n";
        let (report, program) = lower_package(source(literal));
        assert!(report.is_clean(), "{report:?}");
        assert!(program.is_some());
        let checked: Vec<_> = check_package(source(literal))
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .collect();
        assert_eq!(checked, ["format-literal-conversion-redundant"]);
    }

    /// Design 350: the report hands the `[foreign]` table on for the build.
    #[test]
    fn report_carries_the_foreign_build_table() {
        let manifest =
            b"[package]\nname = \"app\"\n\n[foreign]\nsources = [\"c/a.c\"]\nlink = [\"z\"]\n";
        let report = check_package(PackageSource {
            manifest: manifest.to_vec(),
            files: vec![("src/main.agl".to_string(), b"module app\n".to_vec())],
        });
        assert_eq!(
            report.foreign_build,
            ForeignBuild {
                sources: vec!["c/a.c".into()],
                link: vec!["z".into()],
            }
        );
    }

    /// Design 069 (#88): only `agl api` records the reach sites only it
    /// reads, every kind of them.
    #[test]
    fn only_api_records_api_reach() {
        let manifest = b"[package]\nname = \"app\"\n\n[dependencies]\nplain = { path = \"../plain\" }\n\n[grants]\nforeign = [\"app\"]\n";
        let src = b"module app\n\nimport std.rand\nimport std.stream\nimport plain.text\n\npub foreign resource type Stream = \"free_stream\"\n\npub type Money = { cents: Int }\n\npub fn Money.cmp(self, other: Money) -> Ordering {\n  self.cents.cmp(other.cents)\n}\n\nimpl Ord for Money\n\npub fn less(a: Money; b: Money) -> Bool {\n  a < b\n}\n\npub fn ranked(xs: List<Money>) -> List<Money> {\n  xs.sort()\n}\n\npub fn least<T: Ord>(a: T; b: T) -> Bool {\n  a < b\n}\n\npub fn roll(r: Rand; low: Int, high: Int) -> Int {\n  rand.Secure.from(r).int(low: low, high: high)\n}\n\npub fn roll_low(r: Rand) -> Int {\n  rand.Secure.from(r).int(low: 1, high: 2)\n}\n\npub fn drop_it(s: take Stream) {}\n\npub fn eat(r: take stream.Reader<stream.Boxed>) {}\n\npub fn trimmed(s: String) -> String {\n  text.trim(s)\n}\n\npub fn trimmer() -> fn(String) -> String {\n  text.trim\n}\n";
        let source = || PackageSource {
            manifest: manifest.to_vec(),
            files: vec![("src/main.agl".to_string(), src.to_vec())],
        };
        let report = check_package(source());
        let diags: Vec<_> = report
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .collect();
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(API_ONLY.with(|c| c.borrow().clone()), Vec::<String>::new());
        let (_, files) = api_package(source());
        assert!(files.is_some());
        // Every api-only kind is recorded under `agl api`, so each gate
        // above is exercised.
        assert_eq!(
            API_ONLY.with(|c| c.borrow().clone()),
            [
                "Dependency",
                "Dispatch",
                "Foreign",
                "Hub",
                "MaybeForeign",
                "Open",
                "Proved",
                "StdContract",
                "TakenDependency",
            ]
        );
    }

    fn codes(src: PackageSource) -> Vec<(String, &'static str)> {
        let report = check_package(src);
        assert!(report.internal.is_empty(), "{:?}", report.internal);
        report
            .files
            .iter()
            .flat_map(|r| {
                r.diagnostics
                    .iter()
                    .map(|d| (r.file.name().to_string(), d.code))
            })
            .collect()
    }

    fn one(manifest: &[u8], files: &[(&str, &[u8])]) -> Vec<(String, &'static str)> {
        codes(PackageSource {
            manifest: manifest.to_vec(),
            files: files
                .iter()
                .map(|(p, b)| (p.to_string(), b.to_vec()))
                .collect(),
        })
    }

    /// `agl fix` leaves an old block whose method would repeat one of a
    /// base, so its view of the std and built-in methods is the check's.
    #[test]
    fn the_rewrite_and_the_check_agree_on_the_methods_of_a_base() {
        let std = types::StdSigs::load();
        let bases = [
            ("Int", "Int in 0..=9"),
            ("Natural", "Natural in 0..=9"),
            ("Byte", "Byte in 0..=9"),
            ("Float", "Float in 0.0..=9.0"),
            ("String", "String len 1..=9"),
            ("Bytes", "Bytes len 1..=9"),
            ("List", "List<Int> len 1..=9"),
        ];
        let names = [
            "cmp",
            "show",
            "add",
            "sub",
            "mul",
            "abs",
            "min",
            "len",
            "sort",
            "parse",
            "sqrt",
            "upper",
            "get",
            "from",
            "fresh",
            "to_json",
            "bit_or",
            "checked_div",
        ];
        for (base, refined) in bases {
            for name in names {
                let src = format!(
                    "module app\n\ntype R = {refined}\n\nfn R.{name}(self) -> Int {{ 0 }}\n"
                );
                let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
                let reported = got.iter().any(|(_, c)| *c == "type-method-duplicate");
                let known = types::std_method_level(&std, None, base, name).is_some();
                assert_eq!(reported, known, "{base}.{name}: {got:?}");
            }
        }
    }

    fn pair(file: &str, code: &'static str) -> (String, &'static str) {
        (file.to_string(), code)
    }

    /// Design 520: a bound lowered before the use-site depth pass keeps a
    /// written type the pass finds too deep unless the memo is cleared;
    /// the E0240 then names the type that E0254 already reports.
    #[test]
    fn a_bound_names_a_too_deep_type_as_unknown() {
        let deep = format!("{}Int{}", "W<".repeat(130), ">".repeat(130));
        let src = format!(
            "module app\n\ntype W<T> = T in ..\n\ninterface Box<U> {{\n  fn get(self) -> U\n}}\n\nfn W<T: Box<{deep}>>.describe(self) -> String {{ \"x\" }}\n\nfn use_it(w: W<Int>) -> String {{\n  w.describe()\n}}\n"
        );
        let report = check_package(PackageSource {
            manifest: MANIFEST.to_vec(),
            files: vec![("src/main.agl".to_string(), src.into_bytes())],
        });
        let diags: Vec<_> = report.files.iter().flat_map(|f| &f.diagnostics).collect();
        let e0254 = diags
            .iter()
            .filter(|d| d.code == "type-refinement-chain-excessive")
            .count();
        assert_eq!(e0254, 1, "{diags:?}");
        let e0240: Vec<_> = diags
            .iter()
            .filter(|d| d.code == "type-bound-not-satisfied")
            .collect();
        assert_eq!(e0240.len(), 1, "{diags:?}");
        assert!(
            e0240[0].message.contains("`Box<W<_>>`"),
            "{}",
            e0240[0].message
        );
    }

    /// Decision MC-4: parentheses in a place are transparent. `agl fmt`
    /// removes them, so no conformance case can hold them; E0010 says so.
    #[test]
    fn parenthesised_places_are_transparent() {
        let src = b"module app\n\ntype C = { n: Int }\n\nfn C.bump(mut self) {\n  self.n = self.n + 1\n}\n\nfn grow(c: mut C) -> Int { c.n }\n\nfn ok() -> Int {\n  var v = C(0)\n  (v).bump()\n  return grow(mut (v))\n}\n\nfn bad() -> Int {\n  let k = C(0)\n  (k).bump()\n  return grow(mut (k))\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", &src[..])]);
        let e0400 = got
            .iter()
            .filter(|(_, c)| matches!(*c, "name-binding-immutable" | "name-temporary-immutable"))
            .count();
        assert_eq!(e0400, 2, "{got:?}");
        assert!(
            got.iter().all(|(_, c)| matches!(
                *c,
                "name-binding-immutable" | "name-temporary-immutable"
            ) || c.starts_with("format-")),
            "{got:?}"
        );
    }

    /// Decision SQ-5: a parenthesised operand still asks for no SQL, so
    /// `s == (name)` is E0200, not E0910. `agl fmt` removes the
    /// parentheses, so no conformance case can hold them.
    #[test]
    fn parenthesised_operands_ask_for_no_sql() {
        let src = b"module app\n\nimport std.sql\n\nfn f(s: sql.Statement, name: String) -> Bool {\n  s == (name)\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", &src[..])]);
        assert!(
            got.iter()
                .any(|(_, c)| agl_syntax::codes::TYPE_MISMATCH.contains(c)),
            "{got:?}"
        );
        assert!(
            got.iter()
                .all(|(_, c)| agl_syntax::codes::TYPE_MISMATCH.contains(c)
                    || c.starts_with("format-")),
            "{got:?}"
        );
    }

    /// `x = (a.recv(io)) => …` is a channel arm: parentheses are looked
    /// through (decision SEL-1). `agl fmt` removes them, so no conformance
    /// case can hold them.
    #[test]
    fn parenthesised_select_arm_is_a_channel_op() {
        let src = b"module app\n\nfn f(io: Io, a: Receiver<Int>) -> Result<Int, Cancelled> {\n  let n = select {\n    x = (a.recv(io)) => x.or(0),\n  }?\n  return Ok(n)\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", &src[..])]);
        assert!(got.iter().all(|(_, c)| c.starts_with("format-")), "{got:?}");
        let src = b"module app\n\nfn f(io: Io, a: Receiver<Int>) -> Result<Int, Cancelled> {\n  let n = select {\n    x = (a.recv(io)) => x + 1,\n  }?\n  return Ok(n)\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", &src[..])]);
        assert!(
            got.iter()
                .any(|(_, c)| agl_syntax::codes::TYPE_MISMATCH.contains(c)),
            "{got:?}"
        );
        assert!(
            got.iter().all(|(_, c)| *c != "select-arm-invalid"),
            "{got:?}"
        );
        // `?` abandons the no-arm path through parentheses too (SEL-7).
        let src = b"module app\n\nimport std.fs\nimport std.stream\n\nfn f(io: Io, files: Fs, a: Receiver<Int>) -> Result<Int, fs.Error | stream.Error | Cancelled> {\n  let out = files.create(\"a.txt\")?\n  let n = (select {\n    x = a.recv(io) => {\n      out.finish()?\n      x.or(0)\n    },\n  })?\n  return Ok(n)\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", &src[..])]);
        assert!(got.iter().all(|(_, c)| c.starts_with("format-")), "{got:?}");
    }

    #[test]
    fn odd_manifests_give_one_e0940() {
        for m in [
            &b""[..],
            b"[package",
            b"package = 3",
            b"[package]\nname = 3\n",
            b"[package]\nname = \"std\"\n",
            b"[package]\nname = \"My-App\"\n",
            b"\xff\xfe",
        ] {
            let got = one(m, &[("src/main.agl", b"module app\n")]);
            let manifest: Vec<_> = got.iter().filter(|(f, _)| f == "agl.toml").collect();
            assert_eq!(manifest.len(), 1, "{m:?}: {got:?}");
            assert!(got.iter().all(|(f, _)| f == "agl.toml"), "{m:?}: {got:?}");
        }
    }

    #[test]
    fn odd_sources_do_not_reach_the_names_pass() {
        assert_eq!(
            one(MANIFEST, &[("src/main.agl", b"\xff")]),
            vec![pair("src/main.agl", "lex-encoding-invalid")]
        );
        let empty = one(MANIFEST, &[("src/main.agl", b"")]);
        assert_eq!(empty.len(), 1, "{empty:?}");
        assert!(one(MANIFEST, &[]).is_empty());
    }

    #[test]
    fn deep_expressions_and_types_do_not_overflow() {
        // Operator and postfix chains open no parser region, so the type
        // pass must not recurse over them; nested types are bounded too.
        let chain = vec!["x"; 20_000].join(" + ");
        let mut nest = String::from("  let a = Some(x)\n");
        for i in 0..500 {
            let prev = if i == 0 {
                "a".to_string()
            } else {
                format!("a{}", i - 1)
            };
            nest.push_str(&format!("  let a{i} = Some({prev})\n"));
        }
        let src = format!(
            "module app\n\nfn f(x: Int) -> Int {{\n  {chain}\n}}\n\nfn g(x: Int) -> Option<Int> {{\n{nest}  let _ = a499\n  return Some(x)\n}}\n"
        );
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        assert!(
            got.iter()
                .all(|(_, c)| c.starts_with("format-") || *c == "name-binding-unused"),
            "{got:?}"
        );
    }

    #[test]
    fn long_chains_and_lists_type_without_cascades() {
        // An `else if` chain, a field chain and a 20,000-element list of
        // literals: each must type in one pass, the list's literals joined
        // in O(n log n), with one E0201 for the one literal out of range.
        let mut chain = String::from("  if n == 0 {\n    0\n  }");
        for i in 1..2_000 {
            chain.push_str(&format!(" else if n == {i} {{\n    {i}\n  }}"));
        }
        chain.push_str(" else {\n    1\n  }");
        let fields = vec!["next"; 5_000].join(".");
        let mut items = vec!["1"; 20_000];
        items.push("300");
        let src = format!(
            "module app\n\ntype Node = {{ next: Node, value: Int }}\n\nfn f(n: Int) -> Int {{\n{chain}\n}}\n\nfn g(n: Node) -> Int {{\n  n.{fields}.value\n}}\n\nfn h() -> List<Int8> {{\n  [{}]\n}}\n",
            items.join(", ")
        );
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        let types: Vec<_> = got
            .iter()
            .filter(|(_, c)| !c.starts_with("format-"))
            .collect();
        assert_eq!(
            types,
            vec![&pair("src/main.agl", "type-literal-unrepresentable")],
            "{got:?}"
        );
    }

    #[test]
    fn call_chains_with_nested_changes_check_without_quadratic_cost() {
        // E0410 walks only the narrower positions of each call, a change
        // site it reports leaves the index, and the uses it quiets are kept
        // as merged spans (design 030). A 32,000-level receiver chain
        // changing a new variable at every level, the same chain on one
        // variable (an E0410 per level), and a nest with two arguments per
        // level must all check without error. The size is held down only
        // by the debug build's speed; `receiver_chains_check_in_linear_time`
        // checks the cost per level (#114).
        let n = 32_000;
        let vars: String = (0..n).map(|i| format!("  var a{i} = T(0)\n")).collect();
        let distinct: String = (0..n).map(|i| format!(".f(bump(mut a{i}))")).collect();
        let same = ".f(bump(mut a0))".repeat(n);
        // The parser caps nesting at 256 levels (E0059).
        let nest = (1..200).fold("bump(mut a0)".to_string(), |acc, i| {
            format!("g({acc}, b: bump(mut a{i}))")
        });
        let src = format!(
            "module app\n\ntype T = {{ n: Int }}\n\nfn T.f(self, k: Int) -> T {{\n  T(self.n + k)\n}}\n\nfn bump(t: mut T) -> Int {{\n  t.n = t.n + 1\n  return t.n\n}}\n\nfn g(a: Int; b: Int) -> Int {{\n  a + b\n}}\n\nfn h() -> Int {{\n  let t = T(0)\n{vars}  let u = t{distinct}\n  let w = t{same}\n  return u.n + w.n + {nest}\n}}\n"
        );
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        let overlaps = got
            .iter()
            .filter(|(_, c)| *c == "call-arguments-overlapping")
            .count();
        // E0010: the generated source is not formatted.
        assert!(
            got.iter()
                .all(|(_, c)| c.starts_with("format-") || *c == "call-arguments-overlapping"),
            "{got:?}"
        );
        assert_eq!(overlaps, n - 1);
    }

    #[test]
    fn receiver_chains_check_in_linear_time() {
        // A receiver chain opens a frame per level, and each level's
        // receiver holds every level before it (#114). Checking eight
        // times the levels must cost about eight times as much: a scan of
        // the open frames or of the receiver's names per level made it
        // sixty-four. Both chains: one passing a variable by read, and one
        // with an E0410 per level. The best of two runs is taken, and the
        // bound leaves room for a loaded machine.
        let src = |n: usize| {
            let read = ".f(bump(a))".repeat(n);
            let same = ".f(grow(mut c))".repeat(n);
            format!(
                "module app\n\ntype T = {{ n: Int }}\n\nfn T.f(self, k: Int) -> T {{\n  T(self.n + k)\n}}\n\nfn bump(t: T) -> Int {{\n  t.n\n}}\n\nfn grow(t: mut T) -> Int {{\n  t.n = t.n + 1\n  return t.n\n}}\n\nfn h() -> Int {{\n  let a = T(0)\n  var c = T(0)\n  let u = a{read}\n  let w = c{same}\n  return u.n + w.n\n}}\n"
            )
        };
        let time = |n: usize| {
            let s = src(n);
            (0..2)
                .map(|_| {
                    let at = std::time::Instant::now();
                    let got = one(MANIFEST, &[("src/main.agl", s.as_bytes())]);
                    let took = at.elapsed();
                    let overlaps = got
                        .iter()
                        .filter(|(_, c)| *c == "call-arguments-overlapping")
                        .count();
                    assert!(
                        got.iter()
                            .all(|(_, c)| c.starts_with("format-")
                                || *c == "call-arguments-overlapping"),
                        "{got:?}"
                    );
                    assert_eq!(overlaps, n, "{n} levels");
                    took
                })
                .min()
                .unwrap_or_default()
        };
        let small = time(4_000);
        let big = time(32_000);
        assert!(
            big < small * 24,
            "4,000 levels took {small:?}, 32,000 took {big:?}"
        );
    }

    /// The best of two checks of `src(n)`, which must report only E0010
    /// (the generated source is not formatted).
    fn best_clean_time(src: &dyn Fn(usize) -> String, n: usize) -> std::time::Duration {
        let s = src(n);
        (0..2)
            .map(|_| {
                let at = std::time::Instant::now();
                let got = one(MANIFEST, &[("src/main.agl", s.as_bytes())]);
                let took = at.elapsed();
                assert!(got.iter().all(|(_, c)| c.starts_with("format-")), "{got:?}");
                took
            })
            .min()
            .unwrap_or_default()
    }

    #[test]
    fn else_if_chain_argument_checks_in_linear_time() {
        // Whether a call's argument is deferred walks each `if` of an
        // `else if` chain once (decision RC-8k): eight times the branches
        // cost about eight times as much, not sixty-four.
        let src = |n: usize| {
            let chain: String = (2..n).map(|i| format!(" else if c {{ [{i}] }}")).collect();
            format!(
                "module app\n\nfn spread<T>(x: T, xs: List<T>) -> List<T> {{ xs }}\n\nfn main(; c: Bool) -> Int {{\n  let xs = spread(1, if c {{ [1] }}{chain} else {{ [0] }})\n  return xs.len()\n}}\n"
            )
        };
        let small = best_clean_time(&src, 1_500);
        let big = best_clean_time(&src, 12_000);
        assert!(
            big < small * 24,
            "1,500 branches took {small:?}, 12,000 took {big:?}"
        );
    }

    #[test]
    fn statements_after_pending_literals_check_in_linear_time() {
        // A statement's end defaults only the literals pending since its
        // frame opened (decision RC-8j), not every literal still open in
        // an earlier argument: eight times the size costs about eight
        // times as much, not sixty-four.
        let src = |n: usize| {
            let ones = vec!["1"; n].join(", ");
            let lets = "    let _ = 1\n".repeat(n);
            format!(
                "module app\n\nfn two<T>(x: T, f: fn(T) -> T) -> T {{ x }}\n\nfn main() -> List<Int> {{\n  return two([{ones}], fn(a) {{\n{lets}    return a\n  }})\n}}\n"
            )
        };
        let small = best_clean_time(&src, 5_000);
        let big = best_clean_time(&src, 40_000);
        assert!(
            big < small * 24,
            "5,000 literals took {small:?}, 40,000 took {big:?}"
        );
    }

    #[test]
    fn nested_lambda_leaf_lists_check_in_linear_time() {
        // Each inner list's join binds only the placeholders in its own
        // values, not every leaf the outer list still holds (design 540):
        // eight times the elements cost about eight times as much, not
        // sixty-four.
        let src = |n: usize| {
            let leaves = vec!["[fn(x) { x }]"; n].join(", ");
            format!(
                "module app\n\nfn main(g: fn(Int) -> Int) -> Int {{\n  let l = [{leaves}, [g]]\n  return l.len()\n}}\n"
            )
        };
        let small = best_clean_time(&src, 1_000);
        let big = best_clean_time(&src, 8_000);
        assert!(
            big < small * 24,
            "1,000 elements took {small:?}, 8,000 took {big:?}"
        );
    }

    #[test]
    fn else_if_chain_of_lambda_leaves_checks_in_linear_time() {
        // The outermost `if` of an `else if` chain holds every leaf; the
        // nested ones it walked through plan nothing (design 540): eight
        // times the branches cost about eight times as much.
        let src = |n: usize| {
            let chain = " else if c { fn(x) { x } }".repeat(n);
            format!(
                "module app\n\nfn main(g: fn(Int) -> Int; c: Bool) -> Int {{\n  let f = if c {{ fn(x) {{ x }} }}{chain} else {{ g }}\n  return f(1)\n}}\n"
            )
        };
        let small = best_clean_time(&src, 250);
        let big = best_clean_time(&src, 2_000);
        assert!(
            big < small * 24,
            "250 branches took {small:?}, 2,000 took {big:?}"
        );
    }

    #[test]
    fn a_growing_type_is_walked_once_per_question() {
        // A type that grows its own arguments costs its whole walk budget
        // (decision T-26); the answer is kept, so 500 uses cost about one
        // (#170). In a debug build that is about 0.05 s with the memo and
        // 6 s without it.
        let mut src = String::from(
            "module app\n\nimport std.json\n\ntype P<T> = { a: Option<P<List<T>>>, b: Option<P<Option<T>>>, c: Option<P<Map<String, T>>>, d: T, f: fn() -> Int }\n\nfn size<T: Data>(x: T) -> Int {\n  1\n}\n",
        );
        for i in 0..500 {
            src += &format!(
                "\nfn f{i}(p: P<Int>) -> Int {{\n  let _ = p\n  return size(p) + json.encode(p).len()\n}}\n"
            );
        }
        let at = std::time::Instant::now();
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        let took = at.elapsed();
        // Its function field is found before the budget runs out: every
        // use is E0250 and E0253, and the type is E0251 once (T-27).
        // E0010: the source is not formatted.
        let count = |code: &str| got.iter().filter(|(_, c)| *c == code).count();
        assert_eq!(
            (
                count("type-data-not-satisfied"),
                count("type-json-not-satisfied")
            ),
            (500, 500),
            "{got:?}"
        );
        assert_eq!(count("type-instantiation-unbounded"), 1, "{got:?}");
        assert_eq!(
            count("type-data-not-satisfied")
                + count("type-instantiation-unbounded")
                + count("type-json-not-satisfied")
                + count("format-file-not-canonical"),
            got.len()
        );
        assert!(took < std::time::Duration::from_secs(3), "took {took:?}");
    }

    /// Design 498 (#511): `Env::holds` counts refinement hops on their own
    /// cap. A legal 128-level chain reaches its root within it; a chain
    /// with no root, a cycle or one level too deep, ends at it.
    #[test]
    fn holds_ends_a_chain_with_no_root_at_its_hop_cap() {
        let chain = |levels: usize| {
            let mut src = String::from("module app\n\ntype I0 = Int in 0..=1000\n");
            for i in 1..levels {
                src += &format!("\ntype I{i} = I{} in 0..=1000\n", i - 1);
            }
            src += &format!(
                "\nfn f(x: I{}) -> Int {{\n  let _ = x\n  return 0\n}}\n",
                levels - 1
            );
            src
        };
        let run = |src: &str| {
            types::HOPS_CAPPED.with(|c| c.set(false));
            let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
            let got: Vec<_> = got
                .into_iter()
                .filter(|(_, c)| !c.starts_with("format-"))
                .collect();
            (got, types::HOPS_CAPPED.with(std::cell::Cell::get))
        };
        assert_eq!(run(&chain(agl_ir::MAX_REFINEMENT_LEVELS)), (vec![], false));
        let (got, capped) = run(&chain(agl_ir::MAX_REFINEMENT_LEVELS + 1));
        assert_eq!(
            got,
            vec![pair("src/main.agl", "type-refinement-chain-excessive")]
        );
        assert!(capped);
        let cycle = "module app\n\ntype W<T> = T in ..\n\ntype X = W<X> in 1..=2\n\nfn f(x: X) -> Int {\n  let _ = x\n  return 0\n}\n";
        assert_eq!(
            run(cycle),
            (
                vec![pair("src/main.agl", "type-refinement-cycle-forbidden")],
                true
            )
        );
    }

    /// Design 520: a written type's chain past 128 levels is E0254 once
    /// per written type, however deep its syntax, parentheses included,
    /// and each of two equal types written apart is reported, the second
    /// found from the first's levels. On a rootless declaration's chain,
    /// through parentheses, it is that declaration's E0254 alone.
    #[test]
    fn a_written_chain_too_deep_is_reported_once_per_type() {
        let nest = |n: usize| format!("{}Int{}", "W<".repeat(n), ">".repeat(n));
        let run = |items: &str| {
            let src = format!("module app\n\ntype W<T> = T in ..\n\n{items}\n");
            let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
            got.into_iter()
                .filter(|(_, c)| !c.starts_with("format-"))
                .collect::<Vec<_>>()
        };
        let params = |ns: &[usize]| {
            let ps: Vec<String> = ns
                .iter()
                .enumerate()
                .map(|(i, &n)| format!("x{i}: {}", nest(n)))
                .collect();
            run(&format!("fn f({}) -> Int {{\n  0\n}}", ps.join(", ")))
        };
        let e0254 = |k: usize| vec![pair("src/main.agl", "type-refinement-chain-excessive"); k];
        let at_cap = agl_ir::MAX_REFINEMENT_LEVELS;
        assert_eq!(params(&[at_cap]), e0254(0));
        assert_eq!(params(&[at_cap + 1]), e0254(1));
        assert_eq!(params(&[250]), e0254(1));
        assert_eq!(params(&[at_cap + 1, at_cap + 1]), e0254(2));
        let parens = format!("fn f(x: W<({})>) -> Int {{\n  0\n}}", nest(at_cap));
        assert_eq!(run(&parens), e0254(1));
        let decl = format!("type D = W<({})> in ..", nest(at_cap + 1));
        assert_eq!(run(&decl), e0254(1));
    }

    #[test]
    fn many_instances_of_a_type_that_does_not_grow_are_all_judged() {
        // The walk budget counts only an instance nested in one of its own
        // type (decision T-26): 300 instances of a wrapper side by side
        // are each judged, so the function in the last one is found.
        let mut src = String::from("module app\n\ntype W<T> = { v: T }\n");
        for i in 0..300 {
            src += &format!("\ntype K{i} = {{ x: Int }}\n");
        }
        src += "\ntype Big = {";
        for i in 0..300 {
            src += &format!(" f{i}: W<K{i}>,");
        }
        src += " bad: W<fn(Int) -> Int> }\n\nfn size<T: Data>(x: T) -> Int {\n  1\n}\n\nfn s(b: Big) -> Int {\n  size(b)\n}\n";
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        assert!(
            got.iter().any(|(_, c)| *c == "type-data-not-satisfied"),
            "{got:?}"
        );
    }

    #[test]
    fn union_method_calls_check_in_linear_time() {
        // A method call on a union looks for the interfaces whose impls
        // apply to a member; whether an interface has the method is asked
        // once per interface, not once per impl (#47). With one impl per
        // type and one call per type, eight times the types must cost
        // about eight times as much, not sixty-four. The cost is the impl
        // lookup work counted on this thread, which runs the whole check
        // (#313).
        let src = |k: usize| {
            let mut s = String::from("module app\n\ninterface Size {\n  fn size(self) -> Int\n}\n");
            for i in 0..k {
                s += &format!(
                    "\ntype T{i} = {{ n: Int }}\n\nfn T{i}.size(self) -> Int {{\n  self.n\n}}\n\nimpl Size for T{i}\n"
                );
            }
            for i in 0..k {
                let j = (i + 1) % k;
                s += &format!(
                    "\nfn f{i}(r: Result<Int, T{i} | T{j}>) -> Int {{\n  match r {{\n    Ok(n) => n,\n    Err(e) => e.size(),\n  }}\n}}\n"
                );
            }
            s
        };
        let work = |k: usize| {
            types::LOOKUP_WORK.with(|w| w.set(0));
            let got = one(MANIFEST, &[("src/main.agl", src(k).as_bytes())]);
            assert!(got.is_empty(), "{got:?}");
            types::LOOKUP_WORK.with(std::cell::Cell::get)
        };
        let small = work(250);
        let big = work(2_000);
        assert!(small > 0, "the lookups are counted");
        assert!(
            big <= 8 * small * 3 / 2,
            "250 types cost {small} lookups, 2,000 cost {big}"
        );
    }

    #[test]
    fn wide_sequences_with_nested_changes_check_without_quadratic_cost() {
        // Each root looks only at the positions that change or name it
        // (#113): a 6,000-element list changing a new variable per element
        // has no E0410, the same list on one variable and a 6,000-operand
        // chain on it have one each (one per chain, not per level).
        let n = 6_000;
        let vars: String = (0..n).map(|i| format!("  var a{i} = T(0)\n")).collect();
        let distinct: Vec<String> = (0..n).map(|i| format!("bump(mut a{i})")).collect();
        let same = vec!["bump(mut c)"; n];
        let src = format!(
            "module app\n\ntype T = {{ n: Int }}\n\nfn bump(t: mut T) -> Int {{\n  t.n = t.n + 1\n  return t.n\n}}\n\nfn h() -> Int {{\n  var c = T(0)\n{vars}  let xs = [{}]\n  let ys = [{}]\n  return xs.len() + ys.len() + {}\n}}\n",
            distinct.join(", "),
            same.join(", "),
            same.join(" + "),
        );
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        let overlaps = got
            .iter()
            .filter(|(_, c)| *c == "call-arguments-overlapping")
            .count();
        assert!(
            got.iter()
                .all(|(_, c)| c.starts_with("format-") || *c == "call-arguments-overlapping"),
            "{got:?}"
        );
        assert_eq!(overlaps, 2);
    }

    #[test]
    fn a_long_chain_on_an_import_checks_in_linear_time() {
        // The dotted-qualifier search stops at the deepest module path, so
        // a 20,000-member chain on a qualifier is one pass, not quadratic.
        let chain = vec!["a"; 20_000].join(".");
        let src =
            format!("module app\n\nimport std.time\n\nfn f() -> Int {{\n  time.{chain}\n}}\n");
        let got = one(MANIFEST, &[("src/main.agl", src.as_bytes())]);
        assert!(
            got.iter().all(|(_, c)| *c != "name-qualifier-invalid"),
            "{got:?}"
        );
    }

    #[test]
    fn a_dependency_named_after_the_package_is_e0157_and_dropped() {
        let m = b"[package]\nname = \"app\"\n[dependencies]\napp = { path = \"x\" }\n";
        let got = one(
            m,
            &[(
                "src/main.agl",
                b"module app\n\nimport app.nope\n\nfn f() -> Int { nope.g() }\n",
            )],
        );
        let names: Vec<_> = got
            .iter()
            .filter(|(_, c)| !c.starts_with("format-"))
            .collect();
        assert_eq!(
            names,
            vec![
                &pair("agl.toml", "package-handle-invalid"),
                &pair("src/main.agl", "import-module-unknown")
            ]
        );
    }

    /// Design 629: a binding rebound in its block before any read is E0161
    /// as well as E0160, and its `_` fix stays review even when the value's
    /// type would make it safe, since applying it also clears the E0160.
    #[test]
    fn an_unread_rebound_binding_has_a_review_fix() {
        for body in ["let z = 1\n  let z = 2", "var z = 1\n  var z = 2"] {
            let src = format!("module app\n\nfn f() -> Int {{\n  {body}\n  return z\n}}\n");
            let report = check_package(PackageSource {
                manifest: MANIFEST.to_vec(),
                files: vec![("src/main.agl".to_string(), src.into_bytes())],
            });
            let diags: Vec<_> = report.files.iter().flat_map(|f| &f.diagnostics).collect();
            let codes: Vec<_> = diags.iter().map(|d| d.code).collect();
            assert!(codes.contains(&"name-shadowing-forbidden"), "{diags:?}");
            let unused: Vec<_> = diags
                .iter()
                .filter(|d| d.code == "name-binding-unused")
                .collect();
            assert_eq!(unused.len(), 1, "{diags:?}");
            let fixes: Vec<_> = unused.iter().flat_map(|d| &d.fixes).collect();
            assert!(!fixes.is_empty(), "{diags:?}");
            assert!(
                fixes
                    .iter()
                    .all(|f| f.applicability == agl_syntax::Applicability::Review),
                "{diags:?}"
            );
        }
    }
}
