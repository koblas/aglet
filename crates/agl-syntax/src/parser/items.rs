//! The file and its items (spec section 2 `File` to `BenchDecl`).
//!
//! A `///` line is consumed into the item it documents where an Item may
//! follow, and before `impl` and `interface` members (gap 8). Elsewhere it
//! stays trivia.

use super::{Marker, Mode, Parser, comma_list, exprs, recover, stmts, types};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

/// `File = ModuleDecl NL { ImportDecl NL } { Item NL }`.
pub(crate) fn file(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at_kw(Keyword::Module) {
        path_decl(p, SyntaxKind::ModuleDecl);
        recover::end_of_line(p, "the end of the line");
    } else {
        // phase B: E0054.
        p.error("expected `module`");
    }
    while p.at_kw(Keyword::Import) {
        p.release();
        // phase B: E0030 for `import x as y`.
        path_decl(p, SyntaxKind::ImportDecl);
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
    m.complete(p, kind);
}

fn item_seq(p: &mut Parser<'_>) {
    loop {
        let k = p.current();
        if k == TokenKind::Eof || k == p.closer() {
            break;
        }
        if k == TokenKind::Newline {
            p.bump();
            continue;
        }
        p.release();
        let before = p.cur.pos();
        item(p);
        if p.cur.pos() == before {
            recover::error_bump(p);
            continue;
        }
        recover::end_of_line(p, "the end of the item");
    }
}

/// Whether a doc comment may document what starts at the current token.
fn documentable(k: TokenKind) -> bool {
    matches!(
        k,
        TokenKind::Keyword(
            Keyword::Pub
                | Keyword::Type
                | Keyword::Resource
                | Keyword::Interface
                | Keyword::Impl
                | Keyword::Fn
                | Keyword::Let
                | Keyword::Foreign
        )
    )
}

fn item(p: &mut Parser<'_>) {
    let m = p.start();
    let k = p.current();
    if documentable(k) {
        p.bump_docs();
    }
    // phase B: E0060 for a `///` before `test`, `bench` or nothing.
    let k = match k {
        TokenKind::Keyword(Keyword::Pub) => match p.nth(1) {
            TokenKind::Keyword(Keyword::Opaque) => TokenKind::Keyword(Keyword::Type),
            other => other,
        },
        other => other,
    };
    match k {
        TokenKind::Keyword(Keyword::Type | Keyword::Resource) => type_decl(p, m),
        TokenKind::Keyword(Keyword::Interface) => interface_decl(p, m),
        TokenKind::Keyword(Keyword::Impl) => impl_decl(p, m),
        TokenKind::Keyword(Keyword::Fn) => fn_decl(p, m),
        TokenKind::Keyword(Keyword::Let) => const_decl(p, m),
        TokenKind::Keyword(Keyword::Foreign) => foreign_decl(p, m),
        TokenKind::Keyword(Keyword::Test | Keyword::Integration) => test_decl(p, m),
        TokenKind::Keyword(Keyword::Bench) => bench_decl(p, m),
        _ => {
            m.abandon(p);
            // phase B: E0025 and E0036 for `class`, `def` and the like.
            p.error("expected an item");
        }
    }
}

/// `[ "pub" [ "opaque" ] ] [ "resource" ] "type" Upper [ TypeParams ] "=" TypeDef`.
fn type_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.eat_kw(Keyword::Opaque);
    p.eat_kw(Keyword::Resource);
    p.expect_kw(Keyword::Type);
    p.expect(TokenKind::Upper, "a type name");
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    p.expect_p(Punct::Eq);
    type_def(p);
    m.complete(p, SyntaxKind::TypeDecl);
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
                    comma_list(p, field);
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
        TokenKind::Punct(Punct::Pipe) => sum_def(p),
        TokenKind::Upper if p.nth_p(1, Punct::Pipe) || p.nth_p(1, Punct::LParen) => {
            // phase B: one variant without its leading `|` is E0056.
            sum_def(p);
        }
        _ if refinement_ahead(p) => refine_def(p),
        _ => {
            // phase B: E0056 (type alias), with a review fix adding `|`.
            p.error("expected a record, a sum, `new` or a refinement");
            types::type_(p);
        }
    }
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
    if !p.expect(TokenKind::Lower, "a field name") {
        m.abandon(p);
        return;
    }
    p.expect_p(Punct::Colon);
    types::type_(p);
    m.complete(p, SyntaxKind::Field);
}

