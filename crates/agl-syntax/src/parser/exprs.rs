//! Expressions (spec section 2 `Expr` to `Primary`, `If`, `Match`,
//! `Lambda`, and string literals).
//!
//! Binary operators use one precedence-climbing loop, so a chain such as
//! `a + b + c` is built by `precede` without recursion. An `else if` chain
//! is built in a loop too.

use super::{
    Completed, LineEnd, Mode, Parser, RegionKind, comma_list, idioms, items, line_seq, patterns,
    recover, stmts, types,
};
use crate::diag::{Applicability, Diagnostic, Edit, Fix};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

pub(crate) fn expr(p: &mut Parser<'_>) -> Option<Completed> {
    expr_bp(p, 1)
}

/// Binding power of a binary operator, lowest first (section 7).
pub(crate) fn binop(k: TokenKind) -> Option<u8> {
    let TokenKind::Punct(op) = k else { return None };
    Some(match op {
        Punct::OrOr => 1,
        Punct::AndAnd => 2,
        Punct::EqEq | Punct::NotEq | Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => 3,
        Punct::Plus | Punct::Minus => 4,
        Punct::Star | Punct::Slash | Punct::Percent => 5,
        _ => return None,
    })
}

/// The level of the comparison operators, which do not chain.
pub(crate) const COMPARISON: u8 = 3;

/// A lexer error token in operator position with an operand after it on
/// its line acts as a binary operator of the lowest precedence (`x += 1`).
const ERROR_BINARY: u8 = 1;

fn expr_bp(p: &mut Parser<'_>, min: u8) -> Option<Completed> {
    let start = p.cur.current_index();
    let mut lhs = unary(p)?;
    // Where the right operand of the comparison just built starts.
    let mut compared: Option<usize> = None;
    // One E0038 or E0042 per chain of operators.
    let mut string_op = false;
    loop {
        let k = p.current();
        let prec = match binop(k) {
            Some(prec) => prec,
            None if k == TokenKind::Error && operand_after(p, p.cur.current_index()) => {
                ERROR_BINARY
            }
            None => break,
        };
        if prec < min {
            break;
        }
        if prec == COMPARISON
            && let Some(b) = compared
        {
            chained(p, start, b);
        }
        let lhs_string = is_string(p, &lhs);
        let op = p.cur.current_index();
        let m = lhs.precede(p);
        p.bump();
        let rhs = p.cur.current_index();
        let rhs_string = expr_bp(p, prec + 1).is_some_and(|c| is_string(p, &c));
        if !string_op
            && let TokenKind::Punct(o) = k
            && let Some((code, msg)) = idioms::string_operator(o, lhs_string, rhs_string)
        {
            string_op = true;
            p.report(Diagnostic::error(code, p.span_at(op), msg));
        }
        lhs = m.complete(p, SyntaxKind::BinExpr);
        compared = (prec == COMPARISON).then_some(rhs);
    }
    Some(lhs)
}

/// E0052 at the comparison operator at the cursor, whose left operand is
/// the comparison from raw token `a` with right operand from raw token `b`
/// to the last token bumped. Review fixes: compare each pair with `&&`, or
/// parenthesise the first comparison.
fn chained(p: &mut Parser<'_>, a: usize, b: usize) {
    let op = p.cur.current_index();
    let b_end = p.last_tok.unwrap_or(b).max(b);
    let b_span = p.span_between(b, b_end);
    let b_text = p
        .src
        .get(b_span.start as usize..b_span.end as usize)
        .unwrap_or_default()
        .to_string();
    let at = |n: u32| Span::new(n as usize, n as usize);
    let a_start = p.span_at(a).start;
    let d = Diagnostic::error(
        "syntax-comparison-chain-forbidden",
        p.span_at(op),
        "comparisons do not chain: compare each pair and join them with `&&`",
    )
    .with_fix(
        "compare each pair with `&&`",
        Applicability::Review,
        vec![Edit {
            span: at(b_span.end),
            replace: format!(" && {b_text}"),
        }],
    )
    .with_fix(
        "parenthesise the first comparison",
        Applicability::Review,
        vec![
            Edit {
                span: at(a_start),
                replace: "(".to_string(),
            },
            Edit {
                span: at(b_span.end),
                replace: ")".to_string(),
            },
        ],
    );
    p.report(d);
}

