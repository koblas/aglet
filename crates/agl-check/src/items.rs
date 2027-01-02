//! Module item tables (spec section 3): each module's values, types and
//! constructors, with their visibility, and the methods, functions and
//! constants that name one of its types. E0152 for a repeated variant; E0196 for any other repeated item
//! and for an item named after a prelude name.
//!
//! The three namespaces are separate (design note 007), but a type name
//! and a constructor name meet only when the constructor is that type's
//! own: a record or newtype, or a sum type's variant of the same name, as
//! the prelude's `Cancelled` is.

use crate::Unit;
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Fn,
    Const,
    Foreign,
    Type,
    Interface,
    ForeignType,
    Ctor,
}

impl ItemKind {
    pub(crate) fn noun(self) -> &'static str {
        match self {
            ItemKind::Fn => "function",
            ItemKind::Const => "constant",
            ItemKind::Foreign => "foreign function",
            ItemKind::Type => "type",
            ItemKind::Interface => "interface",
            ItemKind::ForeignType => "foreign type",
            ItemKind::Ctor => "constructor",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) unit: usize,
    pub(crate) span: Span,
    pub(crate) kind: ItemKind,
    /// Marked `pub`. For a constructor: its type is `pub` and not `opaque`.
    pub(crate) public: bool,
    /// The declaring node: a `FnDecl` for a function or method.
    pub(crate) node: u32,
    /// Field count, for a constructor.
    pub(crate) fields: usize,
    /// The `TypeDecl` that declares a constructor, the `Owner` of a
    /// method, an associated function or a type's constant, and the item's
    /// own node otherwise.
    pub(crate) owner: u32,
}

/// An `impl I for T` line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImplFor {
    pub(crate) unit: usize,
    pub(crate) node: u32,
}

/// The later of two items of one name on one type.
pub(crate) struct Repeat {
    pub(crate) ty: String,
    pub(crate) name: String,
    pub(crate) item: Item,
    pub(crate) first: Item,
}

#[derive(Default)]
pub(crate) struct ItemTable {
    /// Top-level `fn`, `let` constants and `foreign fn`.
    pub(crate) lower: HashMap<String, Item>,
    /// Types, interfaces and foreign resource types.
    pub(crate) types: HashMap<String, Item>,
    /// Variants, and the names of records and newtypes. A refinement is
    /// built with `.of`, so it is not a constructor.
    pub(crate) ctors: HashMap<String, Item>,
    /// The methods, associated functions and constants of each type of the
    /// module, by type name. Of two of one name the first stands.
    pub(crate) methods: HashMap<String, HashMap<String, Item>>,
    /// The items a second of their name on their type, in source order.
    pub(crate) repeats: Vec<Repeat>,
    /// The items, by name, whose owner is no type this module declares.
    pub(crate) strays: Vec<(String, Item)>,
    /// Each `impl I for T` of the module, in source order.
    pub(crate) impls: Vec<ImplFor>,
    /// Upper-case names that were declared but dropped by E0196. Their uses
    /// resolve, so the E0196 stays the only diagnostic.
    pub(crate) dropped: HashSet<String>,
    /// What each refinement and sum is, by type name: a type used as a
    /// value says how a value of it is made (design 013).
    pub(crate) shapes: HashMap<String, Shape>,
    /// The capability types (spec section 8), by name.
    pub(crate) capabilities: HashSet<String>,
}

impl ItemTable {
    /// Whether `name` in this module is a type, its own or the prelude's,
    /// and no interface.
    pub(crate) fn names_type(&self, name: &str) -> bool {
        self.types.get(name).map_or_else(
            || {
                (std_lib::prelude_type(name).is_some()
                    || std_lib::PRELUDE_REFINEMENTS.contains(&name))
                    && !crate::types::PRELUDE_IFACES.contains(&name)
            },
            |it| it.kind != ItemKind::Interface,
        )
    }
}

/// A type that has no constructor of its own name.
#[derive(Clone, Debug)]
pub(crate) enum Shape {
    /// `opaque` hides its `.of` from other modules (decision VA-8).
    /// `int` says its base is an integer type, so `3` is an example
    /// literal; `generic` that it has type parameters.
    Refinement {
        opaque: bool,
        int: bool,
        generic: bool,
    },
    /// A sum: its first variant, and whether that variant has fields.
    Sum { first: String, fields: bool },
}

