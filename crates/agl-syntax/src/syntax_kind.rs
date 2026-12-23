//! Node kinds of the concrete syntax tree (spec section 2).
//!
//! Tokens keep their `TokenKind`; this table names only nodes. Each kind's
//! doc line names the production it stands for.

macro_rules! syntax_kinds {
    ($( $(#[$m:meta])* $name:ident, )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u16)]
        pub enum SyntaxKind { $( $(#[$m])* $name, )* }

        impl SyntaxKind {
            /// The name used in `tree.json`.
            pub fn name(self) -> &'static str {
                match self { $( SyntaxKind::$name => stringify!($name), )* }
            }
        }
    };
}

syntax_kinds! {
    /// `File`: the root of `parse_file`.
    File,
    /// The root of `parse_items`: `{ Item NL }`.
    ItemList,
    /// The root of `parse_stmts`: `{ Stmt NL }`.
    StmtList,
    /// Tokens the parser could not place.
    Error,

    /// `ModuleDecl = "module" ModPath`.
    ModuleDecl,
    /// `ImportDecl = "import" ModPath [ "as" lower ]`.
    ImportDecl,
    /// `ModPath = lower { "." lower }`.
    ModPath,
    /// `TypeDecl`.
    TypeDecl,
    /// `Requires = "requires" lower { "|" lower }`.
    Requires,
    /// `TypeParams = "<" TypeParam { "," TypeParam } ">"`.
    TypeParams,
    /// `TypeParam = Upper [ ":" Bound { "+" Bound } ]`.
    TypeParam,
    /// `Bound = [ lower "." ] Upper [ TypeArgs ]`: an interface with its
    /// type arguments (decision N-30, spec section 2).
    Bound,
    /// `RecordDef = "{" Fields "}"`.
    RecordDef,
    /// `Field = lower ":" Type`.
    Field,
    /// `SumDef`.
    SumDef,
    /// `Variant = Upper [ "(" Fields ")" ]`.
    Variant,
    /// `"new" Type` in `TypeDef`.
    NewtypeDef,
    /// `Type Refine` in `TypeDef`.
    RefineDef,
    /// `Range = [ Expr ] ( "..<" | "..=" ) Expr | Expr ".."`, in a refinement.
    Range,
    /// `InterfaceDecl`.
    InterfaceDecl,
    /// `FnSig = "fn" lower "(" [ Params ] ")" [ "->" Type ]`.
    FnSig,
    /// `LawDecl = "law" lower "(" Params ")" Block`.
    LawDecl,
    /// `AssocSig = Owner "." lower [ TypeParams ] "(" [ Params ] ")"
    /// [ "->" Type ]`: an associated function's line in an interface file
    /// (`Int.parse(text: String) -> Option<Int>`, DOC-SPEC 13 notation).
    AssocSig,
    /// `ImplDecl = "impl" [ TypeParams ] TypePath [ TypeArgs ] "for" Type`.
    /// An old `impl` block also holds its members (`FnDecl`, `ConstDecl`).
    ImplDecl,
    /// `Owner = Upper [ TypeParams ]`: the type a function or constant
    /// belongs to, as in `fn Pair<T: Show>.show(self)`. The `.` and the
    /// name after it are the declaration's. A qualified one, `other.Order`,
    /// is parsed only to report it.
    Owner,
    /// `FnDecl`, with an `Owner` before its name when it is a type's.
    FnDecl,
    /// `"(" [ Params ] ")"`.
    ParamList,
    /// `Param = [ Mode ] "self" | lower ":" [ Mode ] Type`.
    Param,
    /// `Clause = "requires" Expr | "ensures" Expr`, or a stale `noalloc` or
    /// `deprecated [ use FnPath ]` clause, parsed only to report it.
    Clause,
    /// The dotted names after a stale `deprecated use`, kept for their text.
    FnPath,
    /// `Attribute = "@" lower [ "(" AttrArg { "," AttrArg } [ "," ] ")" ]`.
    Attribute,
    /// `AttrArg = [ lower ":" ] Expr`.
    AttrArg,
    /// `ConstDecl = [ "pub" ] "let" [ Owner "." ] lower ":" Type "=" Expr`.
    ConstDecl,
    /// `ForeignDecl`.
    ForeignDecl,
    /// `BenchDecl`.
    BenchDecl,
    /// `( "time" | "allocs" | "bytes" | "copied" ) ":" Expr` in a stale
    /// `bench "n" budget(...)`, parsed only to report it.
    Budget,

    /// `TypePath [ TypeArgs ]`, with `TypePath = [ lower "." ] ( Upper | "Self" )`.
    PathType,
    /// `TypeArgs = "<" Type { "," Type } ">"`.
    TypeArgs,
    /// `"(" ")"` as a type.
    UnitType,
    /// `"(" Type ")"`.
    ParenType,
    /// `"(" Type "," Type { "," Type } ")"`.
    TupleType,
    /// `UnionType = AtomType "|" AtomType { "|" AtomType }`.
    UnionType,
    /// `FnType = "fn" "(" [ [ Mode ] Type { "," [ Mode ] Type } ] ")" "->" Type`.
    FnType,

    /// `Block = "{" { Stmt NL } [ Expr ] "}"`.
    Block,
    /// `"let" Pattern [ ":" Type ] "=" Expr`.
    LetStmt,
    /// `"var" lower [ ":" Type ] "=" Expr`.
    VarStmt,
    /// `Place "=" Expr`.
    AssignStmt,
    /// `[ Label ] "for" Pattern "in" Expr [ ( "..<" | "..=" ) Expr ] Block`.
    /// A label is its `lower` and `:` tokens, first in the loop's node.
    ForStmt,
    /// `[ Label ] "for" Block`: the loop with no condition.
    LoopStmt,
    /// `[ Label ] "while" Expr Block`.
    WhileStmt,
    /// `[ Label ] "while" "let" Pattern "=" Expr Block`.
    WhileLetStmt,
    /// `"guard" "let" Pattern "=" Expr "else" [ lower | "_" ] Block`.
    GuardStmt,
    /// `"else" [ lower | "_" ]` of a `guard`: the error's name, if any.
    GuardElse,
    /// `"return" [ Expr ]`, as a statement or a match-arm jump.
    ReturnStmt,
    /// `"break" [ lower ]`.
    BreakStmt,
    /// `"continue" [ lower ]`.
    ContinueStmt,
    /// `"assert" Expr "," StringLit`.
    AssertStmt,
    /// `Expr` as a statement, the final expression of a block included.
    ExprStmt,
    /// `"defer" Expr`.
    DeferStmt,

    /// `IntLit | FloatLit | DurationLit | "true" | "false"`.
    Literal,
    /// A text literal, with its interpolations.
    StringLit,
    /// `{ Expr }` inside a text literal.
    Interp,
    /// `lower | Upper | "self"`.
    NameExpr,
    /// `"todo"`.
    TodoExpr,
    /// `"(" ")"`.
    UnitExpr,
    /// `"(" Expr ")"`.
    ParenExpr,
    /// `"(" Expr "," Expr { "," Expr } [ "," ] ")"`.
    TupleExpr,
    /// `"[" [ Expr { "," Expr } [ "," ] ] "]"`.
    ListExpr,
    /// `If = "if" Expr Block [ "else" ( If | Block ) ]`.
    IfExpr,
    /// `Match = "match" Expr "{" { MatchArm } "}"`.
    MatchExpr,
    /// `Pattern "=>" ( Expr | Block | Jump ) ","`.
    MatchArm,
    /// `Select = "select" "{" { SelArm "," } "}"`.
    SelectExpr,
    /// `( lower | "_" ) "=" Postfix [ SelectGuard ] "=>" ( Expr | Block | Jump ) ","`.
    SelectArm,
    /// `"if" Expr`, the guard of a select arm.
    SelectGuard,
    /// `"else" "=>" ( Expr | Block | Jump ) ","`.
    SelectElse,
    /// `Lambda = "fn" "(" [ LamParam { "," LamParam } ] ")" [ "->" Type ] Block`.
    Lambda,
    /// `"(" [ LamParam { "," LamParam } ] ")"`.
    LamParamList,
    /// `LamParam = [ Mode ] lower [ ":" Type ] | TuplePat`.
    LamParam,
    /// `Expr op Expr` for the binary operators of `Or` to `Mul`.
    BinExpr,
    /// `Unary = ( "-" | "!" ) Postfix`.
    PrefixExpr,
    /// `Postfix "." ( lower | Upper )`.
    FieldExpr,
    /// `Postfix [ TypeArgs ] Args`.
    CallExpr,
    /// `Args = "(" [ Arg { "," Arg } [ "," ".." Expr ] [ "," ] ] ")"`.
    ArgList,
    /// `Arg = [ lower ":" ] [ Mode ] Expr`.
    Arg,
    /// `".." Expr` in `Args`: the base of a record update.
    ArgRest,
    /// `Postfix "?"`.
    TryExpr,
    /// A lexer error token filling an operand (alone) or a postfix slot
    /// (after its operand), as in `'a'` or `x++`.
    ErrorExpr,

    /// `"_"`.
    WildcardPat,
    /// `lower`.
    BindPat,
    /// `Literal = [ "-" ] IntLit | StringLit | "true" | "false"` (gap 9).
    LiteralPat,
    /// `[ "-" ] IntLit ( "..<" | "..=" ) [ "-" ] IntLit`.
    RangePat,
    /// `PatPath [ "(" SubPats ")" ]`, with `PatPath = [ lower "." ] Upper`.
    CtorPat,
    /// `"(" SubPats ")"`: a list of `FieldPat`, `Pattern` and `..`.
    SubPatList,
    /// `FieldPat = lower ":" Pattern`. A bare `lower` is a `BindPat`.
    FieldPat,
    /// `..` in a constructor pattern.
    RestPat,
    /// `"(" Pattern "," Pattern { "," Pattern } [ "," ] ")"`.
    TuplePat,
    /// `lower "is" Type`.
    IsPat,
    /// `"(" ")"`: the unit value.
    UnitPat,
}

impl SyntaxKind {
    /// Whether this kind is one of the `Type` productions.
    pub fn is_type(self) -> bool {
        matches!(
            self,
            SyntaxKind::PathType
                | SyntaxKind::UnitType
                | SyntaxKind::ParenType
                | SyntaxKind::TupleType
                | SyntaxKind::UnionType
                | SyntaxKind::FnType
        )
    }
}
