//! Foreign items (spec section 8, "Foreign functions"; design 313): the
//! grant a package needs to declare them (E0900), the types a foreign
//! signature may hold (E0901), the C symbol each one names (E0902), and
//! the authority each function names (`foreign-capability-missing`;
//! design 1096).

use crate::Grant;
use crate::manifest::Manifest;
use crate::syntax::Ast;
use crate::types::{Def, Env, Mode, Prim, Sig, Ty, plain, result_type};
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Keyword, Punct, Span, SyntaxKind, TokenKind};

/// Reports the rules of this module for every unit of the package into `out`,
/// indexed like `env.units`. `grants`, when the package's `[grants]` are
/// judged, holds the grant facts of each dependency they judge; a
/// dependency's E0900 goes into `manifest_out`, at the root's entry.
pub(crate) fn check(
    env: &Env<'_>,
    manifest: &Manifest,
    grants: Option<&[Grant]>,
    out: &mut [Vec<Diagnostic>],
    manifest_out: &mut Vec<Diagnostic>,
) {
    // A malformed `foreign` is its own E0940 (decision SI-16). A
    // dependency's grants are not judged in its own run (decision SI-10).
    if let (Some(deps), Some(granted)) = (grants, &manifest.foreign) {
        if !granted.contains(&manifest.name) {
            grant(env, &manifest.name, out);
        }
        for g in deps {
            if g.handles.iter().any(|h| granted.contains(h)) {
                continue;
            }
            manifest_out.extend(dependency_grant(env, g));
        }
    }
    for unit in 0..env.units.len() {
        let (Some(ast), Some(o)) = (env.ast(unit), out.get_mut(unit)) else {
            continue;
        };
        for f in foreign_items(&ast) {
            symbol(&ast, f, o);
            if ast.has_keyword(f, Keyword::Fn) {
                let sig = env.sig(unit, f, None);
                signature(env, &ast, f, &sig, o);
                authority(env, &ast, f, &sig, o);
            }
        }
    }
}

/// The top-level `ForeignDecl`s of one file, in source order.
fn foreign_items(ast: &Ast<'_>) -> Vec<u32> {
    let Some(root) = ast.tree().root() else {
        return Vec::new();
    };
    ast.nodes(root)
        .filter(|&n| ast.kind(n) == Some(SyntaxKind::ForeignDecl))
        .collect()
}

/// E0902 when the text after `=` of foreign item `f` is not a C
/// identifier, `[A-Za-z_][A-Za-z0-9_]*` (spec section 8, rule 2). An `f`
/// literal is E0910's, so it gets no E0902.
fn symbol(ast: &Ast<'_>, f: u32, out: &mut Vec<Diagnostic>) {
    let Some(lit) = ast.node_of(f, SyntaxKind::StringLit) else {
        return;
    };
    if ast.str_form(lit).is_none_or(|form| form.embeds()) {
        return;
    }
    let text: String = ast
        .tokens(lit)
        .filter_map(|t| ast.token(t))
        .filter(|tok| tok.kind == TokenKind::StrPart)
        .filter_map(|tok| tok.value.as_deref())
        .collect();
    if c_identifier(&text) {
        return;
    }
    let what = match named(ast, f) {
        Some((noun, name, _)) => format!("the C symbol of {noun} `{name}`"),
        None => "the C symbol of a foreign item".to_string(),
    };
    let why = if text.is_empty() {
        "it is empty".to_string()
    } else {
        format!("`{}` is not a C identifier", text.escape_debug())
    };
    out.push(Diagnostic::error(
        "foreign-symbol-invalid",
        ast.span(lit),
        format!(
            "{what} must be a C identifier, a letter or `_` followed by letters, digits or `_`, but {why}: write the name the C library exports"
        ),
    ));
}

