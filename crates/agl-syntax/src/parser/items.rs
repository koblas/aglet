//! The file and its items (spec section 2 `File` to `BenchDecl`).
//!
//! A `///` line is consumed into the item it documents where an Item may
//! follow, before `impl` and `interface` members (gap 8), and before a
//! variant or a record field. Elsewhere it stays trivia and is E0060.

use super::{
    LineEnd, Marker, Mode, Parser, RegionKind, attrs, comma_list, exprs, line_seq, recover, stmts,
    types,
};
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

/// `File = ModuleDecl NL { ImportDecl NL } { Item NL }`.
pub(crate) fn file(p: &mut Parser<'_>) {
    let m = p.start();
    while p.at(TokenKind::Newline) {
        p.bump();
    }
    p.release();
    if p.at_kw(Keyword::Module) {
        path_decl(p, SyntaxKind::ModuleDecl);
        recover::end_of_line(p, "the end of the line");
    } else {
        missing_module(p);
    }
    loop {
        while p.at(TokenKind::Newline) {
            p.bump();
        }
        if !p.at_kw(Keyword::Import) {
            break;
        }
        p.release();
        path_decl(p, SyntaxKind::ImportDecl);
        recover::end_of_line(p, "the end of the line");
    }
    item_seq(p);
    m.complete(p, SyntaxKind::File);
}

/// E0054: the file does not start with its `module` line.
fn missing_module(p: &mut Parser<'_>) {
    if p.module_reported {
        return;
    }
    p.module_reported = true;
    let at = p.cur.current_index();
    let span = if p.at(TokenKind::Eof) {
        let e = p.span_at(at).start as usize;
        Span::new(e, e)
    } else {
        p.span_at(at)
    };
    let d = Diagnostic::error(
        "syntax-module-line-missing",
        span,
        "a file starts with its `module` line, before any import or item",
    );
    p.report(d);
}

/// The root of `parse_interface`: an optional `module` line, then items.
pub(crate) fn interface_file(p: &mut Parser<'_>) {
    let m = p.start();
    while p.at(TokenKind::Newline) {
        p.bump();
    }
    if p.at_kw(Keyword::Module) {
        p.release();
        path_decl(p, SyntaxKind::ModuleDecl);
        recover::end_of_line(p, "the end of the line");
    }
    item_seq(p);
    m.complete(p, SyntaxKind::File);
}

/// The root of `parse_items`.
pub(crate) fn item_list(p: &mut Parser<'_>, kind: SyntaxKind) {
    let m = p.start();
    item_seq(p);
    m.complete(p, kind);
}

/// `"module" ModPath` or `"import" ModPath`.
fn path_decl(p: &mut Parser<'_>, kind: SyntaxKind) {
    let m = p.start();
    p.bump();
    let path = p.start();
    p.expect(TokenKind::Lower, "a module name");
    while p.eat_p(Punct::Dot) {
        p.expect(TokenKind::Lower, "a module name");
    }
    path.complete(p, SyntaxKind::ModPath);
    // `ImportDecl = "import" ModPath [ "as" lower ]`: the alias sits beside
    // the path, not in it.
    if kind == SyntaxKind::ImportDecl && p.at_kw(Keyword::As) {
        p.bump();
        p.expect(TokenKind::Lower, "the alias, a lower-case name");
    }
    m.complete(p, kind);
}

fn item_seq(p: &mut Parser<'_>) {
    line_seq(p, LineEnd::Line("the end of the item"), item);
}

