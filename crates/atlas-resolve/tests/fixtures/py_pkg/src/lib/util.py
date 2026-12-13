from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from .core import Engine


def helper(e: Engine):
    return e.run()


def other():
    return helper
