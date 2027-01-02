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
        Module = "module", Import = "import", As = "as", Pub = "pub", Opaque = "opaque",
        Resource = "resource", Type = "type", New = "new", Interface = "interface",
        Impl = "impl", For = "for", Fn = "fn", Let = "let", Var = "var", Mut = "mut",
        Take = "take", If = "if", Else = "else", Match = "match", Is = "is", In = "in",
        While = "while", Return = "return", Break = "break", Continue = "continue",
        Assert = "assert", Todo = "todo", Bench = "bench",
        Requires = "requires", Ensures = "ensures", Law = "law",
        Foreign = "foreign", Guard = "guard", Select = "select",
        Defer = "defer", True = "true", False = "false", SelfValue = "self", SelfType = "Self",
    }
}

/// The contextual words: each has a meaning in one position (`result` and
/// `old` inside an `ensures` clause, `len` and `matching` after the base type
/// of a refinement, `capability` before `type`) and lexes as an ordinary name
/// everywhere.
pub const CONTEXTUAL: [&str; 5] = ["result", "old", "len", "matching", "capability"];

word_enum! {
    Punct {
        Plus = "+", Minus = "-", Star = "*", Slash = "/", Percent = "%",
        EqEq = "==", NotEq = "!=", Lt = "<", Le = "<=", Gt = ">", Ge = ">=",
        AndAnd = "&&", OrOr = "||", Bang = "!", Question = "?", Eq = "=",
        DotDot = "..", DotDotLt = "..<", DotDotEq = "..=", Arrow = "->", FatArrow = "=>", Pipe = "|",
        Dot = ".", Comma = ",", Colon = ":", Semi = ";",
        LParen = "(", RParen = ")", LBracket = "[", RBracket = "]",
        LBrace = "{", RBrace = "}", At = "@",
    }
}

impl Punct {
    /// Whether this is a range operator: `..`, `..<` or `..=`.
    pub fn is_range_op(self) -> bool {
        matches!(self, Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq)
    }

    /// Whether this range operator includes its end: only `..=`. A bare
    /// `..` reads as `..<` (D-47).
    pub fn range_is_inclusive(self) -> bool {
        self == Punct::DotDotEq
    }
}

/// Which of the four string literal forms (spec section 1) a literal is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrForm {
    /// `"…"`: a constant.
    Plain,
    /// `f"…"`: embeds values.
    F,
    /// `"""` … `"""`: a constant over several lines.
    Block,
    /// `f"""` … `"""`.
    FBlock,
}

impl StrForm {
    pub fn embeds(self) -> bool {
        matches!(self, StrForm::F | StrForm::FBlock)
    }

    pub fn is_block(self) -> bool {
        matches!(self, StrForm::Block | StrForm::FBlock)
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
    /// `'a'`: a character literal, quotes included; [`Token::value`] holds
    /// its character.
    Char,
    /// The opener of a string literal, with its prefix: `"`, `f"`, `"""`
    /// or `f"""`.
    StrStart(StrForm),
    /// A run of literal characters; [`Token::value`] holds it unescaped
    /// and, in a block, stripped of indentation. In a block its span covers
    /// the raw line breaks and indentation too.
    StrPart,
    /// `{` opening a placeholder inside an `f` literal.
    InterpOpen,
    /// `}` closing a placeholder.
    InterpClose,
    /// The closing `"` or `"""` of a string literal.
    StrEnd,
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
            TokenKind::Char => "char",
            TokenKind::StrStart(StrForm::Plain) => "string_start",
            TokenKind::StrStart(StrForm::F) => "fstring_start",
            TokenKind::StrStart(StrForm::Block) => "block_start",
            TokenKind::StrStart(StrForm::FBlock) => "fblock_start",
            TokenKind::StrPart => "string_part",
            TokenKind::InterpOpen => "interp_open",
            TokenKind::InterpClose => "interp_close",
            TokenKind::StrEnd => "string_end",
            TokenKind::Punct(_) => "punct",
            TokenKind::Newline => "newline",
            TokenKind::Comment => "comment",
            TokenKind::DocComment => "doc_comment",
            TokenKind::Error => "error",
            TokenKind::Eof => "eof",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    /// Cooked value where it differs from the source text: the unescaped
    /// contents of a `StrPart` or `Char`, or the digits of an `Int` or `Float` with
    /// `_` removed (hex and binary keep their prefix).
    pub value: Option<String>,
}