fn item(p: &mut Parser<'_>) {
    let m = p.start();
    // Before `bench` a doc comment has nothing to document (E0060). Before
    // anything else that is not an item, the item's own error stands.
    let bench = attrs::bench_ahead(p);
    if attrs::lines(p, !bench) && (p.at(TokenKind::Eof) || p.at_any_closer()) {
        // Attributes with no declaration after them stay in the parent,
        // where `crate::attrs` reports them.
        m.abandon(p);
        return;
    }
    let k = match p.current() {
        TokenKind::Keyword(Keyword::Pub) => match p.nth(1) {
            TokenKind::Keyword(Keyword::Opaque) => TokenKind::Keyword(Keyword::Type),
            _ if p.capability_type(1) => TokenKind::Keyword(Keyword::Type),
            other => other,
        },
        _ if p.capability_type(0) => TokenKind::Keyword(Keyword::Type),
        other => other,
    };
    match k {
        TokenKind::Keyword(Keyword::Type | Keyword::Resource) => type_decl(p, m),
        TokenKind::Keyword(Keyword::Interface) => interface_decl(p, m),
        TokenKind::Keyword(Keyword::Impl) => impl_decl(p, m),
        TokenKind::Keyword(Keyword::Fn) => fn_decl(p, m, true),
        TokenKind::Keyword(Keyword::Let) => const_decl(p, m, true),
        TokenKind::Keyword(Keyword::Foreign) => foreign_decl(p, m),
        TokenKind::Keyword(Keyword::Bench) => bench_decl(p, m),
        TokenKind::Upper if p.interface => assoc_line(p, m),
        TokenKind::Keyword(Keyword::Module) => {
            m.abandon(p);
            missing_module(p);
            path_decl(p, SyntaxKind::ModuleDecl);
        }
        TokenKind::Keyword(Keyword::Import) => {
            m.abandon(p);
            p.error("expected an item (imports come before the items of a file)");
            path_decl(p, SyntaxKind::ImportDecl);
        }
        _ => {
            m.abandon(p);
            p.error("expected an item");
        }
    }
}

/// `[ "pub" [ "opaque" ] ] [ "resource" ] "type" Upper [ TypeParams ] "=" TypeDef
/// [ Invariant ]`.
/// In an interface file an `opaque` or `resource` type may leave out its
/// `= TypeDef`, as `agl api` writes an opaque type: `pub opaque type Secret`.
fn type_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    if p.capability_type(0) {
        capability_decl(p, m);
        return;
    }
    if p.at_kw(Keyword::Opaque) && p.capability_type(1) {
        p.error("expected `capability type` (a capability type shows its parts, so it is never `opaque`)");
        p.bump();
        capability_decl(p, m);
        return;
    }
    let opaque = p.eat_kw(Keyword::Opaque);
    let resource = p.eat_kw(Keyword::Resource);
    p.expect_kw(Keyword::Type);
    p.expect(TokenKind::Upper, "a type name");
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    if p.at_kw(Keyword::Requires) {
        requires(p);
    }
    if p.interface && (opaque || resource) && !p.at_p(Punct::Eq) {
        m.complete(p, SyntaxKind::TypeDecl);
        return;
    }
    p.expect_p(Punct::Eq);
    let body = if p.at_p(Punct::LBrace) {
        Body::Record
    } else {
        Body::Other
    };
    type_def(p);
    invariants(p, body);
    m.complete(p, SyntaxKind::TypeDecl);
}

/// `CapabilityDecl = [ "pub" ] "capability" "type" Upper "=" RecordDef`, from
/// its `capability`: a `TypeDecl` whose `capability` is a token of its own.
/// What another type declaration may have and this one may not is read and
/// reported, so that the next item is read as one.
fn capability_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    p.expect_kw(Keyword::Type);
    p.expect(TokenKind::Upper, "a type name");
    if p.at_p(Punct::Lt) {
        p.error("expected `=` (a capability type has no type parameters)");
        types::type_params(p);
    }
    p.expect_p(Punct::Eq);
    if !p.at_p(Punct::LBrace) {
        let at = p.cur.current_index();
        let why = format!(
            "expected `{{` (a capability type is a record of its parts), found {}",
            p.found_text(at)
        );
        let d = Diagnostic::error("syntax-token-unexpected", p.span_at(at), why);
        p.report(d);
    }
    type_def(p);
    invariants(p, Body::Capability);
    m.complete(p, SyntaxKind::TypeDecl);
}

/// What the body before a clause is, for [`invariants`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
    Record,
    Capability,
    Other,
}

