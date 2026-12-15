mod both;

pub fn t() {}

// The library sees no item of its package's binary (#496): no edge.
pub fn calls_into_the_binary() {
    cmd_only();
}

pub struct Tool;

impl Tool {
    pub fn run_tool(&self) {}
}
