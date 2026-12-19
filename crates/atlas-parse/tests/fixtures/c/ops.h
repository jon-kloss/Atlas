#ifndef OPS_H
#define OPS_H
#include <stddef.h>
typedef int (*Callback)(int);
struct Ops { Callback run; };
int apply(Callback cb, int x);
#endif