/// `Invariant = "ensures" Expr` (section 2) after a type's body, on the same
/// line or below it past newlines and comments: no item starts with a
/// clause's keyword. Only a record has one, and only one; any other clause
/// is reported and kept in an `Error` node, which no later stage checks.
fn invariants(p: &mut Parser<'_>, body: Body) {
    let mut taken = false;
    loop {
        let next = p.cur.index_from(p.cur.current_index(), true);
        let TokenKind::Keyword(kw @ (Keyword::Ensures | Keyword::Requires)) = p.cur.raw_kind(next)
        else {
            return;
        };
        if p.at(TokenKind::Newline) {
            p.bump();
        }
        let wrong = match kw {
            _ if body == Body::Other => Some("only a record type may have an invariant"),
            _ if body == Body::Capability => Some("a capability type has no invariant"),
            Keyword::Requires => Some("a fact about a record's fields is written `ensures`"),
            _ if taken => Some("a type has one `ensures`: join two facts with `&&`"),
            _ => None,
        };
        if let Some(why) = wrong {
            let d = Diagnostic::error("syntax-token-unexpected", p.span_at(next), why);
            p.report(d);
        }
        let c = p.start();
        p.with_region(Mode::Insensitive, TokenKind::Eof, None, |p| {
            p.bump();
            // `fn name` is the next item, not a function value.
            if p.at_kw(Keyword::Fn) && matches!(p.nth(1), TokenKind::Lower | TokenKind::Upper) {
                p.error("expected an expression");
            } else {
                exprs::expr(p);
            }
        });
        if wrong.is_none() {
            taken = true;
            c.complete(p, SyntaxKind::Clause);
        } else {
            c.complete(p, SyntaxKind::Error);
        }
    }
}

/// `Requires = "requires" lower { "|" lower }` (section 10): the methods
/// that finish the type. Whether each is a `take self` method of a
/// resource type is the checker's (E0504).
fn requires(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    loop {
        if !p.expect(TokenKind::Lower, "a method name") {
            break;
        }
        if !p.eat_p(Punct::Pipe) {
            break;
        }
    }
    m.complete(p, SyntaxKind::Requires);
}

/// `TypeDef = RecordDef | SumDef | "new" Type | Type Refine`, decided
/// without backtracking (note 002, "type X = …").
fn type_def(p: &mut Parser<'_>) {
    match p.current() {
        TokenKind::Punct(Punct::LBrace) => {
            let m = p.start();
            p.delimited(
                Punct::LBrace,
                TokenKind::Punct(Punct::RBrace),
                Mode::Sensitive,
                |p| {
                    p.mark_if_unclosed(RegionKind::Record);
                    let (n, _) = comma_list(p, field);
                    p.empty_list(n, TokenKind::Punct(Punct::RBrace), "a field");
                },
            );
            m.complete(p, SyntaxKind::RecordDef);
        }
        TokenKind::Keyword(Keyword::New) => {
            let m = p.start();
            p.bump();
            types::type_(p);
            m.complete(p, SyntaxKind::NewtypeDef);
        }
        TokenKind::Punct(Punct::Pipe | Punct::At) => {
            sum_def(p);
        }
        TokenKind::Upper if p.nth_p(1, Punct::Pipe) || p.nth_p(1, Punct::LParen) => {
            let start = p.cur.current_index();
            if sum_def(p) == 1 {
                let end = p.last_tok.unwrap_or(start);
                alias(p, start, end, true);
            }
        }
        _ if refinement_ahead(p) => refine_def(p),
        k if types::starts_type(k) => {
            let start = p.cur.current_index();
            if types::type_(p).is_some() {
                let end = p.last_tok.unwrap_or(start);
                let lone = end == start && p.cur.raw_kind(start) == TokenKind::Upper;
                alias(p, start, end, lone);
            }
        }
        _ => p.error("expected a record, a sum, `new` or a refinement"),
    }
}

/// E0056: `type X = T` names one type, and AGL has no aliases. When `T` is
/// a lone variant (`Upper` or `Upper(...)`), a review fix adds the leading
/// `|` that makes it a one-variant sum.
fn alias(p: &mut Parser<'_>, start: usize, end: usize, fixable: bool) {
    let span = p.span_between(start, end);
    let mut d = Diagnostic::error(
        "syntax-type-alias-forbidden",
        span,
        "a type declaration defines a new type; there are no type aliases (a one-variant sum \
         is written `| Variant`)",
    );
    if fixable {
        let at = span.start as usize;
        d = d.with_fix(
            "make it a one-variant sum",
            Applicability::Review,
            vec![Edit {
                span: Span::new(at, at),
                replace: "| ".to_string(),
            }],
        );
    }
    p.report(d);
}

