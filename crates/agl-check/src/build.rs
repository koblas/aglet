//! A build: the package being checked and the packages its manifests name
//! (DOC-SPEC 3, "Where an import comes from", "Handles", "Pinned
//! packages"; design 62, decisions LK-7 to LK-12, LK-22 to LK-27, LK-34,
//! LK-50 to LK-52). The caller reads the file system through a `read`
//! callback; this module walks the graph, finds what cannot load, checks
//! each dependency, reports E0921, E0923, E0924 and a dependency's E0900 at
//! the root's `[dependencies]` entries, and lowers the build for a run.

use crate::cache::Cache;
use crate::manifest::{self, DependencySource};
use crate::{Checks, PackageSource, Report};
use agl_syntax::{Diagnostic, SourceFile, Span, diag};
use std::collections::HashMap;

/// Where a package is: its identity (decision LK-7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A directory, relative to the root's, written with `/`; `.` is the
    /// root.
    Path(String),
    /// A repository, byte for byte as the manifest writes it.
    Git { url: String },
}

impl Source {
    /// `path+<dir>` or `git+<url>`.
    pub fn identity(&self) -> String {
        match self {
            Source::Path(p) => format!("path+{p}"),
            Source::Git { url } => format!("git+{url}"),
        }
    }
}

/// One `[dependencies]` entry that names a package: its handle, where the
/// package is, and the span of the handle.
#[derive(Clone, Debug)]
pub struct Requirement {
    pub handle: String,
    pub source: Source,
    pub rev: Option<String>,
    pub span: Span,
}

/// A package `read` found: its `agl.toml` and `src/**/*.agl` files.
pub struct Loaded {
    /// Read from step 3 (#557), which locks each package by identity.
    pub source: Source,
    pub package: PackageSource,
    /// The package's hash; read from step 3 (#557), which checks it
    /// against `agl.lock`.
    pub hash: Option<String>,
}

/// The requirements of the manifest `manifest` of the package at `at`, in
/// manifest order. An entry whose shape or value is wrong (E0940) or whose
/// handle is invalid (E0157) names nothing; so does a path dependency of a
/// git package, which only step 3 can judge (decision LK-25). The flag
/// says whether every `[dependencies]` entry names a package: false for an
/// unreadable manifest.
pub fn requirements(manifest: &[u8], at: &Source, root_abs: &str) -> (Vec<Requirement>, bool) {
    let Ok(text) = std::str::from_utf8(manifest) else {
        return (Vec::new(), false);
    };
    let (Some(m), _) = manifest::read(&SourceFile::new("agl.toml", text)) else {
        return (Vec::new(), false);
    };
    let reqs = m
        .dependencies
        .into_iter()
        .filter_map(|d| {
            let (source, rev) = match (d.source?, at) {
                (DependencySource::Path(p), Source::Path(dir)) => {
                    (Source::Path(locate(root_abs, dir, &p)), None)
                }
                // Reached from step 3 (#557), which loads git packages.
                (DependencySource::Path(_), Source::Git { .. }) => return None,
                (DependencySource::Git { url, rev }, _) => (Source::Git { url }, Some(rev)),
            };
            Some(Requirement {
                handle: d.handle,
                source,
                rev,
                span: d.span,
            })
        })
        .collect();
    (reqs, m.dependencies_whole)
}

/// The directory `path`, written in the package at `dir` (relative to the
/// root), relative to the root: joined to the root's absolute directory,
/// lexically normalized (no symlink is followed), then made relative to
/// it again. `.` is the root itself.
fn locate(root_abs: &str, dir: &str, path: &str) -> String {
    let abs = normalize(&format!("{root_abs}/{dir}/{path}"));
    let root = normalize(root_abs);
    let common = abs.iter().zip(&root).take_while(|(a, b)| a == b).count();
    let up = root.len().saturating_sub(common);
    let rel: Vec<&str> = std::iter::repeat_n("..", up)
        .chain(abs.iter().skip(common).map(String::as_str))
        .collect();
    if rel.is_empty() {
        ".".to_string()
    } else {
        rel.join("/")
    }
}

