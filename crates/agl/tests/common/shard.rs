//! A suite over many cases, split into tests that nextest runs side by
//! side. Threads inside one test would do the same work, but the runner
//! would not know of them and would start other tests beside them.

/// One part of a suite: every `of`th case, from case `n`.
#[derive(Clone, Copy)]
pub struct Shard {
    pub n: usize,
    pub of: usize,
}

impl Shard {
    /// This part of `cases`. Give every shard the same sorted list, so that
    /// together they run each case once.
    pub fn take<T>(self, cases: Vec<T>) -> Vec<T> {
        let mine = cases.into_iter().skip(self.n).step_by(self.of);
        mine.collect()
    }
}

/// `shards!(run: a b c)` makes the tests `a`, `b` and `c`, each calling
/// `run` with its own [`Shard`]. The number of shards is the number of
/// names, so a name added or taken away leaves no case out.
macro_rules! shards {
    ($run:ident: $($name:ident)+) => {
        const SHARDS: &[&str] = &[$(stringify!($name)),+];
        $(
            #[test]
            fn $name() {
                let n = SHARDS.iter().position(|s| *s == stringify!($name));
                $run(Shard { n: n.unwrap(), of: SHARDS.len() });
            }
        )+
    };
}
pub(crate) use shards;