/// Whether a `Type` starts here and is followed by `in`, `len` or `matching`.
fn refinement_ahead(p: &mut Parser<'_>) -> bool {
    let at = p.cur.current_index();
    let Some(end) = p.recog.type_end(p.tokens, at) else {
        return false;
    };
    let i = p.cur.index_from(end, false);
    match p.cur.raw_kind(i) {
        TokenKind::Keyword(Keyword::In) => true,
        TokenKind::Lower => matches!(p.text_at(i), "len" | "matching"),
        _ => false,
    }
}

fn field(p: &mut Parser<'_>) {
    let m = p.start();
    attrs::lines(p, true);
    if !p.expect(TokenKind::Lower, "a field name") {
        m.abandon(p);
        return;
    }
    p.expect_p(Punct::Colon);
    types::type_(p);
    m.complete(p, SyntaxKind::Field);
}

/// `SumDef = [ "|" ] Variant { "|" Variant }`. Returns the number of
/// variants when there is no leading `|`, and 0 when there is one. A
/// documented variant's node starts at its first `///`, so it holds the
/// docs and its `|` (P-10).
fn sum_def(p: &mut Parser<'_>) -> usize {
    let m = p.start();
    let mut n = 0;
    let mut leading = false;
    loop {
        // An attribute on a variant is read here and reported later.
        if p.at_p(Punct::At) {
            attrs::lines(p, false);
        }
        let v = p.start();
        let v = if p.bump_docs() {
            Some(v)
        } else {
            v.abandon(p);
            None
        };
        let pipe = p.eat_p(Punct::Pipe);
        if n == 0 {
            leading = pipe;
        } else if !pipe {
            break;
        }
        // An attribute after the `|` with another `|` after it: the variant
        // follows that one, and the attribute's report is the only one.
        if v.is_none() && p.at_p(Punct::At) && attrs::lines(p, false) && p.at_p(Punct::Pipe) {
            continue;
        }
        variant(p, v);
        n += 1;
    }
    m.complete(p, SyntaxKind::SumDef);
    if leading { 0 } else { n }
}

/// `Variant = Upper [ "(" Fields ")" ]`, inside `m` when its docs started
/// it.
fn variant(p: &mut Parser<'_>, m: Option<Marker>) {
    let m = m.unwrap_or_else(|| p.start());
    p.expect(TokenKind::Upper, "a variant name");
    if p.at_p(Punct::LParen) {
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                let (n, _) = comma_list(p, field);
                p.empty_list(n, TokenKind::Punct(Punct::RParen), "a field");
            },
        );
    }
    m.complete(p, SyntaxKind::Variant);
}

/// `Type Refine`, with `Refine = "in" Range | "len" Range | "matching" StringLit`.
fn refine_def(p: &mut Parser<'_>) {
    let m = p.start();
    types::type_(p);
    if p.eat_kw(Keyword::In) {
        range(p);
    } else if p.at_word("len") {
        p.bump();
        range(p);
    } else if p.at_word("matching") {
        p.bump();
        exprs::plain_string(p, "a `matching` pattern");
    } else {
        p.error("expected `in`, `len` or `matching`");
    }
    m.complete(p, SyntaxKind::RefineDef);
}

/// `Range = [ Expr ] ( "..<" | "..=" ) Expr | Expr ".."`. A bare `..` at
/// the end of a line has no upper bound, so it does not continue the
/// line; `..<` and `..=` need one and do (RG-13), unless the next line
/// starts no bound (a new item): the bound is then missing, and the line
/// ends so the item parses on its own. A bare `..` with an upper bound is
/// `syntax-range-end-ambiguous` and reads as `..<`; a missing bound the
/// grammar needs is E0058.
fn range(p: &mut Parser<'_>) {
    let m = p.start();
    let lower = !stmts::at_range_op(p);
    if lower {
        exprs::expr(p);
    }
    if stmts::at_range_op(p) {
        let op = p.cur.current_index();
        let next = p.cur.raw_kind(op + 1);
        let line_end = matches!(
            next,
            TokenKind::Newline | TokenKind::Comment | TokenKind::Eof
        );
        let at_end = line_end
            && (p.cur.raw_kind(op) == TokenKind::Punct(Punct::DotDot) || !bound_follows(p, op));
        p.bump_as(!at_end);
        if !at_end && exprs::at_expr_start(p) {
            exprs::expr(p);
            stmts::end_ambiguous(p, op);
        } else if p.cur.raw_kind(op) != TokenKind::Punct(Punct::DotDot) {
            stmts::refinement_bound_missing(p, op);
        }
    } else {
        p.error("expected `..<`, `..=` or `..`");
    }
    m.complete(p, SyntaxKind::Range);
}

