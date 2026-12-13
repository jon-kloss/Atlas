//! Chained calls (bug #386): each function is one case.

use crate::shapes::Area;

pub struct Walk;

/// A builder whose methods return `&mut Self`, `Self` or `Result`.
pub struct Builder;

impl Builder {
    pub fn new() -> Builder {
        Builder
    }
    pub fn depth(&mut self, d: usize) -> &mut Self {
        let _ = d;
        self
    }
    pub fn follow(&mut self, yes: bool) -> &mut Builder {
        let _ = yes;
        self
    }
    pub fn threads(&mut self, n: usize) -> &mut Self {
        let _ = n;
        self
    }
    pub fn hidden(self, yes: bool) -> Self {
        let _ = yes;
        self
    }
    pub fn build(&self) -> Walk {
        Walk
    }
    pub fn check(&self) -> Result<Walk, String> {
        Ok(Walk)
    }
    pub fn maybe(&self) -> Option<Walk> {
        None
    }
    pub fn shape(&self) -> Box<dyn Area> {
        unimplemented!()
    }
    pub fn count(&self) -> usize {
        0
    }
}

impl Walk {
    pub fn run(&self) -> usize {
        0
    }
}

/// Each link through the return type of the one before.
pub fn chain_on_local() -> usize {
    let mut b = Builder::new();
    b.depth(1).follow(true).threads(2);
    b.build().run()
}

/// From a path call: `Builder::new()` returns `Builder`.
pub fn chain_from_path() -> usize {
    Builder::new().hidden(true).build().run()
}

/// `?` takes the `Ok` type of a declared `Result`.
pub fn chain_through_try(b: &Builder) -> Result<usize, String> {
    Ok(b.check()?.run())
}

/// Without `?` the value is an `Option`: a method on it is not followed.
pub fn chain_on_option(b: &Builder) -> usize {
    b.maybe().map(|w| w.run()).unwrap_or(0)
}

/// A return type that is a trait: the trait method, and implementations.
pub fn chain_through_trait(b: &Builder) -> f64 {
    b.shape().area()
}

/// A return type outside the workspace stops the chain.
pub fn chain_on_outside(b: &Builder) -> usize {
    b.count().pow(2)
}

/// Longer than the qualifier cap as written, short once the arguments are
/// left out.
pub fn long_chain() -> usize {
    let mut b = Builder::new();
    b.depth(1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1)
        .follow(true && true && true && true && true && true && true && true && true)
        .threads(2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2 + 2)
        .depth(3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3 + 3)
        .follow(false || false || false || false || false || false || false)
        .threads(4);
    b.build().run()
}

/// A type whose method name is unique in the workspace.
pub struct Args;

impl Args {
    pub fn jobs(&self) -> usize {
        1
    }

    /// `b`'s type is not known: `b.jobs()` matching only `Args::jobs`, a
    /// method of the type it sits in, is Possible, not Likely.
    pub fn untyped_receiver(&self) -> usize {
        let b = make();
        b.jobs()
    }

    /// `self.jobs()` is Resolved.
    pub fn self_receiver(&self) -> usize {
        self.jobs()
    }
}

/// Outside the type, the same untyped call stays Likely.
pub fn untyped_elsewhere() -> usize {
    let b = make();
    b.jobs()
}

fn make() -> Walk {
    Walk
}
