//! Module constants (DOC-SPEC 5; design 713). `agl-interp` evaluates each
//! constant before `main` and keeps the value; one that fails there is
//! evaluated again where it is first read, and reports from there. The
//! checker rules out a trap, so evaluating on first read gives the same
//! output: `@c<id>` evaluates `@ci<id>` once, keeps the value in a
//! global, and returns it. A read is a place read: its owning position
//! retains it (BK-15). Glue, so it pushes no call site.

use super::{Fn, Module, R, V, no};
use agl_ir::{Func, Program, ValTy};

/// Each constant of `prog` as a function of no parameters, or `None`
/// when lowering did not type it.
pub(super) fn funcs(prog: &Program) -> Vec<Option<Func>> {
    prog.consts
        .iter()
        .map(|c| {
            c.types.as_ref().map(|t| Func {
                name: c.name.clone(),
                loc: c.loc,
                params: Vec::new(),
                slots: c.slots,
                body: c.body.clone(),
                unsupported: None,
                contract: None,
                types: Some(t.clone()),
            })
        })
        .collect()
}

impl Module<'_> {
    /// The type of constant `id`.
    pub(super) fn const_ty(&self, id: u32) -> R<ValTy> {
        match self.consts.get(id as usize) {
            Some(Some(f)) => match &f.types {
                Some(t) => Ok(t.ret.clone()),
                None => no("a constant lowering does not type", None),
            },
            _ => no("a constant lowering does not type", None),
        }
    }

    /// The initializer `@ci<id>` and reader `@c<id>` of constant `id`.
    pub(super) fn konst(&mut self, id: u32) -> R<String> {
        let consts = self.consts;
        let Some(Some(f)) = consts.get(id as usize) else {
            return no("a constant lowering does not type", None);
        };
        let ty = self.const_ty(id)?;
        let rl = self.lty(&ty)?;
        let main = self.prog.main.map_or(0, |m| m.func);
        let mut me = Fn::new(self, main, f)?;
        me.konst = Some(id);
        // Its lambdas are not looked up under any function's.
        me.owner = u32::MAX;
        let init = me.emit().map_err(|e| super::located(e, f.loc))?;
        Ok(format!(
            "{init}@cv{id} = internal global {rl} zeroinitializer\n@cd{id} = internal global i1 false\n\
define private {rl} @c{id}() #0 {{\nentry:\n  %d = load i1, ptr @cd{id}\n  br i1 %d, label %done, label %init\n\
init:\n  %v = call {rl} @ci{id}()\n  store {rl} %v, ptr @cv{id}\n  store i1 true, ptr @cd{id}\n  br label %done\n\
done:\n  %r = load {rl}, ptr @cv{id}\n  ret {rl} %r\n}}\n\n"
        ))
    }
}

impl Fn<'_, '_> {
    /// A read of constant `id`, its value not yet retained.
    pub(super) fn read_const(&mut self, id: u32) -> R<V> {
        let ty = self.m.const_ty(id)?;
        if self.m.const_seen.insert(id) {
            self.m.const_queue.push(id);
        }
        let rl = self.lty(&ty)?;
        let r = self.t();
        self.call_eh(Some(&r), &format!("{rl} @c{id}()"), &[])?;
        Ok(V { op: r, ty })
    }
}
