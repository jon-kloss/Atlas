#include "ops.h"
static int helper(int n) { return n - 1; }
int invoke(struct Ops *ops, int x) {
    int (*fp)(int) = helper;
    return apply(fp, x)
        + ops->run(x)
        + fp(x);
}
