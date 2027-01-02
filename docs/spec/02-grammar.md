# 2. Grammar

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

The grammar is LL with bounded lookahead and has no context-sensitive lexing. `{ x }` repeats, `[ x ]` is optional, and `NL` is a significant newline as defined in section 1.

```text
File          = ModuleDecl NL { ImportDecl NL } { Item NL } .
ModuleDecl    = "module" ModPath .
ImportDecl    = "import" ModPath [ "as" lower ] .
ModPath       = lower { "." lower } .

Item          = { DocLine } ( TypeDecl | InterfaceDecl | ImplDecl | FnDecl
                | ConstDecl | ForeignDecl | CapabilityDecl )
              | BenchDecl .

TypeDecl      = { Attribute NL } [ "pub" [ "opaque" ] ] [ "resource" ] "type" Upper [ TypeParams ] [ Requires ] "=" TypeDef [ Invariant ] .
CapabilityDecl = { Attribute NL } [ "pub" ] "capability" "type" Upper "=" RecordDef .
Invariant     = "ensures" Expr .
Requires      = "requires" lower { "|" lower } .
TypeDef       = RecordDef | SumDef | "new" Type | Type Refine .
RecordDef     = "{" Fields "}" .
SumDef        = [ "|" ] Variant "|" Variant { "|" Variant }
              | "|" Variant .
Variant       = Upper [ "(" Fields ")" ] .
Fields        = Field { "," Field } [ "," ] .
Field         = lower ":" Type .
Refine        = "in" Range | "len" Range | "matching" StringLit .
Range         = [ Expr ] ( "..<" | "..=" ) Expr | [ Expr ] ".." .
TypeParams    = "<" TypeParam { "," TypeParam } ">" .
TypeParam     = Upper [ ":" Bound { "+" Bound } ] .

Bound         = TypePath [ TypeArgs ] .

Type          = FnType | UnionType .
UnionType     = AtomType { "|" AtomType } .
AtomType      = TypePath [ TypeArgs ] | "(" [ Type { "," Type } ] ")" .
TypePath      = [ lower "." ] Upper | "Self" .
TypeArgs      = "<" Type { "," Type } ">" .
FnType        = "fn" "(" [ [ Mode ] Type { "," [ Mode ] Type } ] ")" "->" Type .

InterfaceDecl = [ "pub" ] "interface" Upper [ TypeParams ]
                "{" { ( FnSig | LawDecl ) NL } "}" .
FnSig         = "fn" lower "(" [ Params ] ")" [ "->" Type ] .
LawDecl       = "law" lower "(" Params ")" Block .
ImplDecl      = "impl" [ TypeParams ] TypePath [ TypeArgs ] "for" Type
                .

FnDecl        = { Attribute NL } [ "pub" ] "fn" [ Owner "." ] lower [ TypeParams ] "(" [ Params ] ")" [ "->" Type ]
                { Clause } Block .
Owner         = Upper [ TypeParams ] .
Params        = Positional [ ";" Labeled ] | ";" Labeled .
Positional    = Param { "," Param } .
Labeled       = Param { "," Param } [ "," ] .
Param         = [ Mode ] "self" | lower ":" [ Mode ] Type .
Mode          = "mut" | "take" .
Clause        = "requires" Expr | "ensures" Expr .
Attribute     = "@" lower [ "(" AttrArg { "," AttrArg } [ "," ] ")" ] .
AttrArg       = [ lower ":" ] Expr .
ConstDecl     = [ "pub" ] "let" [ Upper "." ] lower ":" Type "=" Expr .
ForeignDecl   = { Attribute NL } [ "pub" ] "foreign" "fn" lower "(" [ Params ] ")" [ "->" Type ] "=" StringLit
              | [ "pub" ] "foreign" "resource" "type" Upper "=" StringLit .

BenchDecl     = { Attribute NL } "bench" StringLit Block .

Block         = "{" { Stmt NL } [ Expr ] "}" .
Stmt          = "let" Pattern [ ":" Type ] "=" Expr
              | "var" lower [ ":" Type ] "=" Expr
              | Place "=" Expr
              | [ Label ] "for" Pattern "in" Expr [ ( "..<" | "..=" ) Expr ] Block
              | [ Label ] "for" Block
              | [ Label ] "while" Expr Block
              | [ Label ] "while" "let" Pattern "=" Expr Block
              | "guard" "let" Pattern "=" Expr "else" [ lower | "_" ] Block
              | "return" [ Expr ] | "break" [ lower ] | "continue" [ lower ]
              | "assert" Expr "," ( StringLit | FStringLit )
              | "defer" Expr
              | Expr .
Place         = ( lower | "self" ) { "." lower } .
Label         = lower ":" .

Expr          = Or .
Or            = And { "||" And } .
And           = Cmp { "&&" Cmp } .
Cmp           = Add [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) Add ] .
Add           = Mul { ( "+" | "-" ) Mul } .
Mul           = Unary { ( "*" | "/" | "%" ) Unary } .
Unary         = [ "-" | "!" ] Postfix .
Postfix       = Primary { "." ( lower | Upper ) | [ TypeArgs ] Args | "?" } .
Args          = "(" [ Arg { "," Arg } [ "," ".." Expr ] [ "," ] ] ")" .
Arg           = [ lower ":" ] [ Mode ] Expr .
Primary       = IntLit | FloatLit | CharLit | StringLit | FStringLit | "true" | "false"
              | lower | Upper | "self" | "todo"
              | "(" ")" | "(" Expr ")"
              | "(" Expr "," Expr { "," Expr } [ "," ] ")"
              | "[" [ Expr { "," Expr } [ "," ] ] "]"
              | If | Match | Select | Lambda .
If            = "if" Expr Block [ "else" ( If | Block ) ] .
Match         = "match" Expr "{" { Pattern "=>" ( Expr | Block | Jump ) "," } "}" .
Select        = "select" "{" { SelArm "," } "}" .
SelArm        = ( lower | "_" ) "=" Postfix [ "if" Expr ] "=>" ( Expr | Block | Jump )
              | "else" "=>" ( Expr | Block | Jump ) .
Lambda        = "fn" "(" [ LamParam { "," LamParam } ] ")" [ "->" Type ] Block .
LamParam      = [ Mode ] lower [ ":" Type ]
              | "(" Pattern "," Pattern { "," Pattern } ")" .
Jump          = "return" [ Expr ] | "break" [ lower ] | "continue" [ lower ] .

Pattern       = "_" | lower | Literal
              | [ "-" ] IntLit ( "..<" | "..=" ) [ "-" ] IntLit
              | CharLit ( "..<" | "..=" ) CharLit
              | PatPath [ "(" SubPats ")" ]
              | "(" ")"
              | "(" Pattern "," Pattern { "," Pattern } [ "," ] ")"
              | lower "is" Type .
PatPath       = [ lower "." ] Upper .
SubPats       = Pattern
              | FieldPat { "," FieldPat } [ "," ".." ] [ "," ] .
FieldPat      = lower [ ":" Pattern ] .
Literal       = [ "-" ] IntLit | CharLit | StringLit | "true" | "false" .
```

Every comma-separated list in this grammar also accepts one trailing comma, before its closing bracket or before `;`. The formatter writes one on every list it breaks (section 14). A parenthesised form with one element and a trailing comma, such as `(x,)`, `(Int,)` or the pattern `(a,)`, is error syntax-tuple-element-missing, because a tuple has two or more elements. `Self` names a type, never a value.

Three points the grammar alone does not settle:

- **Type arguments in expressions.** After a path, `<` begins type arguments only when the tokens up to the matching `>` parse as types and the next token is `(`. Otherwise it is a comparison.
- **Constructor patterns.** `SubPats` is one positional pattern when the constructor declares one field, and field patterns when it declares two or more. A bare `field` binds a variable of that name. A field pattern that binds the field's own name is written bare, as `total`: the formatter rewrites `total: total` to it.
- **Restricted words.** `result` and `old(expr)` are expressions only inside `ensures`.