/// Whether the first token after the range operator at raw index `op`,
/// past line ends and comments, can start a refinement bound. A keyword
/// cannot: `fn` or `type` there starts the next item.
fn bound_follows(p: &Parser<'_>, op: usize) -> bool {
    let mut i = op + 1;
    loop {
        match p.cur.raw_kind(i) {
            TokenKind::Newline | TokenKind::Comment => i += 1,
            TokenKind::Keyword(_) => return false,
            k => return exprs::starts_expr(k),
        }
    }
}

/// `[ "pub" ] "interface" Upper [ TypeParams ] "{" { ( FnSig | LawDecl ) NL } "}"`.
fn interface_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Interface);
    p.expect(TokenKind::Upper, "an interface name");
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    members(p, true);
    m.complete(p, SyntaxKind::InterfaceDecl);
}

/// `ImplDecl = "impl" [ TypeParams ] TypePath [ TypeArgs ] "for" Type`, one
/// line. A `{ … }` after it, on the next line too, or no `for`, is one
/// `syntax-impl-block-forbidden` over the header. The members of a block
/// are parsed into the node all the same, for the rewrite `agl fix` makes.
fn impl_decl(p: &mut Parser<'_>, m: Marker) {
    let start = p.cur.current_index();
    p.bump();
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    let mut whole = types::type_(p).is_some();
    let named = p.eat_kw(Keyword::For);
    if named {
        whole &= types::type_(p).is_some();
    }
    // No item starts with `{`, so one on a later line opens this block.
    let next = p.cur.index_from(p.cur.current_index(), true);
    let block = p.cur.raw_kind(next) == TokenKind::Punct(Punct::LBrace);
    if named && !block {
        m.complete(p, SyntaxKind::ImplDecl);
        return;
    }
    // A header that does not parse has its own error.
    if whole && let Some(end) = p.last_tok {
        let message = if !block {
            "an `impl` line names an interface: `impl Interface for Type`"
        } else if named {
            "an `impl` is one line with no block: its methods are top-level items that name \
             their type, as in `fn Type.name(self)`, and `impl Interface for Type` follows them"
        } else {
            "there is no `impl` block: a method is a top-level item that names its type, as in \
             `fn Type.name(self)`"
        };
        let span = p.span_between(start, end);
        p.report_rule(Diagnostic::error(
            "syntax-impl-block-forbidden",
            span,
            message,
        ));
    }
    if block {
        if p.at(TokenKind::Newline) {
            p.bump();
        }
        members(p, false);
    }
    m.complete(p, SyntaxKind::ImplDecl);
}

/// The members of an interface (`FnSig`, `LawDecl`) or of an impl
/// (`[ "pub" ] ( FnDecl | ConstDecl )`), one per line.
fn members(p: &mut Parser<'_>, interface: bool) {
    p.delimited(
        Punct::LBrace,
        TokenKind::Punct(Punct::RBrace),
        Mode::Sensitive,
        |p| {
            p.mark_if_unclosed(RegionKind::Members);
            line_seq(p, LineEnd::Line("the end of the member"), |p| {
                member(p, interface);
            });
        },
    );
}

fn member(p: &mut Parser<'_>, interface: bool) {
    let m = p.start();
    if attrs::lines(p, true) && p.at_any_closer() {
        m.abandon(p);
        return;
    }
    let k = match p.current() {
        TokenKind::Keyword(Keyword::Pub) if !interface => p.nth(1),
        other => other,
    };
    match k {
        TokenKind::Keyword(Keyword::Fn) if interface => fn_sig(p, m),
        TokenKind::Keyword(Keyword::Law) if interface => law_decl(p, m),
        TokenKind::Keyword(Keyword::Fn) => fn_decl(p, m, false),
        TokenKind::Keyword(Keyword::Let) => const_decl(p, m, false),
        _ => {
            m.abandon(p);
            p.error(if interface {
                "expected `fn` or `law`"
            } else {
                "expected `fn` or `let`"
            });
        }
    }
}

