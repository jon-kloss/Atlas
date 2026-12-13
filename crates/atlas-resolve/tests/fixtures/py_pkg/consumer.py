import lib
import lib.nspkg.thing
from lib import Engine, make_engine, VERSION
from lib.nspkg import thing as th
from lib.sub import deep_fn
from flat import pub_a, hidden_a
from cycle_a import X
from common import shared_root
from json import dumps
import missing_mod.sub


class Special(Engine):
    def go(self):
        self.helper()
        Engine.run(self)
        return lib.make_engine()

    def helper(self):
        return 1


def main():
    e = make_engine()
    e.run()
    deep_fn()
    pub_a()
    hidden_a()
    th.thing()
    lib.nspkg.thing.thing()
    shared_root()
    dumps({})
    return Special()
