//! Where each node and each local of a file come from: the node above a
//! node, and the node that binds a name. Built once a pass that reads the
//! finished walk asks.

use super::Walk;
use agl_syntax::WalkEvent;
use std::collections::HashMap;
use std::rc::Rc;

/// The node above each node, and the node that binds each local.
#[derive(Default)]
pub(super) struct Origins {
    parents: Vec<Option<u32>>,
    pub(super) binders: HashMap<usize, u32>,
}

impl Origins {
    pub(super) fn parent(&self, n: u32) -> Option<u32> {
        self.parents.get(n as usize).copied()?
    }

    /// The node that binds local `id`.
    pub(super) fn binder(&self, id: usize) -> Option<u32> {
        self.binders.get(&id).copied()
    }
}

impl Walk<'_, '_> {
    /// The file's [`Origins`], built once.
    pub(super) fn origins(&self) -> &Rc<Origins> {
        self.origins.get_or_init(|| {
            let tree = self.ast.tree();
            let mut parents = vec![None; tree.len()];
            let mut open: Vec<u32> = Vec::new();
            for ev in tree.preorder() {
                match ev {
                    WalkEvent::Enter(n) => {
                        if let Some(p) = parents.get_mut(n as usize) {
                            *p = open.last().copied();
                        }
                        open.push(n);
                    }
                    WalkEvent::Leave(_) => {
                        open.pop();
                    }
                    WalkEvent::Token(_) => {}
                }
            }
            Rc::new(Origins {
                parents,
                binders: self.res.binds.iter().map(|(&n, &id)| (id, n)).collect(),
            })
        })
    }
}