/// `FnSig = "fn" lower "(" [ Params ] ")" [ "->" Type ]`. No header region.
fn fn_sig(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    p.expect(TokenKind::Lower, "a function name");
    param_list(p, false);
    if p.eat_p(Punct::Arrow) {
        types::type_(p);
    }
    while stale_clause(p) {}
    m.complete(p, SyntaxKind::FnSig);
}

/// `LawDecl = "law" lower "(" Params ")" Block`.
fn law_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    p.expect(TokenKind::Lower, "a law name");
    param_list(p, true);
    stmts::block(p);
    m.complete(p, SyntaxKind::LawDecl);
}

/// The `Owner "."` of a function or constant that names its type, when one
/// starts here. A `constant`'s owner takes no parameters: they are parsed
/// and reported.
fn owner_dot(p: &mut Parser<'_>, constant: bool) {
    if !at_owner(p) {
        return;
    }
    owner(p, constant);
    p.expect_p(Punct::Dot);
}

/// `Owner = Upper [ TypeParams ]`. A qualified one, `other.Order`, is parsed
/// for the checker to report as misplaced.
fn owner(p: &mut Parser<'_>, constant: bool) {
    let m = p.start();
    if p.at(TokenKind::Lower) {
        types::qualifier(p, false);
    }
    p.bump();
    if p.at_p(Punct::Lt) {
        if constant {
            p.error("expected `.` (the type of a constant is named with no type parameters)");
        }
        types::type_params(p);
    }
    m.complete(p, SyntaxKind::Owner);
}

/// Whether an `Owner` and its `.` start at the current token. Without the
/// `.`, as in `fn Sum<T>(x: T)`, the name itself is the mistake. Reads at
/// most to the next `fn` name or `{`, so a file is read once.
fn at_owner(p: &Parser<'_>) -> bool {
    let is = |i: usize, x: Punct| p.cur.raw_kind(i) == TokenKind::Punct(x);
    // A line may end, or a comment stand, between any two of its tokens.
    let next = |i: usize| p.cur.index_from(i + 1, true);
    let mut i = p.cur.current_index();
    while p.cur.raw_kind(i) == TokenKind::Lower && is(next(i), Punct::Dot) {
        i = next(next(i));
    }
    if p.cur.raw_kind(i) != TokenKind::Upper {
        return false;
    }
    i = next(i);
    if !is(i, Punct::Lt) {
        return is(i, Punct::Dot);
    }
    let mut depth = 0usize;
    loop {
        match p.cur.raw_kind(i) {
            TokenKind::Punct(Punct::Lt) => depth += 1,
            TokenKind::Punct(Punct::Gt) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return is(next(i), Punct::Dot);
                }
            }
            TokenKind::Keyword(Keyword::Fn) if is(next(i), Punct::LParen) => {}
            TokenKind::Keyword(Keyword::SelfType | Keyword::Mut | Keyword::Take) => {}
            TokenKind::Eof | TokenKind::Keyword(_) | TokenKind::Punct(Punct::LBrace) => {
                return false;
            }
            _ => {}
        }
        i = next(i);
    }
}

/// `FnDecl = [ "pub" ] "fn" [ Owner "." ] lower [ TypeParams ] "(" [ Params ]
/// ")" [ "->" Type ] { Clause } Block`. The header, from `fn` to the body's
/// `{`, is an Insensitive region. A function of an old `impl` block, not
/// `top_level`, takes no owner.
fn fn_decl(p: &mut Parser<'_>, m: Marker, top_level: bool) {
    if p.interface {
        return fn_line(p, m);
    }
    p.eat_kw(Keyword::Pub);
    let opener = p.cur.current_index();
    let body = p.with_region(
        Mode::Insensitive,
        TokenKind::Punct(Punct::LBrace),
        Some(opener),
        |p| {
            p.expect_kw(Keyword::Fn);
            if top_level {
                owner_dot(p, false);
            }
            p.expect(TokenKind::Lower, "a function name");
            if p.at_p(Punct::Lt) {
                types::type_params(p);
            }
            param_list(p, false);
            if p.eat_p(Punct::Arrow) {
                types::type_(p);
            }
            loop {
                let c = p.start();
                if p.at_kw(Keyword::Requires) || p.at_kw(Keyword::Ensures) {
                    p.bump();
                    exprs::expr(p);
                } else {
                    c.abandon(p);
                    if !stale_clause(p) {
                        break;
                    }
                    continue;
                }
                c.complete(p, SyntaxKind::Clause);
            }
            header_body(p)
        },
    );
    if let Some(b) = body {
        stmts::block_rest(p, b);
    }
    m.complete(p, SyntaxKind::FnDecl);
}

