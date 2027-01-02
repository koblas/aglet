//! The safeguards of a package: what `agl query contracts` lists and
//! `agl oracle-diff` compares (DOC-SPEC 3, "Loosened safeguards", and 12,
//! "How a contract is backed"; design 1092). [`Summary`] is plain data, so
//! the summaries of two revisions outlive their checks.

mod access;
mod canon;
mod clauses;
mod diff;
mod refine;
mod tests;

pub use crate::std_lib::Grant;
pub use access::{Access, Held, Named, Narrowing};
pub use canon::Canon;
pub use diff::{Change, Pair, ROWS, Side, diff};
pub use refine::{Bound, Shape};

use crate::build::Build;
use crate::modules::{FileKind, Package};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Env, Facts, Mode, Sig, Ty};
use crate::{Report, Unit};
use agl_syntax::{Keyword, Span, SyntaxKind, WalkEvent};
use canon::{DeclId, Reader, Uses, canon};
use refine::shape;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// A place in a file of the package, line and column from 1.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub path: String,
    pub line: u32,
    pub col: u32,
}

/// What a package promises and checks, in file order.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub funcs: Vec<Func>,
    pub types: Vec<Type>,
    pub tests: Vec<Test>,
    pub impls: Vec<Impl>,
    /// Each `foreign fn`, in test files too. It is one of `funcs` or
    /// `others` as well.
    pub foreign: Vec<Foreign>,
    /// Every other item of the package, in test files too: what a name
    /// became when it is another one.
    pub others: Vec<Other>,
}

/// A function or method of a shipped file, foreign ones included.
#[derive(Clone, Debug)]
pub struct Func {
    /// Its qualified name, `app.quotes.total` or `app.Cart.add`.
    pub key: String,
    /// The whole item, with its own names blank.
    pub canon: Canon,
    /// Where its name is.
    pub at: Place,
    pub clauses: Vec<Clause>,
    /// Its parameters, the receiver first as `self`.
    pub params: Vec<Part>,
    pub result: Part,
    /// Those of its parameters that are capabilities.
    pub access: Vec<Access>,
    /// The calls in it that make a capability narrower, in order.
    pub narrowing: Vec<Narrowing>,
}

/// A `foreign fn`, as the trust row compares it.
#[derive(Clone, Debug)]
pub struct Foreign {
    pub key: String,
    pub canon: Canon,
    pub at: Place,
    /// The whole declaration, its attributes included.
    pub text: String,
    /// Whether it has `@trusted_pure`.
    pub trusted: bool,
}

/// A type declared in a shipped file.
#[derive(Clone, Debug)]
pub struct Type {
    pub key: String,
    pub canon: Canon,
    pub at: Place,
    /// Its definition, when it is a refinement.
    pub def: Option<Phrase>,
    /// A record's `ensures` clause.
    pub ensures: Vec<Clause>,
    /// What a refinement accepts; `None` for any other type.
    pub shape: Option<Shape>,
    /// Its fields, a variant's named `On.level`.
    pub parts: Vec<Part>,
    /// What each part of a capability type allows; `None` for any other
    /// type.
    pub held: Option<Vec<Held>>,
}

/// A constant, an interface or a type that is no [`Type`].
#[derive(Clone, Debug)]
pub struct Other {
    pub key: String,
    pub canon: Canon,
}

/// An `impl` of the package: the type and the interface, and the law tests
/// that `agl test` runs for it.
#[derive(Clone, Debug)]
pub struct Impl {
    pub ty: Shape,
    pub iface: Shape,
    /// Where it names the interface.
    pub at: Place,
    /// The law and the name of each test.
    pub tests: Vec<(String, String)>,
}

/// A parameter, a result or a field: its name and type as written, and
/// what the type accepts.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub text: String,
    pub at: Place,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClauseKind {
    Requires,
    Ensures,
}

/// A piece of a declaration or a test, as written and as it compares.
#[derive(Clone, Debug, Default)]
pub struct Phrase {
    pub text: String,
    pub canon: Canon,
    /// The package constants it reads, through other constants too, by
    /// qualified name: it is another one when one of them changes.
    pub consts: BTreeMap<Rc<str>, Rc<Const>>,
}

