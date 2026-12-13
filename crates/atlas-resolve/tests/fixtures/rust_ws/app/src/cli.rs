use shapes_lib::prelude::*;

pub fn run() {
    let c = Circle::new(2.0);
    let _ = c.area();
    helper_local();
    inline_mod::f();
}

fn helper_local() {}

mod inline_mod {
    pub fn f() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t() {
        run();
    }
}