/// A stale `noalloc` or `deprecated [ "use" FnPath ]` clause, as a `Clause`
/// for `crate::attrs` to report. False when none starts here.
fn stale_clause(p: &mut Parser<'_>) -> bool {
    let c = p.start();
    if p.at_word("noalloc") {
        p.bump();
    } else if p.at_word("deprecated") {
        p.bump();
        if p.at_word("use") {
            p.bump();
            fn_path(p);
        }
    } else {
        c.abandon(p);
        return false;
    }
    c.complete(p, SyntaxKind::Clause);
    true
}

/// A function in an interface file: `[ "pub" ] "fn" [ Owner "." ] lower
/// [ TypeParams ] "(" [ Params ] ")" [ "->" Type ]` on one line, with no
/// body.
fn fn_line(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Fn);
    owner_dot(p, false);
    p.expect(TokenKind::Lower, "a function name");
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    param_list(p, false);
    if p.eat_p(Punct::Arrow) {
        types::type_(p);
    }
    m.complete(p, SyntaxKind::FnDecl);
}

/// `AssocSig = Owner "." lower [ TypeParams ] "(" [ Params ] ")"
/// [ "->" Type ]`, or a constant's `Upper "." lower ":" Type`, in an
/// interface file.
fn assoc_line(p: &mut Parser<'_>, m: Marker) {
    let constant = p.nth_p(1, Punct::Dot) && p.nth_p(3, Punct::Colon);
    owner(p, constant);
    p.expect_p(Punct::Dot);
    p.expect(TokenKind::Lower, "a function name");
    if constant {
        p.bump();
        types::type_(p);
        m.complete(p, SyntaxKind::ConstDecl);
        return;
    }
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    param_list(p, false);
    if p.eat_p(Punct::Arrow) {
        types::type_(p);
    }
    m.complete(p, SyntaxKind::AssocSig);
}

/// The path after a stale `deprecated use`: names joined by dots, read
/// without judging its shape, since the fix keeps only its text
/// (`@deprecated("use a.B.c")`). Nothing when no name follows.
fn fn_path(p: &mut Parser<'_>) {
    let name = |k: TokenKind| matches!(k, TokenKind::Lower | TokenKind::Upper);
    if !name(p.current()) {
        return;
    }
    let m = p.start();
    p.bump();
    while p.at_p(Punct::Dot) && name(p.nth(1)) {
        p.bump();
        p.bump();
    }
    m.complete(p, SyntaxKind::FnPath);
}

/// The end of a `fn` header: bumps the body's `{` and returns the started
/// `Block`. The header closes without a body at the end of input, at an
/// enclosing closer, or at a line that starts with an item or statement
/// keyword: E0050 "expected a body", and `None`.
pub(crate) fn header_body(p: &mut Parser<'_>) -> Option<Marker> {
    if !p.at_p(Punct::LBrace) {
        if p.at_enclosing_closer() || p.at_region_break() {
            p.error("expected a body `{`");
            return None;
        }
        p.error("expected `{`");
        if !recover::skip_to_closer(p) {
            return None;
        }
    }
    let b = p.start();
    p.bump();
    Some(b)
}