/// The segments of `path` with `.` and `x/..` removed.
fn normalize(path: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." if out.last().is_some_and(|s| s != "..") => {
                out.pop();
            }
            s => out.push(s.to_string()),
        }
    }
    out
}

/// One package of the build.
struct Node {
    source: Source,
    /// Its files; `None` for the root (held in [`Build::root`]) and for a
    /// package that did not load.
    package: Option<PackageSource>,
    /// A path package with no `agl.toml` (E0924).
    missing: bool,
    /// Its requirements, each with the node it names.
    edges: Vec<(Requirement, usize)>,
}

/// The packages a check reads: the root, then each package its manifests
/// name, breadth first, one per identity.
pub struct Build {
    root: PackageSource,
    nodes: Vec<Node>,
    /// Every root `[dependencies]` entry names a package. When one names
    /// nothing it is the cause of all the build then lacks, so neither
    /// E0921 nor a dependency's E0900 is reported (design 62, 2b).
    whole: bool,
}

impl Build {
    /// How many bytes of source the build holds, dependencies included.
    pub fn source_len(&self) -> usize {
        let packages = self.nodes.iter().filter_map(|n| n.package.as_ref());
        packages
            .chain([&self.root])
            .flat_map(|p| &p.files)
            .map(|(_, bytes)| bytes.len())
            .sum()
    }

    /// The root package's source, which `agl query find` adds its shape
    /// file to.
    pub(crate) fn root_mut(&mut self) -> &mut PackageSource {
        &mut self.root
    }
}

/// Reads the build of `root`, whose directory is `root_abs`. `read` is
/// called once per identity the walk reaches, with the `rev` that first
/// names it; `None` means no `agl.toml` there, or a git package (not
/// loaded before step 3, and silent). The `rev` is for step 3 (#557),
/// which fetches git packages; path packages have none.
pub fn load_build(
    root: PackageSource,
    root_abs: &str,
    read: &mut dyn FnMut(&Source, Option<&str>) -> Option<Loaded>,
) -> Build {
    let mut nodes = vec![Node {
        source: Source::Path(".".to_string()),
        package: None,
        missing: false,
        edges: Vec::new(),
    }];
    let mut by_identity: HashMap<String, usize> = HashMap::new();
    by_identity.insert(Source::Path(".".to_string()).identity(), 0);
    let mut queue = std::collections::VecDeque::from([0usize]);
    let mut whole = false;
    while let Some(n) = queue.pop_front() {
        let Some(node) = nodes.get(n) else {
            continue;
        };
        let manifest = match (n, &node.package) {
            (0, _) => &root.manifest,
            (_, Some(p)) => &p.manifest,
            (_, None) => continue,
        };
        let (reqs, all_named) = requirements(manifest, &node.source, root_abs);
        if n == 0 {
            whole = all_named;
        }
        let mut edges = Vec::with_capacity(reqs.len());
        for req in reqs {
            let id = req.source.identity();
            let t = match by_identity.get(&id) {
                Some(&t) => t,
                None => {
                    let loaded = read(&req.source, req.rev.as_deref());
                    let missing = loaded.is_none() && matches!(req.source, Source::Path(_));
                    nodes.push(Node {
                        source: req.source.clone(),
                        package: loaded.map(|l| l.package),
                        missing,
                        edges: Vec::new(),
                    });
                    let t = nodes.len() - 1;
                    by_identity.insert(id, t);
                    queue.push_back(t);
                    t
                }
            };
            edges.push((req, t));
        }
        if let Some(node) = nodes.get_mut(n) {
            node.edges = edges;
        }
    }
    Build { root, nodes, whole }
}

