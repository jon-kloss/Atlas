mod both;
mod cmd;

fn main() {
    cmd::go();
    tl::t();
    // The binary sees its package's library by name (#496): Likely.
    let tool = make_tool();
    tool.run_tool();
}
