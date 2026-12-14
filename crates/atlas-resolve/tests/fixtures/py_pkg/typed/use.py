from typing import Optional

from typed import site
from typed.registry import counter
from typed.ext import to_json
from typed.models import Cache, Model, Store


def f(m: Model, s: Optional[Store]) -> None:
    m.process()
    s.put()
    site.register()
    Model.objects.all_items()
    Model.build().process()
    Cache().get()
    c = Cache()
    c.get()
    to_json({})


def g():
    counter.register()
