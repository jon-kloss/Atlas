import flat.a as fa
import flat.a
import os.path
from flat import pub_a
from third_party import thing as t


def f():
    from lib.util import helper

    helper(None)
    pub_a()
    fa.hidden_a()
    flat.a.pub_a()
    os.path.join("a", "b")
    t()
    print(len("x"))


def g():
    helper(None)
