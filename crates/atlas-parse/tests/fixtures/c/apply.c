#include "ops.h"
static int helper(int n) { return n + 1; }
int apply(Callback cb, int x) {
    return (*cb)(helper(x));
}