/// One clause of a function or a record.
#[derive(Clone, Debug)]
pub struct Clause {
    pub kind: ClauseKind,
    /// `requires i < n`.
    pub said: Phrase,
    pub at: Place,
    /// How a function's `ensures` is backed. `None` for any other clause,
    /// and for one not proved until the program says ([`Status`]).
    pub status: Option<Status>,
    pub calls: Calls,
}

/// A constant: its name in its module, and its initializer.
#[derive(Clone, Debug)]
pub struct Const {
    pub name: String,
    pub text: String,
    pub canon: Canon,
}

/// How an `ensures` clause is backed (DOC-SPEC 12), weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Unchecked,
    Sampled,
    EveryInput,
    Proved,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Unchecked => "unchecked",
            Status::Sampled => "sampled",
            Status::EveryInput => "every input",
            Status::Proved => "proved",
        }
    }
}

/// The direct calls in shipped files that prove a `requires` clause, and
/// those that check it when they run (OD-4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calls {
    pub proved: usize,
    pub checked: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TestKind {
    Test,
    /// Any other function of a test file, which a test may check through.
    Helper,
    Law,
    Example,
}

impl TestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TestKind::Test => "test",
            TestKind::Helper => "helper",
            TestKind::Law => "law",
            TestKind::Example => "example",
        }
    }
}

/// A test, a test helper, a law or a documentation example.
#[derive(Clone, Debug)]
pub struct Test {
    /// Its qualified name; an example's is its item's and its number.
    pub key: String,
    pub kind: TestKind,
    /// The item an example documents; empty for any other kind.
    pub item: String,
    pub canon: Canon,
    pub at: Place,
    pub checks: Vec<Check>,
}

/// One check of a [`Test`], in order (OD-6).
#[derive(Clone, Debug)]
pub struct Check {
    /// Without constants: a test may read any value (OD-6).
    pub said: Phrase,
    pub at: Place,
}

/// Checks and lowers `b` as `agl test` does, and the root package's
/// summary with its program when it is clean.
pub fn summarise(b: Build) -> (Report, Option<(Summary, agl_ir::Program)>) {
    let crate::Ran {
        report,
        program,
        safeguards,
        ..
    } = crate::build::run_build(
        b,
        crate::Want::Lower(crate::Checks::All),
        crate::Ask {
            safeguards: true,
            ..crate::Ask::default()
        },
        None,
    );
    let clean = report.is_clean();
    let mut found = safeguards.zip(program).filter(|_| clean);
    if let Some((summary, program)) = &mut found {
        law_tests(summary, program);
    }
    (report, found)
}

/// Gives each `impl` the law tests of `prog` that stand at it.
fn law_tests(summary: &mut Summary, prog: &agl_ir::Program) {
    let mut all: HashMap<Place, Vec<(String, String)>> = HashMap::new();
    for t in &prog.law_tests {
        let path = prog.files.get(t.loc.file as usize);
        let law = (t.name.strip_suffix(".law")).and_then(|n| n.rsplit('.').next());
        if let (Some(path), Some(law)) = (path, law) {
            let at = Place {
                path: path.clone(),
                line: t.loc.line,
                col: t.loc.col,
            };
            let tests = all.entry(at).or_default();
            tests.push((law.to_string(), t.name.clone()));
        }
    }
    for i in &mut summary.impls {
        i.tests = all.remove(&i.at).unwrap_or_default();
    }
}

/// What the summary is read from.
pub(crate) struct Input<'a> {
    pub(crate) pkg: &'a Package,
    pub(crate) units: &'a [Unit],
    pub(crate) resolved: &'a [Option<Resolved>],
    pub(crate) facts: &'a [Facts],
    pub(crate) env: &'a Env<'a>,
}