/// Whether an operand starts after raw token `i` on the same line, past an
/// optional `mut` or `take`.
fn operand_after(p: &Parser<'_>, i: usize) -> bool {
    let Some(mut j) = p.cur.next_on_line(i) else {
        return false;
    };
    if matches!(
        p.cur.raw_kind(j),
        TokenKind::Keyword(Keyword::Mut | Keyword::Take)
    ) {
        let Some(k) = p.cur.next_on_line(j) else {
            return false;
        };
        j = k;
    }
    starts_expr(p.cur.raw_kind(j))
}

/// `Unary = [ "-" | "!" ] Postfix`. A prefix does not continue a line. A
/// lexer error token here is a prefix when an operand follows it on its
/// line (`&x`, `&mut x`), and otherwise the whole operand (`'a'`).
fn unary(p: &mut Parser<'_>) -> Option<Completed> {
    if p.at_p(Punct::Minus) || p.at_p(Punct::Bang) {
        let m = p.start();
        p.bump_as(false);
        if p.at_p(Punct::Minus) || p.at_p(Punct::Bang) {
            p.error("expected an operand (one prefix operator at most)");
            p.bump_as(false);
        }
        postfix(p);
        return Some(m.complete(p, SyntaxKind::PrefixExpr));
    }
    if p.at(TokenKind::Error) {
        let m = p.start();
        if operand_after(p, p.cur.current_index()) {
            p.bump_as(false);
            if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
                p.bump();
            }
            postfix(p);
            return Some(m.complete(p, SyntaxKind::PrefixExpr));
        }
        p.bump();
        let lhs = m.complete(p, SyntaxKind::ErrorExpr);
        return Some(postfix_rest(p, lhs));
    }
    postfix(p)
}

fn postfix(p: &mut Parser<'_>) -> Option<Completed> {
    let lhs = primary(p)?;
    Some(postfix_rest(p, lhs))
}

fn postfix_rest(p: &mut Parser<'_>, lhs: Completed) -> Completed {
    let mut lhs = lhs;
    loop {
        match p.current() {
            TokenKind::Punct(Punct::Dot) => {
                let m = lhs.precede(p);
                p.bump();
                if p.at(TokenKind::Lower) || p.at(TokenKind::Upper) {
                    p.bump();
                } else if p.at(TokenKind::Keyword(Keyword::Take)) {
                    // E0040: the keyword stays the member, so the call
                    // after it still parses.
                    p.error("expected a field or method name");
                    p.bump();
                } else {
                    p.error("expected a field or method name");
                }
                lhs = m.complete(p, SyntaxKind::FieldExpr);
            }
            TokenKind::Punct(Punct::LParen) => {
                let m = lhs.precede(p);
                args(p);
                lhs = m.complete(p, SyntaxKind::CallExpr);
            }
            TokenKind::Punct(Punct::Lt)
                if matches!(
                    lhs.kind(p),
                    Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
                ) && generic_call_ahead(p) =>
            {
                let m = lhs.precede(p);
                types::type_args(p);
                args(p);
                lhs = m.complete(p, SyntaxKind::CallExpr);
            }
            TokenKind::Punct(Punct::Question) => {
                let m = lhs.precede(p);
                p.bump();
                lhs = m.complete(p, SyntaxKind::TryExpr);
            }
            // With no operand after it, a lexer error token is a postfix.
            TokenKind::Error if !operand_after(p, p.cur.current_index()) => {
                let m = lhs.precede(p);
                p.bump();
                lhs = m.complete(p, SyntaxKind::ErrorExpr);
            }
            _ => break,
        }
    }
    lhs
}