/// One table per module, in module order. Reports E0152 and E0196 into
/// `out`. The first declaration of a name wins.
pub(crate) fn build(pkg: &Package, units: &[Unit], out: &mut [Vec<Diagnostic>]) -> Vec<ItemTable> {
    let mut tables: Vec<ItemTable> = pkg.modules.iter().map(|_| ItemTable::default()).collect();
    for (m, module) in pkg.modules.iter().enumerate() {
        let Some(table) = tables.get_mut(m) else {
            continue;
        };
        let mut b = Builder {
            table,
            units,
            out: &mut *out,
            module: &module.path,
        };
        for &i in &module.files {
            let Some(ast) = units.get(i).and_then(Unit::ast) else {
                continue;
            };
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for n in ast.nodes(root) {
                b.item(&ast, i, n);
            }
        }
        // A type may be declared after its methods, in another file.
        for &i in &module.files {
            let Some(ast) = units.get(i).and_then(Unit::ast) else {
                continue;
            };
            for n in ast.tree().root().into_iter().flat_map(|r| ast.nodes(r)) {
                b.member(&ast, i, n);
            }
        }
    }
    tables
}

struct Builder<'t, 'u, 'o> {
    table: &'t mut ItemTable,
    units: &'u [Unit],
    out: &'o mut [Vec<Diagnostic>],
    module: &'u str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Space {
    Lower,
    Types,
    Ctors,
}

/// An item before its name's span is known.
fn item(unit: usize, kind: ItemKind, public: bool, node: u32, owner: u32, fields: usize) -> Item {
    Item {
        unit,
        span: Span::default(),
        kind,
        public,
        node,
        fields,
        owner,
    }
}