/// The identity, relative directory and its display form of node `n`.
fn dir_of(nodes: &[Node], n: usize) -> String {
    match nodes.get(n).map(|node| &node.source) {
        Some(Source::Path(p)) => p.clone(),
        Some(Source::Git { url }) => url.clone(),
        None => String::new(),
    }
}

fn identity_of(nodes: &[Node], n: usize) -> String {
    nodes
        .get(n)
        .map(|node| node.source.identity())
        .unwrap_or_default()
}

/// Checks a build: each dependency that loads, leaves first, then the
/// root. The root's report holds E0921, E0923, E0924 and a dependency's
/// E0900 in its `agl.toml`, each at the root entry through which the
/// package is reached (decision LK-27).
pub fn check_build(b: Build) -> Report {
    run_build(b, crate::Want::Check, crate::Ask::default(), None).report
}

/// [`check_build`], reusing what `cache` keeps and adding to it.
pub fn check_build_cached(b: Build, cache: &mut Cache) -> Report {
    run_build(b, crate::Want::Check, crate::Ask::default(), Some(cache)).report
}

/// [`check_build`], with the root's program or index when `want` asks
/// for it and what `ask` asks of the root, reusing what `cache` keeps and
/// adding to it. The dependencies' own checks share it: a result is found
/// by what it follows from.
pub(crate) fn run_build(
    b: Build,
    want: crate::Want,
    ask: crate::Ask<'_>,
    mut cache: Option<&mut Cache>,
) -> crate::Ran {
    let Build { root, nodes, whole } = b;
    let root_edges: &[(Requirement, usize)] = nodes.first().map_or(&[], |n| &n.edges);
    let via = entries(&nodes);
    let span_of = |n: usize| -> Option<Span> {
        via.get(n)
            .copied()
            .flatten()
            .and_then(|e| root_edges.get(e))
            .map(|(r, _)| r.span)
    };
    let mut diags = Vec::new();
    let (on_cycle, cycles, order) = walk(&nodes);
    for path in cycles {
        let at = cycle_entry(&nodes, &path)
            .and_then(|e| root_edges.get(e))
            .map(|(r, _)| r.span);
        let Some(at) = at else {
            continue;
        };
        let chain: Vec<String> = path.iter().map(|&n| identity_of(&nodes, n)).collect();
        diags.push(Diagnostic::error(
            "package-cycle-forbidden",
            at,
            format!(
                "packages depend on each other in a cycle: {}; no package on it loads",
                chain.join(" → ")
            ),
        ));
    }
    for (n, node) in nodes.iter().enumerate() {
        if !node.missing || on_cycle.get(n).copied().unwrap_or(false) {
            continue;
        }
        let Some(at) = span_of(n) else {
            continue;
        };
        let names = nodes
            .iter()
            .flat_map(|m| &m.edges)
            .find(|(_, t)| *t == n)
            .map(|(r, _)| r.handle.clone())
            .unwrap_or_default();
        diags.push(Diagnostic::error(
            "package-manifest-missing",
            at,
            format!(
                "no `agl.toml` at `{}` (`{}`), which `{names}` names, so the package does not \
                 load",
                dir_of(&nodes, n),
                identity_of(&nodes, n)
            ),
        ));
    }
    if whole {
        diags.extend(revisions(&nodes, &span_of));
    }
    // Leaves first, so each package's dependencies are judged before it.
    let mut ok = vec![false; nodes.len()];
    for &n in &order {
        if n == 0 || on_cycle.get(n).copied().unwrap_or(false) {
            continue;
        }
        let Some(package) = nodes.get(n).and_then(|node| node.package.clone()) else {
            continue;
        };
        // A query answers from each dependency file that parses, whatever
        // the rest of the dependency reports (QD-8).
        if want == crate::Want::Query {
            if let Some(slot) = ok.get_mut(n) {
                *slot = true;
            }
            continue;
        }
        let (handles, deps, _) = program(&nodes, &ok, n);
        let report = crate::run_program(
            package,
            handles,
            deps,
            crate::Want::Check,
            crate::Ask::default(),
            None,
            cache.as_deref_mut(),
        )
        .report;
        match own_failure(
            &report,
            span_of(n),
            &dir_of(&nodes, n),
            &identity_of(&nodes, n),
        ) {
            Some(d) => diags.extend(d),
            None => {
                if let Some(slot) = ok.get_mut(n) {
                    *slot = true;
                }
            }
        }
    }
    // The root judges each loaded dependency's foreign items (decision
    // LK-51): granted by a root handle whose entry names it.
    let (handles, deps, members) = program(&nodes, &ok, 0);
    let mut grants = Vec::new();
    let mut internal = Vec::new();
    for (i, &m) in members.iter().enumerate().filter(|_| whole) {
        let Some(at) = span_of(m) else {
            internal.push(format!(
                "dependency `{}` is in the root's program but reached by no root entry",
                identity_of(&nodes, m)
            ));
            continue;
        };
        grants.push(crate::Grant {
            package: i + 1,
            identity: identity_of(&nodes, m),
            at,
            handles: root_edges
                .iter()
                .filter(|(_, t)| *t == m)
                .map(|(r, _)| r.handle.clone())
                .collect(),
        });
    }
    let mut ran = crate::run_program(root, handles, deps, want, ask, Some(grants), cache);
    ran.report.internal.extend(internal);
    if let Some(manifest) = ran.report.files.first_mut() {
        manifest.diagnostics.extend(diags);
        diag::sort(&mut manifest.diagnostics);
    }
    ran
}

