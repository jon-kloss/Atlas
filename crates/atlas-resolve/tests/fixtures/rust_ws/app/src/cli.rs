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

// Macro arguments and `macro_rules!` bodies are read as written (#390).
macro_rules! report {
    ($e:expr) => {
        $crate::cli::in_macro_rules($e)
    };
}

pub fn in_macros() {
    println!("{}", from_format_args());
    assert!(Circle::new(1.0).area() > 0.0);
    report!(1);
}

fn from_format_args() -> u32 {
    1
}

pub fn in_macro_rules(_: u32) {}