/// `"(" [ Params ] ")"`, with `Params = Positional [ ";" Labeled ] | ";" Labeled`.
/// `Labeled` holds at least one parameter, and so do `Params` when
/// `required` (a `law`).
fn param_list(p: &mut Parser<'_>, required: bool) {
    let m = p.start();
    let close = TokenKind::Punct(Punct::RParen);
    p.delimited(Punct::LParen, close, Mode::Insensitive, |p| {
        let mut semi = false;
        let mut n = 0;
        loop {
            if p.at_p(Punct::Semi) {
                if semi {
                    p.error("expected a parameter (a parameter list has one `;` at most)");
                }
                semi = true;
                p.bump();
                p.empty_list(0, close, "a labeled parameter after `;`");
                continue;
            }
            if p.at_any_closer() || p.at_region_break() {
                break;
            }
            let before = p.cur.pos();
            param(p);
            if p.cur.pos() == before {
                break;
            }
            n += 1;
            if !(p.eat_p(Punct::Comma) || p.at_p(Punct::Semi)) {
                break;
            }
        }
        if required {
            p.empty_list(n, close, "a parameter");
        }
    });
    m.complete(p, SyntaxKind::ParamList);
}

/// `Param = [ Mode ] "self" | lower ":" [ Mode ] Type`.
fn param(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
        p.bump();
        p.expect_kw(Keyword::SelfValue);
    } else if p.at_kw(Keyword::SelfValue) {
        p.bump();
    } else {
        if !p.expect(TokenKind::Lower, "a parameter name") {
            m.abandon(p);
            return;
        }
        p.expect_p(Punct::Colon);
        if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
            p.bump();
        }
        types::type_(p);
    }
    m.complete(p, SyntaxKind::Param);
}

/// `ConstDecl = [ "pub" ] "let" [ Upper "." ] lower ":" Type "=" Expr`. In an
/// interface file the initializer is left out (`pub let pi: Float`). A
/// constant of an old `impl` block, not `top_level`, takes no owner.
fn const_decl(p: &mut Parser<'_>, m: Marker, top_level: bool) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Let);
    if top_level {
        owner_dot(p, true);
    }
    p.expect(TokenKind::Lower, "a constant name");
    p.expect_p(Punct::Colon);
    types::type_(p);
    if !p.interface || p.at_p(Punct::Eq) {
        p.expect_p(Punct::Eq);
        exprs::expr(p);
    }
    m.complete(p, SyntaxKind::ConstDecl);
}

/// `ForeignDecl`: a foreign function or a foreign resource type.
fn foreign_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Foreign);
    if p.eat_kw(Keyword::Fn) {
        p.expect(TokenKind::Lower, "a function name");
        param_list(p, false);
        if p.eat_p(Punct::Arrow) {
            types::type_(p);
        }
        while stale_clause(p) {}
    } else {
        p.expect_kw(Keyword::Resource);
        p.expect_kw(Keyword::Type);
        p.expect(TokenKind::Upper, "a type name");
    }
    p.expect_p(Punct::Eq);
    exprs::plain_string(p, "a foreign symbol");
    m.complete(p, SyntaxKind::ForeignDecl);
}

/// `BenchDecl = "bench" StringLit Block`. A stale `budget(...)` before the
/// block parses as `Budget` nodes, for `crate::attrs` to report.
fn bench_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    exprs::plain_string(p, "a bench name");
    if p.at_word("budget") && p.nth_p(1, Punct::LParen) {
        p.bump();
        stale_budget(p);
    }
    stmts::block(p);
    m.complete(p, SyntaxKind::BenchDecl);
}

/// `"(" Budget { "," Budget } ")"` of a stale `bench … budget(...)`.
fn stale_budget(p: &mut Parser<'_>) {
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            // The labels are judged once the fix has written `@budget`.
            comma_list(p, |p| {
                let m = p.start();
                if p.at(TokenKind::Lower) && p.nth_p(1, Punct::Colon) {
                    p.bump();
                    p.bump();
                }
                exprs::expr(p);
                m.complete(p, SyntaxKind::Budget);
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::super::Parser;
    use crate::lexer::lex;

    /// The recogniser calls `refine_def` only after it has seen `in`, `len`
    /// or `matching`, so no input reaches this message (D2, #33).
    #[test]
    fn refine_without_a_refinement_word() {
        let src = "Int";
        let lexed = lex(src);
        let mut p = Parser::new(src, &lexed.tokens, Vec::new(), false);
        p.root_region();
        super::refine_def(&mut p);
        let messages: Vec<&str> = p.diags.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            messages,
            ["expected `in`, `len` or `matching`, found the end of input"]
        );
    }
}