/// IMP-2: the `<` at the cursor opens type arguments only when they parse
/// as types and the next token, under the current region's newline rule,
/// is `(`.
fn generic_call_ahead(p: &mut Parser<'_>) -> bool {
    let at = p.cur.current_index();
    match p.recog.type_args_end(p.tokens, at) {
        Ok(end) => p.cur.kind_from(end, false) == TokenKind::Punct(Punct::LParen),
        Err(too_deep) => too_deep,
    }
}

/// `Args = "(" [ Arg { "," Arg } [ "," ".." Expr ] [ "," ] ] ")"`. A base
/// `.. Expr` that is not last, or that no argument comes before, is kept and
/// reported once for the call.
fn args(p: &mut Parser<'_>) {
    let m = p.start();
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            let mut base = None;
            let mut reported = false;
            let (count, _) = comma_list(p, |p| {
                if let Some(at) = base.filter(|_| !reported) {
                    reported = true;
                    let why = "`..` stands for the remaining fields, so the base comes last";
                    p.report(base_misplaced(p, at, why));
                }
                if p.at_p(Punct::DotDot) {
                    let at = p.cur.current_index();
                    if arg_rest(p) {
                        base = Some(at);
                    }
                    return;
                }
                let m = p.start();
                if p.at(TokenKind::Lower) && p.nth_p(1, Punct::Colon) {
                    p.bump();
                    p.bump();
                }
                if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
                    p.bump();
                }
                if expr(p).is_none() {
                    m.abandon(p);
                    return;
                }
                m.complete(p, SyntaxKind::Arg);
            });
            if let Some(at) = base.filter(|_| count == 1) {
                let why = "`..` stands for the remaining fields, so at least one field is \
                           written before the base";
                p.report(base_misplaced(p, at, why));
            }
        },
    );
    m.complete(p, SyntaxKind::ArgList);
}

/// `".." Expr`, the base of a record update. It is only read, so a mode
/// before it is reported and skipped. False when no expression follows.
fn arg_rest(p: &mut Parser<'_>) -> bool {
    let m = p.start();
    p.bump();
    let mode = p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take);
    if mode {
        p.error("expected a value after `..`, which takes no mode");
        p.bump();
    }
    let found = at_expr_start(p);
    if found {
        expr(p);
    } else if !mode {
        p.error("expected a value after `..`");
    }
    m.complete(p, SyntaxKind::ArgRest);
    found
}

fn base_misplaced(p: &Parser<'_>, at: usize, why: &str) -> Diagnostic {
    Diagnostic::error("syntax-rest-pattern-misplaced", p.span_at(at), why)
}

/// Whether the current token can start an expression.
pub(crate) fn at_expr_start(p: &Parser<'_>) -> bool {
    starts_expr(p.current())
}

/// Whether a token of this kind can start an expression.
pub(crate) fn starts_expr(k: TokenKind) -> bool {
    match k {
        TokenKind::Int
        | TokenKind::Float
        | TokenKind::Char
        | TokenKind::StrStart(_)
        | TokenKind::Lower
        | TokenKind::Upper => true,
        TokenKind::Keyword(k) => matches!(
            k,
            Keyword::True
                | Keyword::False
                | Keyword::SelfValue
                | Keyword::Todo
                | Keyword::If
                | Keyword::Match
                | Keyword::Select
                | Keyword::Fn
        ),
        TokenKind::Punct(op) => matches!(
            op,
            Punct::LParen | Punct::LBracket | Punct::Minus | Punct::Bang
        ),
        _ => false,
    }
}