/// The summary of the root package.
pub(crate) fn summary(input: &Input<'_>) -> Summary {
    let calls = calls(input);
    let reader = Reader::new(input.env);
    let uses = (0..input.units.len())
        .map(|unit| {
            let none = Facts::default();
            let facts = input.facts.get(unit).unwrap_or(&none);
            let res = input.resolved.get(unit).and_then(Option::as_ref);
            reader.uses(unit, facts, &|n| {
                facts.clause_results.contains(&n) || res.is_some_and(|r| r.locals.contains_key(&n))
            })
        })
        .collect();
    let read = Read {
        input,
        reader,
        uses,
        consts: RefCell::default(),
    };
    let mut out = Summary::default();
    for (unit, u) in input.units.iter().enumerate() {
        if u.package != 0 {
            continue;
        }
        let (Some(ast), Some(facts), Some(uses)) =
            (u.ast(), input.facts.get(unit), read.uses.get(unit))
        else {
            continue;
        };
        let module = input.pkg.module_of.get(unit);
        let path = module.and_then(|&m| input.pkg.modules.get(m));
        let file = File {
            input,
            read: &read,
            uses,
            unit,
            u,
            ast,
            facts,
            module: path.map_or("", |m| m.path.as_str()),
        };
        file.read(&calls, &mut out);
    }
    out.impls = read.impls();
    out
}

/// What every file's part of the summary reads.
struct Read<'a> {
    input: &'a Input<'a>,
    reader: Reader<'a>,
    /// By unit.
    uses: Vec<Uses>,
    /// Each constant that was asked for, once.
    consts: RefCell<HashMap<DeclId, Rc<Known>>>,
}

/// A constant with its qualified name and the constants it reads itself.
struct Known {
    key: Rc<str>,
    it: Rc<Const>,
    reads: Vec<DeclId>,
}

impl Read<'_> {
    fn constant(&self, decl: DeclId) -> Option<Rc<Known>> {
        if let Some(k) = self.consts.borrow().get(&decl) {
            return Some(Rc::clone(k));
        }
        let (unit, n) = decl;
        let (ast, uses) = (self.input.env.ast(unit)?, self.uses.get(unit)?);
        let value = crate::lower::const_value(&ast, n)?;
        let name = ast.lower(n).map_or("", |t| ast.text(t));
        let known = Rc::new(Known {
            key: self.reader.key(decl),
            it: Rc::new(Const {
                name: match ast.owner_name(n) {
                    Some(owner) => format!("{owner}.{name}"),
                    None => name.to_string(),
                },
                text: ast.one_line(ast.span(value)),
                canon: canon(&ast, value, uses, &[]),
            }),
            reads: uses.constants(&ast, value),
        });
        self.consts.borrow_mut().insert(decl, Rc::clone(&known));
        Some(known)
    }

    /// The constants `reads`, and those that their initializers read.
    fn constants(&self, reads: Vec<DeclId>) -> BTreeMap<Rc<str>, Rc<Const>> {
        let mut out = BTreeMap::new();
        let mut todo = reads;
        while let Some(known) = todo.pop() {
            if let Some(k) = self.constant(known)
                && out.insert(Rc::clone(&k.key), Rc::clone(&k.it)).is_none()
            {
                todo.extend(&k.reads);
            }
        }
        out
    }

    /// The `impl`s of the root package, their tests left out.
    fn impls(&self) -> Vec<Impl> {
        let env = self.input.env;
        (env.impls.iter())
            .filter_map(|e| {
                let u = (self.input.units.get(e.unit))
                    .filter(|u| u.package == 0 && u.synthetic.is_none())?;
                let ast = u.ast()?;
                let name = crate::lower::impl_iface(&ast, e.node)?;
                let iface = Ty::Named(e.iface.clone()?, e.iface_args.clone());
                Some(Impl {
                    ty: shape(env, &e.target),
                    iface: shape(env, &iface),
                    at: place(u, ast.token_span(name)),
                    tests: Vec::new(),
                })
            })
            .collect()
    }
}

fn place(u: &Unit, span: Span) -> Place {
    let lc = u.file.line_col(span.start);
    Place {
        path: u.file.name().to_string(),
        line: lc.line,
        col: lc.col,
    }
}

