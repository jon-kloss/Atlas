import external


class Manager:
    def all_items(self):
        return []


class Cache:
    def get(self):
        return 1


class Other:
    def get(self):
        return 2


class Store:
    def put(self):
        return 3


class Base:
    def save(self):
        return 4

    def shared(self):
        return 5


class Mixin:
    def shared(self):
        return 6


class Model(Mixin, Base):
    objects = Manager()

    def __init__(self, store: "Store"):
        self.store = store
        self.cache = Cache()

    def process(self):
        self.save()
        self.shared()
        self.cache.get()
        self.store.put()

    @classmethod
    def build(cls) -> "Model":
        cls.make()
        return cls(Store())

    @classmethod
    def make(cls):
        return None

    @staticmethod
    def util(x):
        x.save()


class Child(Model):
    def save(self):
        super().save()


class Ext(external.Thing, Base):
    def go(self):
        self.save()


def branches(flag):
    if flag:
        c = Cache()
    else:
        c = make()
    c.get()


def shadowed(factory):
    Cache = factory()
    c = Cache()
    c.get()


def make():
    return None
