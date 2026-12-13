"""A package `__init__.py`: re-exports by import."""
from .core import Engine, run as _run
from .errors import *
from . import errors as errs
import pkg.core
__all__ = ["Engine", "run"]
run = _run