fn primary(p: &mut Parser<'_>) -> Option<Completed> {
    let leaf = |p: &mut Parser<'_>, kind| {
        let m = p.start();
        p.bump();
        Some(m.complete(p, kind))
    };
    // No attribute sits on an expression: it is read, for `crate::attrs`
    // to report, and the operand after it parses as usual.
    while p.at_p(Punct::At) {
        super::attrs::attribute(p);
    }
    match p.current() {
        TokenKind::Int | TokenKind::Float | TokenKind::Char => leaf(p, SyntaxKind::Literal),
        TokenKind::Keyword(Keyword::True | Keyword::False) => leaf(p, SyntaxKind::Literal),
        TokenKind::Lower | TokenKind::Upper | TokenKind::Keyword(Keyword::SelfValue) => {
            leaf(p, SyntaxKind::NameExpr)
        }
        TokenKind::Keyword(Keyword::Todo) => leaf(p, SyntaxKind::TodoExpr),
        TokenKind::StrStart(_) => Some(string_lit(p)),
        TokenKind::Punct(Punct::LParen) => Some(paren(p)),
        TokenKind::Punct(Punct::LBracket) => Some(list(p)),
        TokenKind::Keyword(Keyword::If) => Some(if_expr(p)),
        TokenKind::Keyword(Keyword::Match) => Some(match_expr(p)),
        TokenKind::Keyword(Keyword::Select) => Some(select_expr(p)),
        TokenKind::Keyword(Keyword::Fn) => Some(lambda(p)),
        _ => {
            p.error("expected an expression");
            None
        }
    }
}

/// A string literal in any form (section 1), with its placeholders.
/// Tokens the lexer turned into errors (E0005, E0007) stay inside it.
pub(crate) fn string_lit(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.bump();
    loop {
        match p.current() {
            TokenKind::StrPart | TokenKind::Error => p.bump(),
            TokenKind::InterpOpen => placeholder(p),
            TokenKind::StrEnd => {
                p.bump();
                break;
            }
            // The lexer reported the broken literal.
            _ => break,
        }
    }
    m.complete(p, SyntaxKind::StringLit)
}

/// `{expr}`. The lexer closed it on its line; anything inside that is not
/// exactly one expression is one E0007 (L-24) in place of the parse
/// errors it raised.
fn placeholder(p: &mut Parser<'_>) {
    let i = p.start();
    let opener = p.cur.current_index();
    p.bump();
    let before = p.diags.len();
    p.with_region(
        Mode::Insensitive,
        TokenKind::InterpClose,
        Some(opener),
        |p| {
            expr(p);
            p.expect_closer(TokenKind::InterpClose);
        },
    );
    // Only the syntax errors inside become the one E0007; a diagnostic of
    // another kind there (a foreign idiom, say) is its own cause and stays.
    let syntax = |d: &Diagnostic| {
        d.code == "syntax-delimiter-not-closed" || crate::codes::UNEXPECTED_TOKEN.contains(&d.code)
    };
    if p.diags
        .get(before..)
        .is_some_and(|ds| ds.iter().any(syntax))
    {
        let mut i = before;
        while i < p.diags.len() {
            if p.diags.get(i).is_some_and(syntax) {
                p.diags.remove(i);
            } else {
                i += 1;
            }
        }
        let end = p.last_tok.unwrap_or(opener).max(opener);
        p.diags.push(Diagnostic::error(
            "lex-placeholder-invalid",
            p.span_between(opener, end),
            "a placeholder holds exactly one expression; bind anything larger to a name first",
        ));
    }
    i.complete(p, SyntaxKind::Interp);
}

/// Whether the node `c` is a string literal.
pub(crate) fn is_string(p: &Parser<'_>, c: &Completed) -> bool {
    p.node_kind(c) == Some(SyntaxKind::StringLit)
}

/// A string literal where the grammar requires one, in either form.
pub(crate) fn expect_string(p: &mut Parser<'_>) {
    if matches!(p.current(), TokenKind::StrStart(_)) {
        string_lit(p);
    } else {
        p.error("expected a string literal");
    }
}

