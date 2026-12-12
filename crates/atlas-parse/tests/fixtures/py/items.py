"""Module docstring."""
import os
from typing import TYPE_CHECKING

MAX_RETRIES = 3
_CACHE: dict = {}
DEFAULT_NAME: str = "x"
lower_case = 1
Mixed_Case = 2
A = B = 5
NO_VALUE: int


def public(a, b=1):
    return a


def _private():
    def inner():
        pass
    return inner


async def fetch(url):
    await url


@decorator
@other(1)
def decorated(x):
    return x


@dataclass
class Point:
    x: int = 0
    LIMIT = 10

    def __init__(self, x):
        self.x = x

    def method(self):
        def helper():
            pass
        return helper

    def _hidden(self):
        pass

    @property
    def prop(self):
        return 1

    @staticmethod
    async def make():
        pass

    class Nested:
        def deep(self):
            pass

    if TYPE_CHECKING:
        def conditional(self):
            pass


if TYPE_CHECKING:
    def maybe(x): ...
else:
    def maybe(x):
        return x

try:
    from fast import impl
except ImportError:
    def impl():
        pass


def test_top():
    pass


def test_in_function():
    def test_nested():
        pass
    return test_nested


class TestThings:
    def test_one(self):
        pass

    def helper(self):
        pass

    class Inner:
        def test_two(self):
            pass


class Plain(unittest.TestCase):
    def test_case(self):
        pass

    def setUp(self):
        pass