/// The calls of each `requires` clause, by function, in clause order.
fn calls(input: &Input<'_>) -> HashMap<DeclId, Vec<Calls>> {
    let mut out: HashMap<DeclId, Vec<Calls>> = HashMap::new();
    for (unit, u) in input.units.iter().enumerate() {
        if u.package != 0 || u.kind() != FileKind::Shipped || u.synthetic.is_some() {
            continue;
        }
        let Some(facts) = input.facts.get(unit) else {
            continue;
        };
        for (call, callee) in &facts.req_calls {
            let Some(ast) = input.env.ast(callee.0) else {
                continue;
            };
            let clauses = (ast.nodes(callee.1))
                .filter(|&c| clause_kind(&ast, c) == Some(ClauseKind::Requires))
                .count();
            let counts = out.entry(*callee).or_default();
            counts.resize(clauses, Calls::default());
            let proved = facts.proved.get(call);
            for (i, n) in counts.iter_mut().enumerate() {
                if proved.and_then(|p| p.get(i)) == Some(&true) {
                    n.proved += 1;
                } else {
                    n.checked += 1;
                }
            }
        }
    }
    out
}

fn clause_kind(ast: &Ast<'_>, c: u32) -> Option<ClauseKind> {
    if ast.kind(c) != Some(SyntaxKind::Clause) {
        None
    } else if ast.has_keyword(c, Keyword::Requires) {
        Some(ClauseKind::Requires)
    } else {
        (ast.has_keyword(c, Keyword::Ensures)).then_some(ClauseKind::Ensures)
    }
}

/// One file of the root package, as the summary reads it.
struct File<'a> {
    input: &'a Input<'a>,
    read: &'a Read<'a>,
    uses: &'a Uses,
    unit: usize,
    u: &'a Unit,
    ast: Ast<'a>,
    facts: &'a Facts,
    /// The path of its module.
    module: &'a str,
}