impl Builder<'_, '_, '_> {
    fn item(&mut self, ast: &Ast<'_>, unit: usize, n: u32) {
        let public = ast.has_keyword(n, Keyword::Pub);
        let plain = |kind| item(unit, kind, public, n, n, 0);
        match ast.kind(n) {
            // A type's own: `member` adds it once every type is known.
            Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl) if ast.owner(n).is_some() => {}
            Some(SyntaxKind::FnDecl) => self.lower(ast, n, plain(ItemKind::Fn)),
            Some(SyntaxKind::ConstDecl) => self.lower(ast, n, plain(ItemKind::Const)),
            Some(SyntaxKind::ForeignDecl) => {
                if ast.has_keyword(n, Keyword::Fn) {
                    self.lower(ast, n, plain(ItemKind::Foreign));
                } else if let Some(t) = ast.upper(n) {
                    self.add(ast, t, Space::Types, plain(ItemKind::ForeignType));
                }
            }
            Some(SyntaxKind::InterfaceDecl) => {
                if let Some(t) = ast.upper(n) {
                    self.add(ast, t, Space::Types, plain(ItemKind::Interface));
                }
            }
            Some(SyntaxKind::TypeDecl) => self.type_decl(ast, unit, n, public),
            Some(SyntaxKind::ImplDecl) => self.table.impls.push(ImplFor { unit, node: n }),
            _ => {}
        }
    }

    /// Records item `n` of `unit` when it names its type: with the type's
    /// others, or as a stray when this module declares no such type.
    fn member(&mut self, ast: &Ast<'_>, unit: usize, n: u32) {
        let kind = match ast.kind(n) {
            Some(SyntaxKind::FnDecl) => ItemKind::Fn,
            Some(SyntaxKind::ConstDecl) => ItemKind::Const,
            _ => return,
        };
        let (Some(owner), Some(t)) = (ast.owner(n), ast.lower(n)) else {
            return;
        };
        let Some(ty) = ast.upper(owner).map(|t| ast.text(t)) else {
            return;
        };
        let name = ast.text(t).to_string();
        let mut it = item(unit, kind, ast.has_keyword(n, Keyword::Pub), n, owner, 0);
        it.span = ast.token_span(t);
        let own = ast.qualifier(owner).is_none()
            && (self.table.types.get(ty)).is_some_and(|d| d.kind != ItemKind::Interface);
        if !own {
            self.table.strays.push((name, it));
            return;
        }
        let members = self.table.methods.entry(ty.to_string()).or_default();
        if let Some(first) = members.get(&name).copied() {
            self.table.repeats.push(Repeat {
                ty: ty.to_string(),
                name,
                item: it,
                first,
            });
            return;
        }
        members.insert(name, it);
    }

    fn lower(&mut self, ast: &Ast<'_>, n: u32, it: Item) {
        if let Some(t) = ast.lower(n) {
            self.add(ast, t, Space::Lower, it);
        }
    }

    fn type_decl(&mut self, ast: &Ast<'_>, unit: usize, n: u32, public: bool) {
        let Some(t) = ast.upper(n) else { return };
        let opaque = ast.has_keyword(n, Keyword::Opaque);
        let exported = public && !opaque;
        let added = self.add(
            ast,
            t,
            Space::Types,
            item(unit, ItemKind::Type, public, n, n, 0),
        );
        if added && ast.capability_type(n) {
            self.table.capabilities.insert(ast.text(t).to_string());
        }
        // Every constructor's owner is this declaration (decision N-21).
        // A dropped type keeps its variants, so their uses do not cascade;
        // its record or newtype constructor goes with its name.
        let ctor = |node, fields| item(unit, ItemKind::Ctor, exported, node, n, fields);
        for def in ast.nodes(n) {
            match ast.kind(def) {
                Some(SyntaxKind::RecordDef) if added => {
                    self.add(ast, t, Space::Ctors, ctor(n, count_fields(ast, def)));
                }
                Some(SyntaxKind::NewtypeDef) if added => {
                    self.add(ast, t, Space::Ctors, ctor(n, 1));
                }
                Some(SyntaxKind::RefineDef) if added => {
                    let base = ast
                        .nodes(def)
                        .find(|&c| ast.kind(c) == Some(SyntaxKind::PathType))
                        .filter(|&c| ast.qualifier(c).is_none())
                        .and_then(|c| ast.upper(c))
                        .map(|u| ast.text(u));
                    let int = base.is_some_and(|b| {
                        matches!(
                            b,
                            "Int"
                                | "Int8"
                                | "Int16"
                                | "Int32"
                                | "UInt8"
                                | "UInt16"
                                | "UInt32"
                                | "UInt64"
                                | "Natural"
                                | "Positive"
                                | "Byte"
                        )
                    });
                    let generic = ast.node_of(n, SyntaxKind::TypeParams).is_some();
                    let shape = Shape::Refinement {
                        opaque,
                        int,
                        generic,
                    };
                    self.table.shapes.insert(ast.text(t).to_string(), shape);
                }
                Some(SyntaxKind::SumDef) => {
                    let first = ast
                        .nodes(def)
                        .find(|&v| ast.kind(v) == Some(SyntaxKind::Variant));
                    if let Some(v) = first.filter(|_| added)
                        && let Some(vt) = ast.upper(v)
                    {
                        let shape = Shape::Sum {
                            first: ast.text(vt).to_string(),
                            fields: count_fields(ast, v) > 0,
                        };
                        self.table.shapes.insert(ast.text(t).to_string(), shape);
                    }
                    for v in ast.nodes(def) {
                        if ast.kind(v) != Some(SyntaxKind::Variant) {
                            continue;
                        }
                        if let Some(vt) = ast.upper(v) {
                            self.add(ast, vt, Space::Ctors, ctor(v, count_fields(ast, v)));
                        }
                        self.tag_field(ast, unit, v);
                    }
                }
                _ => {}
            }
        }
    }

    /// E0252 for a field named `tag` in sum variant `v`: a sum's JSON
    /// object keeps the variant's name there (DOC-SPEC 13, `std.json`).
    fn tag_field(&mut self, ast: &Ast<'_>, unit: usize, v: u32) {
        let variant = ast.upper(v).map_or("this variant", |t| ast.text(t));
        for f in ast.nodes(v) {
            if ast.kind(f) != Some(SyntaxKind::Field) {
                continue;
            }
            let Some(label) = ast.lower(f).filter(|&t| ast.text(t) == "tag") else {
                continue;
            };
            let d = Diagnostic::error(
                "type-tag-field-forbidden",
                ast.token_span(label),
                format!(
                    "variant `{variant}` has a field named `tag`, which would collide with the tag that names the variant in JSON: rename the field"
                ),
            );
            self.push(unit, d);
        }
    }

    /// Adds `it`, named by token `t`, or reports E0152 or E0196 and records
    /// an upper-case name as dropped. Returns whether it was added.
    fn add(&mut self, ast: &Ast<'_>, t: u32, space: Space, it: Item) -> bool {
        let added = self.try_add(ast, t, space, it);
        if !added && space != Space::Lower {
            self.table.dropped.insert(ast.text(t).to_string());
        }
        added
    }

    fn try_add(&mut self, ast: &Ast<'_>, t: u32, space: Space, mut it: Item) -> bool {
        let name = ast.text(t);
        let span = ast.token_span(t);
        it.span = span;
        let unit = it.unit;
        if space != Space::Lower && std_lib::in_prelude(name) {
            // A record named after the prelude stops at its type name, so
            // this is reported once per name.
            self.push(
                unit,
                Diagnostic::error(
                    "name-prelude-redefinition-forbidden",
                    span,
                    format!(
                        "`{name}` is a prelude name, which cannot be redefined; choose another \
                         name"
                    ),
                ),
            );
            return false;
        }
        let map = match space {
            Space::Lower => &self.table.lower,
            Space::Types => &self.table.types,
            Space::Ctors => &self.table.ctors,
        };
        if let Some(first) = map.get(name).copied() {
            let is_variant = |u: usize, node: u32| {
                self.units
                    .get(u)
                    .and_then(Unit::ast)
                    .and_then(|a| a.kind(node))
                    == Some(SyntaxKind::Variant)
            };
            let both_variants = space == Space::Ctors
                && is_variant(unit, it.node)
                && is_variant(first.unit, first.node);
            let d = self.duplicate(name, unit, span, first, both_variants, it.kind);
            self.push(unit, d);
            return false;
        }
        // A type and a constructor share a name only when the constructor
        // is the type's own (decision N-21).
        let other_space = match space {
            Space::Types => self.table.ctors.get(name),
            Space::Ctors => self.table.types.get(name),
            Space::Lower => None,
        };
        if let Some(first) = other_space.copied()
            && (first.unit, first.owner) != (unit, it.owner)
        {
            let d = self.duplicate(name, unit, span, first, false, it.kind);
            self.push(unit, d);
            return false;
        }
        let map = match space {
            Space::Lower => &mut self.table.lower,
            Space::Types => &mut self.table.types,
            Space::Ctors => &mut self.table.ctors,
        };
        map.insert(name.to_string(), it);
        true
    }

    fn duplicate(
        &self,
        name: &str,
        unit: usize,
        span: Span,
        first: Item,
        both_variants: bool,
        kind: ItemKind,
    ) -> Diagnostic {
        let module = self.module;
        let place = match (first.unit == unit, self.units.get(first.unit)) {
            (false, Some(u)) => format!(" (first declared in {})", u.file.name()),
            _ => String::new(),
        };
        let mut d = if both_variants {
            Diagnostic::error(
                "name-variant-duplicate",
                span,
                format!(
                    "variant `{name}` is already declared in module `{module}`{place}; variant \
                     names are unique within a module"
                ),
            )
        } else {
            let what = if kind == first.kind {
                String::new()
            } else {
                format!(" as a {}", first.kind.noun())
            };
            Diagnostic::error(
                "name-item-duplicate",
                span,
                format!(
                    "`{name}` is already declared in module `{module}`{what}{place}; rename one \
                     of them"
                ),
            )
        };
        if first.unit == unit {
            d.related.push(Related {
                span: first.span,
                message: format!("`{name}` is first declared here"),
            });
        }
        d
    }

    fn push(&mut self, unit: usize, d: Diagnostic) {
        if let Some(o) = self.out.get_mut(unit) {
            o.push(d);
        }
    }
}

fn count_fields(ast: &Ast<'_>, n: u32) -> usize {
    ast.nodes(n)
        .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
        .count()
}