/// Checks a build as [`check_build`] does and lowers the root's program
/// (decision LK-52): every loaded package's code, dependency files named
/// `dir/file`, and the root's tests only. Canonical form is not checked:
/// the report holds no `format` diagnostic (spec section 14). The program
/// is `None` when the report holds any other diagnostic, the build's
/// included, or an internal error; the report is the same whichever `checks`
/// the program is to run. Lowering recurses over the syntax, so
/// call this on a large stack (`agl-interp`'s `STACK_SIZE`).
pub fn lower_build(b: Build, checks: Checks) -> (Report, Option<agl_ir::Program>) {
    lowered(b, checks, None)
}

/// [`lower_build`], reusing what `cache` keeps and adding to it.
pub fn lower_build_cached(
    b: Build,
    checks: Checks,
    cache: &mut Cache,
) -> (Report, Option<agl_ir::Program>) {
    lowered(b, checks, Some(cache))
}

fn lowered(
    b: Build,
    checks: Checks,
    cache: Option<&mut Cache>,
) -> (Report, Option<agl_ir::Program>) {
    let crate::Ran {
        report, program, ..
    } = run_build(b, crate::Want::Lower(checks), crate::Ask::default(), cache);
    let clean = report.is_clean();
    (report, program.filter(|_| clean))
}

/// Whether two `rev`s agree: one is a prefix of the other (decision
/// LK-22).
fn agree(a: &str, b: &str) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// The `agl.toml` of node `n`, named by its directory.
fn manifest_of(nodes: &[Node], n: usize) -> String {
    match dir_of(nodes, n).as_str() {
        "." => "agl.toml".to_string(),
        dir => format!("{dir}/agl.toml"),
    }
}

