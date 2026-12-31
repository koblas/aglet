//! Module constants (DOC-SPEC 5; design 713). `agl-interp` evaluates each
//! constant before `main` and keeps the value; one that fails there is
//! evaluated again where it is first read, and reports from there. The
//! checker rules out a trap, so evaluating on first read gives the same
//! output: `@c<id>` evaluates `@ci<id>` once, keeps the value in a
//! global, and returns it. Meanwhile the `Map`s and `Set`s it makes take
//! the seed of constants, so that a constant is the same in every run; the
//! seed that was comes back on unwinding too (design 962). Its calls count
//! from zero, not from the depth of its first reader, whose count comes
//! back the same way (BK-132). A read is a place read: its owning position
//! retains it (BK-15). Glue, so it pushes no call site.
//!
//! Any task may be the first to read one, and others read it with no order
//! between them. So the value is stored and marked as one that crosses
//! tasks (GT-7) before `agl_rt_const_close` stores 1, for *made*, in the
//! flag `@cd<id>`, releasing, and the flag is loaded acquiring (design 940,
//! PR 4). `agl_rt_const_open` says which reader makes it (design 997).

use super::helper::Helper;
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
    /// Only the first read runs the initializer, so that path is `cold` (BK-144).
    pub(super) fn konst(&mut self, id: u32) -> R<String> {
        let consts = self.consts;
        let Some(Some(f)) = consts.get(id as usize) else {
            return no("a constant lowering does not type", None);
        };
        let ty = self.const_ty(id)?;
        let rl = self.lty(&ty)?;
        let mut me = Fn::new(self, self.anchor, f)?;
        me.konst = Some(id);
        // Its lambdas are its own, not any function's.
        me.owner = super::closure::const_owner(id);
        let init = me.emit().map_err(|e| super::located(e, f.loc))?;
        let mark = if self.counted(&ty) {
            let rel = self.helper(Helper::Release, &ty);
            format!("  call void @agl_rt_mark_into(ptr @cv{id}, ptr {rel})\n")
        } else {
            String::new()
        };
        Ok(format!(
            "{init}@cv{id} = internal global {rl} zeroinitializer\n@cd{id} = internal global i8 0\n\
define private {rl} @c{id}() #0 personality ptr @agl_rt_personality {{\nentry:\n  br label %look\n\
look:\n  %f = load atomic i8, ptr @cd{id} acquire, align 1\n  \
%d = icmp eq i8 %f, 1\n  br i1 %d, label %done, label %open\n\
open:\n  %s = call ptr @agl_rt_const_open(ptr @cd{id}) cold\n  \
%n = icmp eq ptr %s, null\n  br i1 %n, label %look, label %init\n\
init:\n  %v = invoke {rl} @ci{id}() to label %made unwind label %thrown\n\
thrown:\n  %e = landingpad {{ ptr, i32 }} cleanup\n  \
call void @agl_rt_const_close(ptr %s, ptr @cd{id}, i1 zeroext false)\n  resume {{ ptr, i32 }} %e\n\
made:\n  store {rl} %v, ptr @cv{id}\n{mark}  \
call void @agl_rt_const_close(ptr %s, ptr @cd{id}, i1 zeroext true)\n  br label %done\n\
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