/// A string literal that must be plain (P-23): `what` (a `matching`
/// pattern, a foreign symbol, a test or bench name, a literal pattern) is
/// a constant. An `f` literal there is E0050 when it has a placeholder;
/// one with none already has E0006, whose fix removes the `f`.
pub(crate) fn plain_string(p: &mut Parser<'_>, what: &str) -> Option<Completed> {
    let TokenKind::StrStart(form) = p.current() else {
        p.error("expected a string literal");
        return None;
    };
    let start = p.cur.current_index();
    let lit = string_lit(p);
    let end = p.last_tok.unwrap_or(start);
    let embeds = (start..=end)
        .any(|i| matches!(p.cur.raw_kind(i), TokenKind::InterpOpen | TokenKind::Error));
    if form.embeds() && embeds {
        let d = Diagnostic::error(
            "syntax-literal-not-plain",
            p.span_between(start, end),
            format!("{what} must be a plain string literal; it cannot embed values"),
        );
        p.report(d);
    }
    Some(lit)
}

/// `()`, `( Expr )` or a tuple.
fn paren(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    let (n, trailing) = p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                expr(p);
            })
        },
    );
    let kind = match n {
        0 => SyntaxKind::UnitExpr,
        1 => {
            one_tuple(p, trailing);
            SyntaxKind::ParenExpr
        }
        _ => SyntaxKind::TupleExpr,
    };
    m.complete(p, kind)
}

/// E0050 at the trailing comma of a parenthesised form with one element:
/// tuples have two or more, and `(x)` is already one spelling.
pub(crate) fn one_tuple(p: &mut Parser<'_>, trailing: Option<usize>) {
    if let Some(c) = trailing {
        let d = Diagnostic::error(
            "syntax-tuple-element-missing",
            p.span_at(c),
            "unexpected `,`: a tuple has two or more elements, so one element in parentheses \
             takes no comma",
        );
        p.report(d);
    }
}

fn list(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.delimited(
        Punct::LBracket,
        TokenKind::Punct(Punct::RBracket),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                expr(p);
            });
        },
    );
    m.complete(p, SyntaxKind::ListExpr)
}

/// `If = "if" Expr Block [ "else" ( If | Block ) ]`, an `else if` chain
/// built in a loop.
fn if_expr(p: &mut Parser<'_>) -> Completed {
    let first = p.start();
    let mut inner = Vec::new();
    if_head(p);
    loop {
        // In a select body, `else =>` starts the next arm, not an else
        // branch (RS-8).
        if !p.at_kw(Keyword::Else) || (p.in_select_body() && p.nth_p(1, Punct::FatArrow)) {
            break;
        }
        p.bump();
        // `else =>` outside a select: neither a branch nor an arm. Reported
        // here, since the idiom check would read `=>` as a foreign lambda.
        if p.at_p(Punct::FatArrow) {
            let d = Diagnostic::error(
                "syntax-token-unexpected",
                p.span_at(p.cur.current_index()),
                "expected `{` or `if` after `else`, found `=>`: only a select has an `else =>` arm, and a match's catch-all arm is `_ =>`",
            );
            p.report(d);
            break;
        }
        if !p.at_kw(Keyword::If) {
            stmts::block(p);
            break;
        }
        inner.push(p.start());
        if_head(p);
    }
    while let Some(m) = inner.pop() {
        m.complete(p, SyntaxKind::IfExpr);
    }
    first.complete(p, SyntaxKind::IfExpr)
}

/// `"if" Expr Block`.
fn if_head(p: &mut Parser<'_>) {
    p.bump();
    nested_expr(p);
    stmts::block(p);
}

/// An expression that opens no region but nests (an `if` condition, a
/// `match` scrutinee): it counts one level of depth, so `if if if …` meets
/// the limit.
fn nested_expr(p: &mut Parser<'_>) {
    p.enter_depth();
    expr(p);
    p.leave_depth();
}