/// One E0921 per git package two manifests ask for at revisions that
/// disagree (decisions LK-22, LK-50). The requirements are taken in walk
/// order (root, then breadth first, each manifest in order), a package
/// that fails its check included. When the root names the package, only
/// its entries count: the second that disagrees with an earlier one is
/// reported at itself. Otherwise the first requirement that disagrees
/// with an earlier one is reported at the root entry through which its
/// manifest is reached (decision LK-27), `span_of`.
fn revisions(nodes: &[Node], span_of: &dyn Fn(usize) -> Option<Span>) -> Vec<Diagnostic> {
    let mut index: HashMap<String, usize> = HashMap::new();
    // Each requirement: the node whose manifest writes it, and its `rev`.
    type Asks<'a> = Vec<(usize, &'a Requirement, &'a str)>;
    let mut packages: Vec<(String, Asks<'_>)> = Vec::new();
    for (n, node) in nodes.iter().enumerate() {
        for (r, _) in &node.edges {
            let (Source::Git { .. }, Some(rev)) = (&r.source, r.rev.as_deref()) else {
                continue;
            };
            let id = r.source.identity();
            let i = *index.entry(id.clone()).or_insert_with(|| {
                packages.push((id, Vec::new()));
                packages.len() - 1
            });
            if let Some((_, reqs)) = packages.get_mut(i) {
                reqs.push((n, r, rev));
            }
        }
    }
    let mut out = Vec::new();
    for (id, mut reqs) in packages {
        if reqs.iter().any(|&(n, _, _)| n == 0) {
            reqs.retain(|&(n, _, _)| n == 0);
        }
        // Revs that agree with each other are prefixes of the longest, so
        // a new one agrees with all of them iff it agrees with that one.
        let mut longest = "";
        let mut found = None;
        for (i, &(n, r, rev)) in reqs.iter().enumerate() {
            if agree(longest, rev) {
                if rev.len() > longest.len() {
                    longest = rev;
                }
                continue;
            }
            let earlier = reqs.iter().take(i).find(|e| !agree(e.2, rev));
            found = earlier.map(|&e| ((n, r, rev), e));
            break;
        }
        let Some(((n, r, rev), (m, e, erev))) = found else {
            continue;
        };
        let message = if n == 0 {
            format!(
                "handle `{}` asks for `{id}` at rev `{rev}`, but handle `{}` asks for it at rev \
                 `{erev}`: a build holds one revision of a package, and neither rev is a prefix \
                 of the other; give both entries the same `rev`",
                r.handle, e.handle
            )
        } else {
            format!(
                "`{}` asks for `{id}` at rev `{rev}`, but `{}` asks for it at rev `{erev}`: a \
                 build holds one revision of a package, and neither rev is a prefix of the \
                 other; an entry for it under `[dependencies]` here decides which",
                manifest_of(nodes, n),
                manifest_of(nodes, m)
            )
        };
        let at = if n == 0 { Some(r.span) } else { span_of(n) };
        if let Some(at) = at {
            out.push(Diagnostic::error("package-revision-duplicate", at, message));
        }
    }
    out
}

/// Whether `code` is one [`check_build`] adds to the root's `agl.toml`:
/// about a dependency, which no edit of the root's files fixes (design 62,
/// "Cache").
pub fn is_build_diagnostic(code: &str) -> bool {
    matches!(
        code,
        "package-dependency-invalid"
            | "package-manifest-missing"
            | "package-cycle-forbidden"
            | "package-revision-duplicate"
    )
}

/// For each node, the index among the root's requirements of the entry
/// through which it is reached: its own when the root names it, else the
/// first direct dependency on the breadth-first path to it (decision
/// LK-27). `None` for the root.
fn entries(nodes: &[Node]) -> Vec<Option<usize>> {
    let mut via: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut queue = std::collections::VecDeque::new();
    if let Some(root) = nodes.first() {
        for (e, (_, t)) in root.edges.iter().enumerate() {
            if let Some(slot) = via.get_mut(*t)
                && slot.is_none()
                && *t != 0
            {
                *slot = Some(e);
                queue.push_back(*t);
            }
        }
    }
    while let Some(n) = queue.pop_front() {
        let from = via.get(n).copied().flatten();
        for (_, t) in nodes.get(n).map_or(&[][..], |node| &node.edges) {
            if let Some(slot) = via.get_mut(*t)
                && slot.is_none()
                && *t != 0
            {
                *slot = from;
                queue.push_back(*t);
            }
        }
    }
    via
}

/// The index among the root's requirements of the entry at which the
/// cycle through `cycle` is reported (decisions LK-27, LK-38): the first,
/// in manifest order, from which a member of the cycle other than the
/// root is reached without passing through the root; for the root naming
/// itself, that entry.
fn cycle_entry(nodes: &[Node], cycle: &[usize]) -> Option<usize> {
    let root_edges = nodes.first().map_or(&[][..], |n| &n.edges);
    let members: Vec<usize> = cycle.iter().copied().filter(|&m| m != 0).collect();
    if members.is_empty() {
        return root_edges.iter().position(|(_, t)| *t == 0);
    }
    root_edges.iter().position(|(_, start)| {
        let mut seen = vec![false; nodes.len()];
        let mut queue = std::collections::VecDeque::from([*start]);
        while let Some(m) = queue.pop_front() {
            if m == 0 || seen.get(m).copied().unwrap_or(true) {
                continue;
            }
            if members.contains(&m) {
                return true;
            }
            if let Some(s) = seen.get_mut(m) {
                *s = true;
            }
            queue.extend(
                nodes
                    .get(m)
                    .map_or(&[][..], |n| &n.edges)
                    .iter()
                    .map(|e| e.1),
            );
        }
        false
    })
}

/// A depth-first walk from the root (decision LK-34): which nodes are on
/// a cycle; each cycle, once per set of identities, as the nodes around
/// it, the first repeated last; and the nodes leaves first.
fn walk(nodes: &[Node]) -> (Vec<bool>, Vec<Vec<usize>>, Vec<usize>) {
    let mut on_cycle = vec![false; nodes.len()];
    let mut cycles = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut order = Vec::new();
    let mut state = vec![0u8; nodes.len()]; // 0 new, 1 on the path, 2 done
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    if let Some(s) = state.get_mut(0) {
        *s = 1;
    }
    while let Some(&mut (n, ref mut next)) = stack.last_mut() {
        let edge = nodes.get(n).and_then(|node| node.edges.get(*next));
        *next += 1;
        let Some(&(_, t)) = edge else {
            if let Some(s) = state.get_mut(n) {
                *s = 2;
            }
            order.push(n);
            stack.pop();
            continue;
        };
        match state.get(t).copied() {
            Some(0) => {
                if let Some(s) = state.get_mut(t) {
                    *s = 1;
                }
                stack.push((t, 0));
            }
            Some(1) => {
                let start = stack.iter().position(|&(m, _)| m == t).unwrap_or(0);
                let mut path: Vec<usize> = stack.iter().skip(start).map(|&(m, _)| m).collect();
                for &m in &path {
                    if let Some(c) = on_cycle.get_mut(m) {
                        *c = true;
                    }
                }
                let mut key = path.clone();
                key.sort_unstable();
                // Two edges that close the same cycle (two entries naming
                // one identity) are one cycle.
                if seen.insert(key) {
                    path.push(t);
                    cycles.push(path);
                }
            }
            _ => {}
        }
    }
    (on_cycle, cycles, order)
}

/// The program that checks node `n` (design 62, "One program per check"):
/// its handles whose package checked clean, each with that package's index
/// in the program, and those packages, each with its own handles. A
/// package that did not load is a handle with no package (N-11). Last,
/// the node of each of those packages.
fn program(
    nodes: &[Node],
    ok: &[bool],
    n: usize,
) -> (HashMap<String, usize>, Vec<crate::Dep>, Vec<usize>) {
    let loaded = |t: usize| ok.get(t).copied().unwrap_or(false);
    // Program index of each node in it, breadth first from `n`.
    let mut index: HashMap<usize, usize> = HashMap::from([(n, 0)]);
    let mut members = vec![n];
    let mut queue = std::collections::VecDeque::from([n]);
    while let Some(m) = queue.pop_front() {
        for (_, t) in nodes.get(m).map_or(&[][..], |node| &node.edges) {
            if loaded(*t) && !index.contains_key(t) {
                index.insert(*t, members.len());
                members.push(*t);
                queue.push_back(*t);
            }
        }
    }
    let handles_of = |m: usize| -> HashMap<String, Option<usize>> {
        nodes
            .get(m)
            .map_or(&[][..], |node| &node.edges)
            .iter()
            .map(|(r, t)| {
                (
                    r.handle.clone(),
                    index.get(t).copied().filter(|_| loaded(*t)),
                )
            })
            .collect()
    };
    let own = handles_of(n)
        .into_iter()
        .filter_map(|(h, i)| Some((h, i?)))
        .collect();
    let (deps, of) = members
        .iter()
        .skip(1)
        .filter_map(|&m| {
            let node = nodes.get(m)?;
            let unloaded = |(r, t): &(Requirement, usize)| {
                matches!(r.source, Source::Path(_)) && !index.contains_key(t)
            };
            let dep = crate::Dep {
                source: node.package.clone()?,
                handles: handles_of(m),
                path_unloaded: node.edges.iter().any(unloaded),
                dir: dir_of(nodes, m),
            };
            Some((dep, m))
        })
        .unzip();
    (own, deps, of)
}

/// The E0923 for a dependency whose own files have a diagnostic (decision
/// LK-23): every diagnostic but formatting (E0010), which is not judged
/// across packages (decision LK-34). `at` is the root entry; with none
/// (a package only another dependency's cycle reaches), the package fails
/// with no diagnostic of its own.
fn own_failure(
    report: &Report,
    at: Option<Span>,
    dir: &str,
    identity: &str,
) -> Option<Option<Diagnostic>> {
    let own: Vec<_> = report
        .files
        .iter()
        .flat_map(|f| f.diagnostics.iter().map(move |d| (f, d)))
        .filter(|(_, d)| !d.code.starts_with("format-"))
        .collect();
    let &(f, first) = own.first()?;
    let lc = f.file.line_col(first.span.start);
    let (line, col) = (lc.line, lc.col);
    let count = match own.len() {
        1 => "1 diagnostic".to_string(),
        n => format!("{n} diagnostics"),
    };
    Some(at.map(|at| {
        Diagnostic::error(
            "package-dependency-invalid",
            at,
            format!(
                "dependency `{identity}` does not check: {count}, the first `{}` at \
                 `{dir}/{}:{line}:{col}`; run `agl check` in it",
                first.code,
                f.file.name()
            ),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_are_relative_to_the_root() {
        assert_eq!(locate("/w/app", ".", "deps/billing"), "deps/billing");
        assert_eq!(locate("/w/app", "deps/billing", "../.."), ".");
        assert_eq!(locate("/w/app", "deps/billing", "../ledger"), "deps/ledger");
        assert_eq!(locate("/w/app", ".", "../billing"), "../billing");
        assert_eq!(locate("/w/app", "../billing", "../app"), ".");
        assert_eq!(locate("/w/app", "../billing", "./x/../../c"), "../c");
    }

    fn pkg(manifest: &str) -> PackageSource {
        PackageSource {
            manifest: manifest.as_bytes().to_vec(),
            files: vec![("src/main.agl".into(), b"module b\n".to_vec())],
        }
    }

    #[test]
    fn a_diamond_reads_each_identity_once() {
        let root = pkg(
            "[package]\nname = \"app\"\n[dependencies]\nl = { path = \"l\" }\n\
                        r = { path = \"r\" }\n",
        );
        let mut reads = Vec::new();
        let build = load_build(root, "/w/app", &mut |s, _| {
            reads.push(s.identity());
            let Source::Path(p) = s else { return None };
            let text = match p.as_str() {
                "l" | "r" => {
                    "[package]\nname = \"b\"\n[dependencies]\nbase = { path = \"../base\" }\n"
                }
                _ => "[package]\nname = \"b\"\n",
            };
            Some(Loaded {
                source: s.clone(),
                package: pkg(text),
                hash: None,
            })
        });
        assert_eq!(reads, ["path+l", "path+r", "path+base"]);
        let (on_cycle, cycles, order) = walk(&build.nodes);
        assert!(cycles.is_empty() && !on_cycle.contains(&true));
        assert_eq!(order, [3, 1, 2, 0]);
    }

    /// The build of a root with `[dependencies]` lines `root`, where each
    /// package `p` named in `deps` has those lines.
    fn graph(root: &str, deps: &[(&str, &str)]) -> Build {
        let manifest = |lines: &str| format!("[package]\nname = \"p\"\n[dependencies]\n{lines}");
        load_build(pkg(&manifest(root)), "/w/app", &mut |s, _| {
            let Source::Path(p) = s else { return None };
            let (_, lines) = deps.iter().find(|(d, _)| d == p)?;
            Some(Loaded {
                source: s.clone(),
                package: pkg(&manifest(lines)),
                hash: None,
            })
        })
    }

    #[test]
    fn two_entries_naming_the_root_are_one_cycle() {
        let build = graph("a = { path = \".\" }\nb = { path = \"./\" }\n", &[]);
        let (on_cycle, cycles, _) = walk(&build.nodes);
        assert_eq!(cycles, [vec![0, 0]]);
        assert_eq!(on_cycle, [true]);
        assert_eq!(cycle_entry(&build.nodes, &[0, 0]), Some(0));
    }

    #[test]
    fn two_edges_closing_one_cycle_are_one_cycle() {
        let build = graph(
            "b = { path = \"deps/b\" }\n",
            &[(
                "deps/b",
                "x = { path = \"../..\" }\ny = { path = \"../../.\" }\n",
            )],
        );
        let (on_cycle, cycles, _) = walk(&build.nodes);
        assert_eq!(cycles, [vec![0, 1, 0]]);
        assert_eq!(on_cycle, [true, true]);
        assert_eq!(cycle_entry(&build.nodes, &[0, 1, 0]), Some(0));
    }

    #[test]
    fn a_cycle_among_dependencies_is_reported_at_the_first_entry_reaching_it() {
        // The walk closes b ↔ c at c, but `b` is the first root entry from
        // which the cycle is reached; `a`, naming the root, reaches it only
        // through the root.
        let build = graph(
            "a = { path = \".\" }\nb = { path = \"b\" }\nc = { path = \"c\" }\n",
            &[
                ("b", "c = { path = \"../c\" }\n"),
                ("c", "b = { path = \"../b\" }\n"),
            ],
        );
        let (on_cycle, cycles, _) = walk(&build.nodes);
        assert_eq!(cycles.len(), 2);
        assert_eq!(on_cycle, [true, true, true]);
        let among = cycles.iter().find(|c| !c.contains(&0));
        assert_eq!(among.and_then(|c| cycle_entry(&build.nodes, c)), Some(1));
    }

    #[test]
    fn a_failure_with_no_root_entry_has_no_diagnostic() {
        let file = SourceFile::new("src/main.agl", "module b\nlet x = 1\n");
        let mut report = Report::default();
        report.files.push(crate::FileReport {
            file,
            diagnostics: vec![Diagnostic::error(
                "name-binding-unused",
                Span::new(9, 10),
                "x",
            )],
        });
        assert!(matches!(
            own_failure(&report, None, "b", "path+b"),
            Some(None)
        ));
        assert!(matches!(
            own_failure(&report, Some(Span::new(0, 1)), "b", "path+b"),
            Some(Some(_))
        ));
        assert!(own_failure(&Report::default(), None, "b", "path+b").is_none());
    }

    #[test]
    fn an_empty_path_names_nothing() {
        let build = graph("a = { path = \"\" }\n", &[]);
        assert_eq!(build.nodes.len(), 1);
    }
}