impl File<'_> {
    fn read(&self, calls: &HashMap<DeclId, Vec<Calls>>, out: &mut Summary) {
        let ast = &self.ast;
        let real = self.u.synthetic.is_none();
        let shipped = self.u.kind() == FileKind::Shipped && real;
        let Some(root) = ast.tree().root() else {
            return;
        };
        for n in ast.nodes(root) {
            if real && ast.kind(n) == Some(SyntaxKind::ForeignDecl) {
                out.foreign.extend(self.foreign(n));
            }
            match ast.kind(n) {
                Some(SyntaxKind::FnDecl | SyntaxKind::ForeignDecl) if shipped => {
                    let calls = calls.get(&(self.unit, n)).map_or(&[][..], Vec::as_slice);
                    match self.func(n, calls) {
                        Some(f) => out.funcs.push(f),
                        None => out.others.push(self.other(n)),
                    }
                }
                Some(SyntaxKind::TypeDecl) if shipped => out.types.push(self.type_decl(n)),
                Some(SyntaxKind::FnDecl) => out.tests.push(self.test(n)),
                Some(SyntaxKind::InterfaceDecl) if real => {
                    out.tests.extend(self.laws(n));
                    out.others.push(self.other(n));
                }
                Some(SyntaxKind::TypeDecl | SyntaxKind::ForeignDecl | SyntaxKind::ConstDecl)
                    if real =>
                {
                    out.others.push(self.other(n));
                }
                _ => {}
            }
        }
    }

    fn place(&self, span: Span) -> Place {
        place(self.u, span)
    }

    fn key(&self, n: u32) -> String {
        self.read.reader.key((self.unit, n)).to_string()
    }

    /// The canonical text of node `n`, the names of the items `own` blank.
    fn canon(&self, n: u32, own: &[&str]) -> Canon {
        canon(&self.ast, n, self.uses, own)
    }

    /// The canonical text of function `f`, named `key`, in which its own
    /// name and its type's are blank.
    fn canon_of_fn(&self, f: u32, key: &str) -> Canon {
        match self.ast.owner(f) {
            Some(_) => {
                let owner = key.rsplit_once('.').map_or("", |(owner, _)| owner);
                self.canon(f, &[key, owner])
            }
            None => self.canon(f, &[key]),
        }
    }

    /// Node `n` of an item, with what it reads.
    fn phrase(&self, n: u32) -> Phrase {
        let ast = &self.ast;
        Phrase {
            text: ast.one_line(ast.span(n)),
            canon: self.canon(n, &[]),
            consts: self.read.constants(self.uses.constants(ast, n)),
        }
    }

    fn other(&self, n: u32) -> Other {
        let key = self.key(n);
        Other {
            canon: self.canon(n, &[&key]),
            key,
        }
    }

    /// Where the name of item `n` is, `name` its token.
    fn named_at(&self, n: u32, name: Option<u32>) -> Place {
        self.place(name.map_or_else(|| self.ast.span(n), |t| self.ast.token_span(t)))
    }

    /// Function `f`; `None` for a foreign resource type.
    fn func(&self, f: u32, calls: &[Calls]) -> Option<Func> {
        let ast = &self.ast;
        let name = ast.lower(f)?;
        let env = self.input.env;
        let sig = env.sig(self.unit, f, env.item_scope(self.unit, f).as_ref());
        let mut clauses = self.clauses(f);
        let requires = (clauses.iter_mut()).filter(|c| c.kind == ClauseKind::Requires);
        for (clause, calls) in requires.zip(calls) {
            clause.calls = *calls;
        }
        let at = self.named_at(f, Some(name));
        let (params, result) = self.signature(&sig, &at);
        let key = self.key(f);
        let types = (sig.receiver.iter().map(|(_, t)| t)).chain(sig.params.iter().map(|p| &p.ty));
        let access = (params.iter().zip(types))
            .filter_map(|(p, t)| access::access(env, self.unit, t, &p.at))
            .collect();
        Some(Func {
            canon: self.canon_of_fn(f, &key),
            key,
            at,
            clauses,
            params,
            result,
            access,
            narrowing: self.narrowing(f),
        })
    }

    /// Foreign function `f`; `None` for a foreign resource type.
    fn foreign(&self, f: u32) -> Option<Foreign> {
        let ast = &self.ast;
        let name = ast.lower(f)?;
        let key = self.key(f);
        Some(Foreign {
            canon: self.canon_of_fn(f, &key),
            key,
            at: self.named_at(f, Some(name)),
            text: ast.one_line(ast.span(f)),
            trusted: ast.attribute(f, crate::foreign::TRUSTED).is_some(),
        })
    }

    /// The calls in function `f` that make a capability narrower, those of
    /// its function literals included.
    fn narrowing(&self, f: u32) -> Vec<Narrowing> {
        let ast = &self.ast;
        let mut out: Vec<Narrowing> = (ast.tree().preorder_from(f))
            .filter_map(|ev| {
                let WalkEvent::Enter(n) = ev else {
                    return None;
                };
                if ast.kind(n) != Some(SyntaxKind::CallExpr) {
                    return None;
                }
                let callee = ast.nodes(n).next()?;
                let fact = self.facts.std.get(&callee)?;
                let call = crate::std_lib::narrowing(fact.owner, &fact.name)?;
                let args = ast.node_of(n, SyntaxKind::ArgList)?;
                let (_, name) = crate::query::named(*ast, callee)?;
                let name = ast.token_span(name);
                let written = Span {
                    end: ast.span(n).end,
                    ..name
                };
                Some(Narrowing {
                    call,
                    said: Phrase {
                        text: ast.one_line(written),
                        ..self.phrase(args)
                    },
                    at: self.place(name),
                })
            })
            .collect();
        // The walk enters the last call of a chain first.
        out.sort_by(|a, b| a.at.cmp(&b.at));
        out
    }

    fn signature(&self, sig: &Sig, at: &Place) -> (Vec<Part>, Part) {
        let env = self.input.env;
        let part = |name: &str, mode: Mode, ty: &Ty, at: Place| {
            let mode = match mode {
                Mode::Read => "",
                Mode::Mut => "mut ",
                Mode::Take => "take ",
            };
            Part {
                name: name.to_string(),
                text: format!("{name}: {mode}{}", env.show_ty(self.unit, ty)),
                at,
                shape: shape(env, ty),
            }
        };
        let receiver = (sig.receiver.iter()).map(|(mode, ty)| part("self", *mode, ty, at.clone()));
        let params = receiver
            .chain((sig.params.iter()).map(|p| {
                let at = self.place(self.ast.span(p.node));
                part(&p.name, p.mode, &p.ty, at)
            }))
            .collect();
        let result = Part {
            name: "result".to_string(),
            text: format!("-> {}", env.show_ty(self.unit, &sig.result)),
            at: at.clone(),
            shape: shape(env, &sig.result),
        };
        (params, result)
    }

    /// The clauses of function or type `n`.
    fn clauses(&self, n: u32) -> Vec<Clause> {
        let ast = &self.ast;
        (ast.nodes(n))
            .filter_map(|c| {
                let proved = self.facts.ensures_proved.contains(&c);
                Some(Clause {
                    kind: clause_kind(ast, c)?,
                    said: self.phrase(c),
                    at: self.place(ast.span(c)),
                    status: proved.then_some(Status::Proved),
                    calls: Calls::default(),
                })
            })
            .collect()
    }

    fn type_decl(&self, d: u32) -> Type {
        let ast = &self.ast;
        let env = self.input.env;
        let refined = ast.node_of(d, SyntaxKind::RefineDef);
        let module = self.input.pkg.module_of.get(self.unit).copied();
        let declared = module.map(|m| env.decl_type(m, self.unit, d).0);
        let Other { key, canon } = self.other(d);
        Type {
            key,
            canon,
            at: self.named_at(d, ast.upper(d)),
            def: refined.map(|r| self.phrase(r)),
            ensures: self.clauses(d),
            shape: (declared.as_ref())
                .filter(|_| refined.is_some())
                .map(|t| shape(env, t)),
            held: declared.and_then(|t| access::parts_of(env, &t)),
            parts: self.fields(d),
        }
    }

    /// The fields of record, newtype or sum `d`.
    fn fields(&self, d: u32) -> Vec<Part> {
        let ast = &self.ast;
        let env = self.input.env;
        let scope = env.decl_scope(self.unit, d);
        let part = |name: String, holder: u32| {
            let is_type = |&c: &u32| ast.kind(c).is_some_and(SyntaxKind::is_type);
            let ty = ast.nodes(holder).find(is_type)?;
            Some(Part {
                text: format!("{name}: {}", ast.one_line(ast.span(ty))),
                at: self.place(ast.span(holder)),
                shape: shape(env, &env.lower(&scope, ty)),
                name,
            })
        };
        let fields = |holder: u32, prefix: &str| -> Vec<Part> {
            (ast.nodes(holder))
                .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
                .filter_map(|f| {
                    let name = ast.lower(f).map_or("", |t| ast.text(t));
                    part(format!("{prefix}{name}"), f)
                })
                .collect()
        };
        let mut out = Vec::new();
        for def in ast.nodes(d) {
            match ast.kind(def) {
                Some(SyntaxKind::RecordDef) => out.extend(fields(def, "")),
                Some(SyntaxKind::NewtypeDef) => out.extend(part("value".to_string(), def)),
                Some(SyntaxKind::SumDef) => {
                    for v in ast.nodes(def) {
                        let name = ast.upper(v).map_or("", |t| ast.text(t));
                        out.extend(fields(v, &format!("{name}.")));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Function `f` of a test file, or of the unit that holds a file's
    /// documentation examples.
    fn test(&self, f: u32) -> Test {
        let ast = &self.ast;
        let token = ast.lower(f);
        let name = token.map_or("", |t| ast.text(t));
        let body = ast.node_of(f, SyntaxKind::Block);
        let example = (self.u.synthetic.as_ref()).and_then(|s| s.names.get(name));
        if let (Some(shown), Some(body)) = (example, body) {
            let item = shown.rsplit_once('.').map_or("", |(item, _)| item);
            let first = ast.nodes(body).next().unwrap_or(body);
            return Test {
                key: format!("{}.{shown}", self.module),
                kind: TestKind::Example,
                item: format!("{}.{item}", self.module),
                canon: self.canon(body, &[]),
                at: self.place(ast.span(first)),
                checks: self.checks(body),
            };
        }
        let is_test = ast.owner(f).is_none() && name.starts_with("test_");
        let key = self.key(f);
        Test {
            canon: self.canon_of_fn(f, &key),
            key,
            kind: if is_test {
                TestKind::Test
            } else {
                TestKind::Helper
            },
            item: String::new(),
            at: self.named_at(f, token),
            checks: body.map_or_else(Vec::new, |b| self.checks(b)),
        }
    }

    /// The checks in `body`, those of its function literals included.
    fn checks(&self, body: u32) -> Vec<Check> {
        let ast = &self.ast;
        (ast.tree().preorder_from(body))
            .filter_map(|ev| {
                let WalkEvent::Enter(n) = ev else {
                    return None;
                };
                let forall = match ast.kind(n)? {
                    SyntaxKind::AssertStmt => None,
                    SyntaxKind::CallExpr => {
                        let callee = ast.nodes(n).next()?;
                        match self.facts.test_methods.get(&callee) {
                            Some(m) if m == "forall" => Some(self.forall(callee)),
                            Some(_) => None,
                            None if self.passes_test(n) => None,
                            None => return None,
                        }
                    }
                    _ => return None,
                };
                let (text, canon) =
                    forall.unwrap_or_else(|| (ast.one_line(ast.span(n)), self.canon(n, &[])));
                Some(Check {
                    said: Phrase {
                        text,
                        canon,
                        ..Phrase::default()
                    },
                    at: self.place(ast.span(n)),
                })
            })
            .collect()
    }

    /// `t.forall<T>`, `T` as the checker settled it: the checks of its body
    /// stand for themselves.
    fn forall(&self, callee: u32) -> (String, Canon) {
        let ast = &self.ast;
        let on = ast.nodes(callee).next();
        match (on, self.facts.targs.get(&callee)) {
            (Some(on), Some(targs)) => {
                let drawn: Vec<&Ty> = targs.iter().map(|(_, t)| t).collect();
                let shown = |t: &&Ty| self.input.env.show_ty(self.unit, t);
                let shown: Vec<String> = drawn.iter().map(shown).collect();
                let head = format!("{}.forall", ast.one_line(ast.span(on)));
                let canon = self.read.reader.types(self.unit, &head, &drawn);
                (format!("{head}<{}>", shown.join(", ")), canon)
            }
            _ => (ast.one_line(ast.span(callee)), self.canon(callee, &[])),
        }
    }

    /// Whether call `n` hands a `Test` on, so that it checks for its caller.
    fn passes_test(&self, n: u32) -> bool {
        let ast = &self.ast;
        let Some(res) = self.input.resolved.get(self.unit).and_then(Option::as_ref) else {
            return false;
        };
        (ast.node_of(n, SyntaxKind::ArgList).into_iter())
            .flat_map(|l| ast.nodes(l))
            .filter_map(|a| ast.nodes(a).last())
            .filter_map(|e| res.locals.get(&e))
            .filter_map(|id| self.facts.bindings.get(id))
            .any(|t| matches!(t, Ty::Named(Def::Prelude("Test"), _)))
    }

    /// The laws of interface `i`. Each has one check: the types it draws
    /// and its body.
    fn laws(&self, i: u32) -> Vec<Test> {
        let ast = &self.ast;
        let iface = self.key(i);
        (ast.nodes(i))
            .filter(|&l| ast.kind(l) == Some(SyntaxKind::LawDecl))
            .map(|l| {
                let token = ast.lower(l);
                let name = token.map_or("", |t| ast.text(t));
                let at = self.named_at(l, token);
                let key = format!("{iface}.{name}");
                let canon = self.canon(l, &[&key]);
                Test {
                    key,
                    kind: TestKind::Law,
                    item: String::new(),
                    at: at.clone(),
                    checks: vec![Check {
                        said: Phrase {
                            text: ast.one_line(ast.span(l)),
                            canon: canon.clone(),
                            ..Phrase::default()
                        },
                        at,
                    }],
                    canon,
                }
            })
            .collect()
    }
}