/// `Match = "match" Expr "{" { Pattern "=>" ( Expr | Block | Jump ) "," } "}"`.
fn match_expr(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.bump();
    nested_expr(p);
    p.delimited(
        Punct::LBrace,
        TokenKind::Punct(Punct::RBrace),
        Mode::Sensitive,
        |p| {
            p.mark_if_unclosed(RegionKind::Arms);
            let mut comma = None;
            line_seq(p, LineEnd::Arm, |p| arm(p, &mut comma));
        },
    );
    m.complete(p, SyntaxKind::MatchExpr)
}

/// One arm. `comma` is the E0053 already reported in this match, which a
/// later missing `,` adds its edit to, and whether its fix still applies.
fn arm(p: &mut Parser<'_>, comma: &mut Option<(usize, bool)>) {
    let m = p.start();
    if patterns::pattern(p).is_none() {
        m.abandon(p);
        return;
    }
    arm_body(p, Arms::Match, comma);
    m.complete(p, SyntaxKind::MatchArm);
}

/// Which list of arms an arm belongs to: the word for messages, and what
/// starts the next arm.
#[derive(Clone, Copy)]
enum Arms {
    Match,
    Select,
}

impl Arms {
    fn word(self) -> &'static str {
        match self {
            Arms::Match => "match",
            Arms::Select => "select",
        }
    }

    fn starts_arm(self, k: TokenKind) -> bool {
        match self {
            Arms::Match => patterns::starts_pattern(k),
            Arms::Select => matches!(
                k,
                TokenKind::Lower | TokenKind::Wildcard | TokenKind::Keyword(Keyword::Else)
            ),
        }
    }
}

/// `"=>" ( Expr | Block | Jump ) ","`, the end of a match or select arm.
fn arm_body(p: &mut Parser<'_>, arms: Arms, comma: &mut Option<(usize, bool)>) {
    p.expect_p(Punct::FatArrow);
    if p.at_p(Punct::LBrace) {
        stmts::block(p);
    } else if !jump(p) {
        expr(p);
    }
    if !p.eat_p(Punct::Comma) {
        // A body in the arm was reported unclosed here: that E0051 is the
        // cause, and the line belongs to an enclosing region (note 053).
        if p.unwound_here() {
            return;
        }
        let next_else = p.at_kw(Keyword::Else) && p.nth_p(1, Punct::FatArrow);
        if p.at(TokenKind::Newline) || p.at_any_closer() || next_else {
            missing_comma(p, arms, comma);
        } else {
            p.error(&format!("expected `,` after the {} arm", arms.word()));
            recover::skip_arm(p);
        }
    }
}

/// `Select = "select" "{" { SelArm "," } "}"` (section 11). Which arms
/// are channel operations, and where an `else` may stand, are the
/// checker's (E0620, E0622).
fn select_expr(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.bump();
    p.delimited(
        Punct::LBrace,
        TokenKind::Punct(Punct::RBrace),
        Mode::Sensitive,
        |p| {
            let unclosed = p.body_unclosed();
            p.cur.mark_kind(RegionKind::Select { unclosed });
            let mut comma = None;
            let mut last_else = None;
            line_seq(p, LineEnd::Arm, |p| {
                select_arm(p, &mut comma, &mut last_else)
            });
        },
    );
    m.complete(p, SyntaxKind::SelectExpr)
}

/// E0050 when a select arm's expression or guard is missing before its
/// `=>`. Reported here rather than by `expr`, whose idiom check would read
/// the `=>` as a foreign lambda (E0035).
fn missing_arm_expr(p: &mut Parser<'_>) -> bool {
    if !p.at_p(Punct::FatArrow) {
        return false;
    }
    let d = Diagnostic::error(
        "syntax-token-unexpected",
        p.span_at(p.cur.current_index()),
        "expected an expression, found `=>`",
    );
    p.report(d);
    true
}

/// E0050 at an `else` arm that another arm follows (RS-5). Arms other
/// than `else` are tried in no order (section 11, rule 6), so `else` is
/// written last and at most once, and each select has one spelling.
fn else_not_last(p: &mut Parser<'_>, last_else: &mut Option<usize>) {
    if let Some(at) = last_else.take() {
        let d = Diagnostic::error(
            "syntax-select-else-misplaced",
            p.span_at(at),
            "the `else` arm of a `select` is written last, and only once",
        );
        p.report_rule(d);
    }
}