/// `SumDef = [ "|" ] Variant { "|" Variant }`.
fn sum_def(p: &mut Parser<'_>) {
    let m = p.start();
    p.eat_p(Punct::Pipe);
    variant(p);
    while p.eat_p(Punct::Pipe) {
        variant(p);
    }
    m.complete(p, SyntaxKind::SumDef);
}

/// `Variant = Upper [ "(" Fields ")" ]`.
fn variant(p: &mut Parser<'_>) {
    let m = p.start();
    p.expect(TokenKind::Upper, "a variant name");
    if p.at_p(Punct::LParen) {
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                comma_list(p, field);
            },
        );
    }
    m.complete(p, SyntaxKind::Variant);
}

/// `Type Refine`, with `Refine = "in" Range | "len" Range | "matching" TextLit`.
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
        exprs::expect_text(p);
    } else {
        p.error("expected `in`, `len` or `matching`");
    }
    m.complete(p, SyntaxKind::RefineDef);
}

/// `Range = [ Expr ] ( ".." | ".." "=" ) [ Expr ]`. A `..` at the end of a
/// line has no upper bound, so it does not continue the line.
fn range(p: &mut Parser<'_>) {
    let m = p.start();
    if !p.at_p(Punct::DotDot) && !p.at_p(Punct::DotDotEq) {
        exprs::expr(p);
    }
    if p.at_p(Punct::DotDot) || p.at_p(Punct::DotDotEq) {
        let next = p.cur.raw_kind(p.cur.current_index() + 1);
        let at_end = matches!(
            next,
            TokenKind::Newline | TokenKind::Comment | TokenKind::Eof
        );
        p.bump_as(!at_end);
        if !at_end && exprs::at_expr_start(p) {
            exprs::expr(p);
        }
    } else {
        p.error("expected `..` or `..=`");
    }
    m.complete(p, SyntaxKind::Range);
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

/// `"impl" [ TypeParams ] [ TypePath [ TypeArgs ] "for" ] Type "{" … "}"`.
fn impl_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    if p.at_p(Punct::Lt) {
        types::type_params(p);
    }
    types::type_(p);
    if p.eat_kw(Keyword::For) {
        types::type_(p);
    }
    members(p, false);
    m.complete(p, SyntaxKind::ImplDecl);
}

/// The members of an interface (`FnSig`, `LawDecl`) or of an impl
/// (`[ "pub" ] ( FnDecl | ConstDecl )`), one per line.
fn members(p: &mut Parser<'_>, interface: bool) {
    p.delimited(
        Punct::LBrace,
        TokenKind::Punct(Punct::RBrace),
        Mode::Sensitive,
        |p| loop {
            let k = p.current();
            if k == TokenKind::Eof || k == TokenKind::Punct(Punct::RBrace) {
                break;
            }
            if k == TokenKind::Newline {
                p.bump();
                continue;
            }
            p.release();
            let before = p.cur.pos();
            let m = p.start();
            p.bump_docs();
            let k = match k {
                TokenKind::Keyword(Keyword::Pub) if !interface => p.nth(1),
                other => other,
            };
            match k {
                TokenKind::Keyword(Keyword::Fn) if interface => fn_sig(p, m),
                TokenKind::Keyword(Keyword::Law) if interface => law_decl(p, m),
                TokenKind::Keyword(Keyword::Fn) => fn_decl(p, m),
                TokenKind::Keyword(Keyword::Let) => const_decl(p, m),
                _ => {
                    m.abandon(p);
                    p.error(if interface {
                        "expected `fn` or `law`"
                    } else {
                        "expected `fn` or `let`"
                    });
                }
            }
            if p.cur.pos() == before {
                recover::error_bump(p);
                continue;
            }
            recover::end_of_line(p, "the end of the member");
        },
    );
}

/// `FnSig = "fn" lower "(" [ Params ] ")" [ "->" Type ]`. No header region.
fn fn_sig(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    p.expect(TokenKind::Lower, "a function name");
    param_list(p);
    if p.eat_p(Punct::Arrow) {
        types::type_(p);
    }
    m.complete(p, SyntaxKind::FnSig);
}

/// `LawDecl = "law" lower "(" Params ")" Block`.
fn law_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    p.expect(TokenKind::Lower, "a law name");
    param_list(p);
    stmts::block(p);
    m.complete(p, SyntaxKind::LawDecl);
}

