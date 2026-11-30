//! Tokens (spec section 1).

use crate::span::Span;

macro_rules! word_enum {
    ($(#[$m:meta])* $name:ident { $( $variant:ident = $text:literal, )* }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $( $variant, )* }

        impl $name {
            pub const ALL: &[$name] = &[ $( $name::$variant, )* ];

            pub fn as_str(self) -> &'static str {
                match self { $( $name::$variant => $text, )* }
            }

            pub fn from_word(s: &str) -> Option<$name> {
                match s { $( $text => Some($name::$variant), )* _ => None }
            }
        }
    };
}

word_enum! {
    /// Reserved words. `result`, `old`, `len` and `matching` are contextual
    /// and lex as ordinary names.
    Keyword {
        Module = "module", Import = "import", Pub = "pub", Opaque = "opaque",
        Resource = "resource", Type = "type", New = "new", Interface = "interface",
        Impl = "impl", For = "for", Fn = "fn", Let = "let", Var = "var", Mut = "mut",
        Take = "take", If = "if", Else = "else", Match = "match", Is = "is", In = "in",
        While = "while", Return = "return", Break = "break", Continue = "continue",
        Assert = "assert", Todo = "todo", Test = "test", Integration = "integration",
        Expect = "expect", Forall = "forall", Bench = "bench", Budget = "budget",
        Requires = "requires", Ensures = "ensures", Noalloc = "noalloc", Law = "law",
        Foreign = "foreign", True = "true", False = "false", SelfValue = "self",
        SelfType = "Self",
    }
}

word_enum! {
    Punct {
        Plus = "+", Minus = "-", Star = "*", Slash = "/", Percent = "%",
        EqEq = "==", NotEq = "!=", Lt = "<", Le = "<=", Gt = ">", Ge = ">=",
        AndAnd = "&&", OrOr = "||", Bang = "!", Question = "?", Eq = "=",
        DotDot = "..", DotDotEq = "..=", Arrow = "->", FatArrow = "=>", Pipe = "|",
        Dot = ".", Comma = ",", Colon = ":", Semi = ";",
        LParen = "(", RParen = ")", LBracket = "[", RBracket = "]",
        LBrace = "{", RBrace = "}",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DurationUnit {
    Ns,
    Us,
    Ms,
    S,
    Min,
    H,
}

impl DurationUnit {
    pub fn from_suffix(s: &str) -> Option<Self> {
        Some(match s {
            "ns" => Self::Ns,
            "us" => Self::Us,
            "ms" => Self::Ms,
            "s" => Self::S,
            "min" => Self::Min,
            "h" => Self::H,
            _ => return None,
        })
    }

    pub fn nanos(self) -> u64 {
        match self {
            Self::Ns => 1,
            Self::Us => 1_000,
            Self::Ms => 1_000_000,
            Self::S => 1_000_000_000,
            Self::Min => 60_000_000_000,
            Self::H => 3_600_000_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// `[a-z_][a-z0-9_]*`, other than `_` alone and reserved words.
    Lower,
    /// `[A-Z][A-Za-z0-9]*`, other than `Self`.
    Upper,
    /// `_`
    Wildcard,
    Keyword(Keyword),
    Int,
    Float,
    Duration(DurationUnit),
    /// Opening `"` of a text literal.
    TextStart,
    /// A run of literal characters; [`Token::value`] holds it unescaped.
    TextPart,
    /// `{` opening an interpolation inside a text literal.
    InterpOpen,
    /// `}` closing an interpolation.
    InterpClose,
    /// Closing `"` of a text literal.
    TextEnd,
    Punct(Punct),
    /// Every LF. The parser decides which ones end a statement.
    Newline,
    /// `// ...` to end of line, without the newline.
    Comment,
    /// `/// ...` to end of line, without the newline.
    DocComment,
    /// Text that produced a diagnostic and no other token.
    Error,
    Eof,
}

impl TokenKind {
    /// Stable name used in `tokens.json` and `agl lex`.
    pub fn name(self) -> &'static str {
        match self {
            TokenKind::Lower => "lower",
            TokenKind::Upper => "upper",
            TokenKind::Wildcard => "wildcard",
            TokenKind::Keyword(_) => "keyword",
            TokenKind::Int => "int",
            TokenKind::Float => "float",
            TokenKind::Duration(_) => "duration",
            TokenKind::TextStart => "text_start",
            TokenKind::TextPart => "text_part",
            TokenKind::InterpOpen => "interp_open",
            TokenKind::InterpClose => "interp_close",
            TokenKind::TextEnd => "text_end",
            TokenKind::Punct(_) => "punct",
            TokenKind::Newline => "newline",
            TokenKind::Comment => "comment",
            TokenKind::DocComment => "doc_comment",
            TokenKind::Error => "error",
            TokenKind::Eof => "eof",
        }
    }

    /// Comments are trivia: kept for the formatter, skipped by the parser.
    pub fn is_trivia(self) -> bool {
        matches!(self, TokenKind::Comment)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    /// Cooked value where it differs from the source text: the unescaped
    /// contents of a `TextPart`, or the digits of an `Int`, `Float` or
    /// `Duration` with `_` removed (hex and binary keep their prefix).
    pub value: Option<String>,
}