/// `SelArm = ( lower | "_" ) "=" Postfix [ "if" Expr ] "=>" ( Expr | Block
/// | Jump ) | "else" "=>" ( Expr | Block | Jump )`, with its `,`.
fn select_arm(
    p: &mut Parser<'_>,
    comma: &mut Option<(usize, bool)>,
    last_else: &mut Option<usize>,
) {
    let m = p.start();
    if p.at_kw(Keyword::Else) {
        else_not_last(p, last_else);
        *last_else = Some(p.cur.current_index());
        p.bump();
        arm_body(p, Arms::Select, comma);
        m.complete(p, SyntaxKind::SelectElse);
        return;
    }
    let binder = match p.current() {
        TokenKind::Lower => SyntaxKind::BindPat,
        TokenKind::Wildcard => SyntaxKind::WildcardPat,
        _ => {
            p.error("expected a name, `_` or `else` to start the select arm");
            m.abandon(p);
            return;
        }
    };
    else_not_last(p, last_else);
    let b = p.start();
    p.bump();
    b.complete(p, binder);
    if !p.expect_p(Punct::Eq) {
        recover::skip_arm(p);
        m.complete(p, SyntaxKind::SelectArm);
        return;
    }
    if !missing_arm_expr(p) {
        postfix(p);
    }
    // A guard on the next line: one E0050 at the line end, then the guard
    // and the body parse as one arm (#179).
    if p.at(TokenKind::Newline) && p.nth(1) == TokenKind::Keyword(Keyword::If) {
        p.error("expected `if` or `=>` on the same line");
        p.bump();
    }
    if p.at_kw(Keyword::If) {
        let g = p.start();
        p.bump();
        if !missing_arm_expr(p) {
            nested_expr(p);
        }
        g.complete(p, SyntaxKind::SelectGuard);
    }
    if !p.at_p(Punct::FatArrow) {
        p.error("expected `=>`");
        recover::skip_arm(p);
        m.complete(p, SyntaxKind::SelectArm);
        return;
    }
    arm_body(p, Arms::Select, comma);
    m.complete(p, SyntaxKind::SelectArm);
}

/// E0053. Every arm of one match or select that lacks its `,` adds to one
/// diagnostic, whose safe fix adds the `,` after each such arm's last
/// token. If any such arm is followed by a line that starts no arm,
/// the diagnostic has no fix: adding the `,` there would leave that line's
/// error, and a safe fix must clear its diagnostic.
fn missing_comma(p: &mut Parser<'_>, arms: Arms, comma: &mut Option<(usize, bool)>) {
    let Some(last) = p.last_tok else { return };
    let end = p.span_at(last).end as usize;
    let next = if p.at(TokenKind::Newline) {
        p.nth(1)
    } else {
        p.current()
    };
    // An arm the indentation puts outside the body whose `}` is missing
    // is not an arm: that body's E0051 is the cause (note 067).
    if next == TokenKind::Punct(Punct::RBrace) && p.stmt_outside_body() {
        return;
    }
    let fixable = p.at_any_closer() || arms.starts_arm(next);
    let edit = Edit {
        span: Span::new(end, end),
        replace: ",".to_string(),
    };
    if let Some((at, still)) = comma.as_mut() {
        if let Some(d) = p.diags.get_mut(*at) {
            *still = *still && fixable;
            match d.fixes.first_mut() {
                Some(f) if *still => f.edits.push(edit),
                _ => d.fixes.clear(),
            }
            // This arm's fault is reported, in the merged E0053: hold what
            // follows, as for the first arm.
            p.comma_end = Some((*at, end));
            p.holding = true;
        }
        return;
    }
    let mut d = Diagnostic::error(
        "syntax-arm-comma-missing",
        Span::new(end, end),
        format!(
            "every {} arm ends with `,`, the last one included",
            arms.word()
        ),
    );
    if fixable {
        d.fixes.push(add_comma(vec![edit]));
    }
    let at = p.diags.len();
    if p.report(d) {
        *comma = Some((at, fixable));
        p.comma_end = Some((at, end));
    }
}

