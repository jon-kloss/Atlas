from typing import overload

VERSION: str

def f(a: int) -> int: ...

class K:
    def m(self) -> None: ...
    @overload
    def o(self, a: int) -> int: ...
    @overload
    def o(self, a: str) -> str: ...

__version__ = "1"