/// `FnDecl = [ "pub" ] "fn" lower [ TypeParams ] "(" [ Params ] ")"
/// [ "->" Type ] { Clause } Block`. The header, from `fn` to the body's
/// `{`, is an Insensitive region.
fn fn_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    let opener = p.cur.current_index();
    let body = p.with_region(
        Mode::Insensitive,
        TokenKind::Punct(Punct::LBrace),
        Some(opener),
        |p| {
            // phase B: the header also closes at a line that starts with an
            // item or statement keyword, with E0050 "expected a body".
            p.expect_kw(Keyword::Fn);
            p.expect(TokenKind::Lower, "a function name");
            if p.at_p(Punct::Lt) {
                types::type_params(p);
            }
            param_list(p);
            if p.eat_p(Punct::Arrow) {
                types::type_(p);
            }
            loop {
                let c = p.start();
                if p.at_kw(Keyword::Requires) || p.at_kw(Keyword::Ensures) {
                    p.bump();
                    exprs::expr(p);
                } else if p.at_kw(Keyword::Noalloc) {
                    p.bump();
                } else {
                    c.abandon(p);
                    break;
                }
                c.complete(p, SyntaxKind::Clause);
            }
            let b = p.start();
            p.expect_p(Punct::LBrace);
            b
        },
    );
    stmts::block_rest(p, body);
    m.complete(p, SyntaxKind::FnDecl);
}

/// `"(" [ Params ] ")"`, with `Params = Positional [ ";" Labeled ] | ";" Labeled`.
fn param_list(p: &mut Parser<'_>) {
    let m = p.start();
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            // phase B: a second `;` is E0050.
            loop {
                if p.eat_p(Punct::Semi) {
                    continue;
                }
                let k = p.current();
                if k == TokenKind::Eof || k == p.closer() {
                    break;
                }
                let before = p.cur.pos();
                param(p);
                if p.cur.pos() == before || !(p.eat_p(Punct::Comma) || p.at_p(Punct::Semi)) {
                    break;
                }
            }
        },
    );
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

/// `ConstDecl = [ "pub" ] "let" lower ":" Type "=" Expr`.
fn const_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Let);
    p.expect(TokenKind::Lower, "a constant name");
    p.expect_p(Punct::Colon);
    types::type_(p);
    p.expect_p(Punct::Eq);
    exprs::expr(p);
    m.complete(p, SyntaxKind::ConstDecl);
}

/// `ForeignDecl`: a foreign function or a foreign resource type.
fn foreign_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Pub);
    p.expect_kw(Keyword::Foreign);
    if p.eat_kw(Keyword::Fn) {
        p.expect(TokenKind::Lower, "a function name");
        param_list(p);
        if p.eat_p(Punct::Arrow) {
            types::type_(p);
        }
    } else {
        p.expect_kw(Keyword::Resource);
        p.expect_kw(Keyword::Type);
        p.expect(TokenKind::Upper, "a type name");
    }
    p.expect_p(Punct::Eq);
    exprs::expect_text(p);
    m.complete(p, SyntaxKind::ForeignDecl);
}

/// `TestDecl = [ "integration" ] "test" ( lower | TextLit ) Block`.
fn test_decl(p: &mut Parser<'_>, m: Marker) {
    p.eat_kw(Keyword::Integration);
    p.expect_kw(Keyword::Test);
    if p.at(TokenKind::Lower) {
        p.bump();
    } else {
        exprs::expect_text(p);
    }
    stmts::block(p);
    m.complete(p, SyntaxKind::TestDecl);
}

/// `BenchDecl = "bench" TextLit "budget" "(" Budget { "," Budget } ")" Block`.
fn bench_decl(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    exprs::expect_text(p);
    p.expect_kw(Keyword::Budget);
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                let m = p.start();
                if ["time", "allocs", "bytes", "copied"]
                    .iter()
                    .any(|w| p.at_word(w))
                {
                    p.bump();
                } else {
                    m.abandon(p);
                    p.error("expected `time`, `allocs`, `bytes` or `copied`");
                    return;
                }
                p.expect_p(Punct::Colon);
                exprs::expr(p);
                m.complete(p, SyntaxKind::Budget);
            });
        },
    );
    stmts::block(p);
    m.complete(p, SyntaxKind::BenchDecl);
}