fn add_comma(edits: Vec<Edit>) -> Fix {
    Fix {
        title: "add `,`".to_string(),
        applicability: Applicability::Safe,
        edits,
    }
}

/// `Jump = "return" [ Expr ] | "break" [ lower ] | "continue" [ lower ]`.
/// A jump's name is on the jump's line. False when the current token
/// starts none.
pub(crate) fn jump(p: &mut Parser<'_>) -> bool {
    let kind = match p.current() {
        TokenKind::Keyword(Keyword::Return) => SyntaxKind::ReturnStmt,
        TokenKind::Keyword(Keyword::Break) => SyntaxKind::BreakStmt,
        TokenKind::Keyword(Keyword::Continue) => SyntaxKind::ContinueStmt,
        _ => return false,
    };
    if kind != SyntaxKind::ReturnStmt && p.loops == 0 {
        stray_jump(p, kind == SyntaxKind::BreakStmt);
    }
    let m = p.start();
    let kw = p.cur.current_index();
    p.bump();
    if kind == SyntaxKind::ReturnStmt {
        if at_expr_start(p) {
            expr(p);
        }
    } else if p.cur.next_on_line(kw) == Some(p.cur.current_index())
        && p.current() == TokenKind::Lower
    {
        p.bump();
    }
    m.complete(p, kind);
    true
}

/// E0061 at the current `break` or `continue`: no loop encloses it within
/// its function or lambda (spec section 7).
fn stray_jump(p: &mut Parser<'_>, is_break: bool) {
    let word = if is_break { "break" } else { "continue" };
    let d = Diagnostic::error(
        "syntax-enclosing-loop-missing",
        p.span_at(p.cur.current_index()),
        format!(
            "`{word}` is outside a loop: it acts on the innermost loop of its own function or \
             lambda, and a lambda cannot leave a loop around it"
        ),
    );
    p.report_rule(d);
}

/// `Lambda = "fn" "(" [ LamParam { "," LamParam } ] ")" [ "->" Type ] Block`.
/// The header, from `fn` to the body's `{`, is an Insensitive region.
fn lambda(p: &mut Parser<'_>) -> Completed {
    // A loop around the lambda is not one its body can leave.
    let loops = std::mem::take(&mut p.loops);
    let m = p.start();
    let opener = p.cur.current_index();
    let body = p.with_region(
        Mode::Insensitive,
        TokenKind::Punct(Punct::LBrace),
        Some(opener),
        |p| {
            p.bump();
            let params = p.start();
            p.delimited(
                Punct::LParen,
                TokenKind::Punct(Punct::RParen),
                Mode::Insensitive,
                |p| {
                    comma_list(p, lam_param);
                },
            );
            params.complete(p, SyntaxKind::LamParamList);
            if p.eat_p(Punct::Arrow) {
                types::type_(p);
            }
            items::header_body(p)
        },
    );
    if let Some(b) = body {
        stmts::block_rest(p, b);
    }
    p.loops = loops;
    m.complete(p, SyntaxKind::Lambda)
}

/// `LamParam = [ Mode ] lower [ ":" Type ] | "(" Pattern "," Pattern { "," Pattern } ")"`.
fn lam_param(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at_p(Punct::LParen) {
        patterns::pattern(p);
    } else {
        if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
            p.bump();
        }
        if !p.expect(TokenKind::Lower, "a parameter name") {
            m.abandon(p);
            return;
        }
        if p.eat_p(Punct::Colon) {
            types::type_(p);
        }
    }
    m.complete(p, SyntaxKind::LamParam);
}