/// Whether `s` matches `[A-Za-z_][A-Za-z0-9_]*`.
fn c_identifier(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// One foreign item's noun and name, and the span of its name.
fn named(ast: &Ast<'_>, n: u32) -> Option<(&'static str, String, Span)> {
    let (noun, t) = if ast.has_keyword(n, Keyword::Fn) {
        ("foreign function", ast.lower(n)?)
    } else {
        ("foreign type", ast.upper(n)?)
    };
    Some((noun, ast.text(t).to_string(), ast.token_span(t)))
}

/// One E0900 for a package its manifest does not grant, at its first
/// foreign item (decision SI-11). The others in that file are related
/// labels; those in other files are named in the message, since a
/// diagnostic stays in one file (decision N-12).
fn grant(env: &Env<'_>, package: &str, out: &mut [Vec<Diagnostic>]) {
    let mut first: Option<(usize, Diagnostic)> = None;
    let mut elsewhere: Vec<(String, Vec<String>)> = Vec::new();
    for (unit, u) in env.units.iter().enumerate() {
        // Only the checked package's own items: a dependency's grant is
        // the root's to give (decision SI-10).
        if u.package != 0 {
            continue;
        }
        let Some(ast) = env.ast(unit) else { continue };
        for n in foreign_items(&ast) {
            let Some((noun, name, span)) = named(&ast, n) else {
                continue;
            };
            match &mut first {
                None => {
                    let d = Diagnostic::error(
                        "foreign-grant-missing",
                        span,
                        format!(
                            "{noun} `{name}` is declared in package `{package}`, which \
                             `[grants] foreign` in agl.toml does not list: foreign code is off \
                             until a human grants it"
                        ),
                    );
                    first = Some((unit, d));
                }
                Some((at, d)) if *at == unit => d.related.push(Related {
                    span,
                    message: format!("{noun} `{name}` needs the grant too"),
                }),
                Some(_) => {
                    let file = u.file.name().to_string();
                    match elsewhere.iter_mut().find(|(f, _)| *f == file) {
                        Some((_, names)) => names.push(format!("`{name}`")),
                        None => elsewhere.push((file, vec![format!("`{name}`")])),
                    }
                }
            }
        }
    }
    let Some((unit, mut d)) = first else { return };
    if !elsewhere.is_empty() {
        let files: Vec<String> = elsewhere
            .iter()
            .map(|(file, names)| format!("{} in `{file}`", names.join(", ")))
            .collect();
        d.message
            .push_str(&format!("; also foreign: {}", files.join("; ")));
    }
    if let Some(o) = out.get_mut(unit) {
        o.push(d);
    }
}

/// One E0900 for dependency `g.package` of the program, which the root's
/// `[grants] foreign` does not grant, when it declares foreign items
/// (decisions LK-24, LK-51): at the root entry `g.at`, naming the first
/// item and its file (path, then source order) and the others in words,
/// since a label in a dependency's file would leave the root's
/// (decision N-12).
fn dependency_grant(env: &Env<'_>, g: &Grant) -> Option<Diagnostic> {
    let package = g.package;
    let dir = env.pkg.members.get(package).map_or("", |m| m.dir.as_str());
    // Each foreign item's file, noun and name.
    let mut items: Vec<(String, &'static str, String)> = Vec::new();
    for (unit, u) in env.units.iter().enumerate() {
        // A doc example's items are not the package's.
        if u.package != package || u.synthetic.is_some() {
            continue;
        }
        let Some(ast) = env.ast(unit) else { continue };
        let file = format!("{dir}/{}", u.file.name());
        for n in foreign_items(&ast) {
            if let Some((noun, name, _)) = named(&ast, n) {
                items.push((file.clone(), noun, name));
            }
        }
    }
    let ((file, noun, name), rest) = items.split_first()?;
    let mut also: Vec<(&str, Vec<String>)> = Vec::new();
    for (f, _, n) in rest {
        match also.last_mut() {
            Some((last, names)) if *last == f.as_str() => names.push(format!("`{n}`")),
            _ => also.push((f, vec![format!("`{n}`")])),
        }
    }
    let also = if also.is_empty() {
        String::new()
    } else {
        let files: Vec<String> = also
            .iter()
            .map(|(f, names)| format!("{} in `{f}`", names.join(", ")))
            .collect();
        format!("; also foreign: {}", files.join("; "))
    };
    let how = match g.handles.first() {
        Some(h) => format!("list `{h}` in `[grants] foreign` to grant it"),
        None => "to grant it, declare it under `[dependencies]` and list that handle in \
                 `[grants] foreign`"
            .to_string(),
    };
    Some(Diagnostic::error(
        "foreign-grant-missing",
        g.at,
        format!(
            "{noun} `{name}` is declared in dependency `{}` (`{file}`), which no handle in \
             `[grants] foreign` names: foreign code is off until a human grants it{also}; {how}",
            g.identity
        ),
    ))
}

/// E0901 for each parameter and the result of `foreign fn` `f` outside
/// the signature table (decision SI-13), on its type node.
fn signature(env: &Env<'_>, ast: &Ast<'_>, f: u32, sig: &Sig, out: &mut Vec<Diagnostic>) {
    let fn_name = ast.lower(f).map(|t| ast.text(t)).unwrap_or_default();
    // `self` and `Self` resolve to `Unknown` here, so they are found on
    // the syntax (decision SI-17).
    if let Some(list) = ast.node_of(f, SyntaxKind::ParamList) {
        for p in ast.nodes(list) {
            if ast.has_keyword(p, Keyword::SelfValue) {
                out.push(Diagnostic::error(
                    "foreign-receiver-forbidden",
                    ast.span(p),
                    format!(
                        "foreign function `{fn_name}` takes `self`, but a foreign function is \
                         not a method: take the value as a named parameter"
                    ),
                ));
            }
        }
    }
    for p in &sig.params {
        let Some(ty_node) = ast
            .nodes(p.node)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        else {
            continue;
        };
        let why = if names_self(ast, ty_node) {
            Some(SELF_TYPE.to_string())
        } else {
            param_fault(env, p.mode, &p.ty)
        };
        if let Some(why) = why {
            // A `mut` or `take` is part of what is written wrong.
            let ty_span = ast.span(ty_node);
            let span = ast
                .tokens(p.node)
                .find(|&t| {
                    ast.token(t).is_some_and(|k| {
                        matches!(k.kind, TokenKind::Keyword(Keyword::Mut | Keyword::Take))
                    })
                })
                .map_or(ty_span, |t| Span {
                    start: ast.token_span(t).start,
                    end: ty_span.end,
                });
            out.push(Diagnostic::error(
                "foreign-signature-type-invalid",
                span,
                format!(
                    "parameter `{}: {}{}` of foreign function `{fn_name}` cannot cross to C: {why}",
                    p.name,
                    p.mode.marker(),
                    shown(ast, ty_node, &p.ty)
                ),
            ));
        }
    }
    let Some(r) = result_type(ast, f) else { return };
    let why = if names_self(ast, r) {
        Some(SELF_TYPE.to_string())
    } else {
        result_fault(env, &sig.result)
    };
    if let Some(why) = why {
        out.push(Diagnostic::error(
            "foreign-signature-type-invalid",
            ast.span(r),
            format!(
                "foreign function `{fn_name}` returns `{}`, which cannot cross from C: {why}",
                shown(ast, r, &sig.result)
            ),
        ));
    }
}

/// The mark of a foreign function that only computes (spec section 5).
pub(crate) const TRUSTED: &str = "trusted_pure";

/// Whether foreign function `f` names its authority (spec section 8, rule
/// 4): a `Foreign`, a foreign resource it acts on, or `@trusted_pure`,
/// which sits on a function with neither.
fn authority(env: &Env<'_>, ast: &Ast<'_>, f: u32, sig: &Sig, out: &mut Vec<Diagnostic>) {
    let Some(name) = ast.lower(f) else { return };
    let fn_name = ast.text(name);
    let types = || sig.params.iter().map(|p| &p.ty).chain([&sig.result]);
    if let Some(mark) = ast.attribute(f, TRUSTED) {
        let Some(what) = types().find_map(|t| authority_in(env, t)) else {
            return;
        };
        out.push(Diagnostic::error(
            "syntax-attribute-forbidden",
            ast.span(mark),
            format!(
                "`@{TRUSTED}` cannot sit on `{fn_name}`, whose signature has {what}: the mark is \
                 for a function that only computes a result from its arguments"
            ),
        ));
        return;
    }
    // Another capability, or an authority inside another type, is the
    // signature check's. A type that did not resolve may be the authority
    // (decision SI-15), and so may a `self`, which has no type here.
    let named = |t: &Ty| has_unknown(t) || authority_in(env, t).is_some();
    let list = ast.node_of(f, SyntaxKind::ParamList);
    let takes_self =
        list.is_some_and(|l| ast.nodes(l).any(|p| ast.has_keyword(p, Keyword::SelfValue)));
    if takes_self
        || sig.params.iter().any(|p| named(&p.ty))
        || types().any(|t| holds(t, &|t| other_capability(env, t)))
    {
        return;
    }
    // No parameter holds an authority, so only the result can refuse the mark.
    let or_mark = if authority_in(env, &sig.result).is_some() {
        String::new()
    } else {
        format!(", or mark it `@{TRUSTED}` if it only computes a result from its arguments")
    };
    let mut d = Diagnostic::error(
        "foreign-capability-missing",
        ast.token_span(name),
        format!(
            "foreign function `{fn_name}` names no authority to run C: take a `{PARAM}: Foreign` \
             parameter, which a caller passes as `io.native`{or_mark}"
        ),
    );
    let taken = sig.params.iter().any(|p| p.name == PARAM);
    if let Some(edit) = list.filter(|_| !taken).and_then(|l| first_param(ast, l)) {
        d = d.with_fix(
            format!("take `{PARAM}: Foreign` first"),
            Applicability::Review,
            vec![edit],
        );
    }
    out.push(d);
}

/// What in `t` is an authority to run C, at any depth: a foreign resource
/// or `Foreign`. `@trusted_pure` cannot sit beside either.
fn authority_in(env: &Env<'_>, t: &Ty) -> Option<&'static str> {
    if holds(t, &|t| env.foreign(t)) {
        Some("a foreign resource type")
    } else if holds(t, &is_foreign) {
        Some("`Foreign`")
    } else {
        None
    }
}

/// The name of the parameter the fix adds.
const PARAM: &str = "native";

/// The edit that gives parameter list `list` a first parameter of type
/// `Foreign`.
fn first_param(ast: &Ast<'_>, list: u32) -> Option<Edit> {
    let punct = |p| {
        ast.tokens(list)
            .find(|&t| ast.token(t).is_some_and(|k| k.kind == TokenKind::Punct(p)))
            .map(|t| ast.token_span(t).start)
    };
    let close = punct(Punct::RParen)?;
    let param = ast.nodes(list).next().map(|p| ast.span(p).start);
    let semi = punct(Punct::Semi);
    let (at, sep) = match (param, semi) {
        (Some(p), s) if s.is_none_or(|s| p < s) => (p, ", "),
        (_, Some(s)) => (s, ""),
        _ => (close, ""),
    };
    Some(Edit {
        span: Span { start: at, end: at },
        replace: format!("{PARAM}: Foreign{sep}"),
    })
}

const SELF_TYPE: &str = "a foreign function is not in an `impl`, so `Self` names no type there: \
                         name the type";

/// The type as written when any part of it did not resolve, else as
/// resolved.
fn shown(ast: &Ast<'_>, node: u32, ty: &Ty) -> String {
    if has_unknown(ty) {
        ast.src
            .get(ast.span(node).range())
            .unwrap_or_default()
            .to_string()
    } else {
        plain(ty)
    }
}

/// Whether `is` picks `t` or a type that a value of `t` holds as an
/// argument, an element or a member; not what a function type names.
fn holds(t: &Ty, is: &dyn Fn(&Ty) -> bool) -> bool {
    let mut stack = vec![t];
    while let Some(t) = stack.pop() {
        if is(t) {
            return true;
        }
        if let Ty::Named(_, args) | Ty::Tuple(args) | Ty::Union(args) = t {
            stack.extend(args);
        }
    }
    false
}

/// Whether `t` has an `Unknown` anywhere in it.
fn has_unknown(t: &Ty) -> bool {
    let mut stack = vec![t];
    while let Some(t) = stack.pop() {
        match t {
            Ty::Unknown => return true,
            Ty::Named(_, args) | Ty::Tuple(args) | Ty::Union(args) => stack.extend(args),
            Ty::Fn(params, result) => {
                stack.extend(params.iter().map(|(_, p)| p));
                stack.push(result);
            }
            Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Param(_) | Ty::Var(_) => {}
        }
    }
    false
}

/// Whether type node `n` names `Self` anywhere in it.
fn names_self(ast: &Ast<'_>, n: u32) -> bool {
    let mut stack = vec![n];
    while let Some(m) = stack.pop() {
        if ast.has_keyword(m, Keyword::SelfType) {
            return true;
        }
        stack.extend(ast.nodes(m));
    }
    false
}

/// A type C sees as a value: an integer, a float, `Bool` or `c.Size`.
fn by_value(t: &Ty) -> bool {
    match t {
        Ty::Prim(p) => p.is_int() || p.is_float() || *p == Prim::Bool,
        Ty::Named(Def::Std("c", "Size"), _) => true,
        _ => false,
    }
}

/// A type lent to C for the call: `Bytes`, `String` or `c.Str`.
fn lent(t: &Ty) -> bool {
    matches!(
        t,
        Ty::Prim(Prim::Bytes | Prim::String) | Ty::Named(Def::Std("c", "Str"), _)
    )
}

/// The one capability a foreign signature may hold, as a parameter that is
/// not passed to C (spec section 8, rule 4).
fn is_foreign(t: &Ty) -> bool {
    matches!(t, Ty::Named(Def::Prelude("Foreign"), _))
}

/// Any other capability, a capability type and a std type that holds one
/// included. A `Task` is second-class too, and grants nothing.
fn other_capability(env: &Env<'_>, t: &Ty) -> bool {
    env.second_class(t) && !is_foreign(t) && !matches!(t, Ty::Named(Def::Prelude("Task"), _))
}

const PARAM_TYPES: &str = "a foreign function takes `Foreign`, an integer, a float, `Bool`, `c.Size`, \
                           `Bytes`, `String`, `c.Str`, `mut Bytes`, or a foreign resource type \
                           (lent or `take`)";

/// Why a parameter of mode `mode` and type `t` cannot cross to C, if it
/// cannot. An unresolved type is not judged (decision SI-15).
fn param_fault(env: &Env<'_>, mode: Mode, t: &Ty) -> Option<String> {
    if *t == Ty::Unknown {
        return None;
    }
    let resource = env.foreign(t);
    let read = by_value(t) || lent(t) || resource || is_foreign(t);
    match mode {
        Mode::Read if read => None,
        Mode::Mut if *t == Ty::Prim(Prim::Bytes) => None,
        Mode::Take if resource => None,
        Mode::Mut if read => Some("`mut` is allowed only on `Bytes`, which C fills".into()),
        Mode::Take if read => {
            Some("`take` is allowed only on a foreign resource type, which C then owns".into())
        }
        _ if other_capability(env, t) => Some(
            "`Foreign` is the one capability a foreign function takes, since nothing holds C to \
             less than everything: take `Foreign`, which a caller passes as `io.native`"
                .into(),
        ),
        _ if matches!(t, Ty::Named(Def::Prelude("Option"), _)) => {
            Some(format!("`Option` crosses only as a result; {PARAM_TYPES}"))
        }
        _ => Some(PARAM_TYPES.into()),
    }
}

/// Why result type `t` cannot cross from C, if it cannot. No result and
/// an unresolved type are fine (decision SI-15).
fn result_fault(env: &Env<'_>, t: &Ty) -> Option<String> {
    let ok = match t {
        Ty::Unit | Ty::Unknown => true,
        Ty::Named(Def::Prelude("Option"), args) => match args.as_slice() {
            [Ty::Unknown] => true,
            [r] => env.foreign(r),
            _ => false,
        },
        t => by_value(t) || env.foreign(t),
    };
    if ok {
        return None;
    }
    let returns = "it returns nothing, an integer, a float, `Bool`, `c.Size`, a foreign \
                   resource type, or `Option` of a foreign resource type";
    Some(if lent(t) {
        format!("a C function cannot return a lent buffer; {returns}")
    } else if is_foreign(t) || other_capability(env, t) {
        format!("a C function cannot give a capability; {returns}")
    } else {
        returns.to_string()
    })
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, check_package};

    /// E0900 is one per package; the other foreign items of its file are
    /// related labels (decision SI-11).
    #[test]
    fn one_e0900_labels_the_other_items_of_its_file() {
        let src = "module app\n\nforeign resource type Stream = \"free_stream\"\n\nforeign fn stream_new(native: Foreign) -> Option<Stream> = \"stream_new\"\n";
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let diags: Vec<_> = report.files.iter().flat_map(|f| &f.diagnostics).collect();
        let [d] = diags.as_slice() else {
            panic!("{diags:?}");
        };
        assert_eq!(d.code, "foreign-grant-missing");
        assert_eq!(src.get(d.span.range()), Some("Stream"));
        let related: Vec<_> = d.related.iter().map(|r| src.get(r.span.range())).collect();
        assert_eq!(related, vec![Some("stream_new")]);
    }

    /// A type with a part that did not resolve is shown as written.
    #[test]
    fn a_partly_unresolved_type_is_shown_as_written() {
        let src = "module app\n\nforeign fn me(native: Foreign) -> Option<Self> = \"me\"\n";
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n[grants]\nforeign = [\"app\"]\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let diags: Vec<_> = report.files.iter().flat_map(|f| &f.diagnostics).collect();
        let [d] = diags.as_slice() else {
            panic!("{diags:?}");
        };
        assert_eq!(d.code, "foreign-signature-type-invalid");
        assert!(
            d.message.contains("returns `Option<Self>`"),
            "{}",
            d.message
        );
    }
}
