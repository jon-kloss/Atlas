# A greeter.
import os

class Greeter:
    def greet(self, name: str) -> str:
        """Say hi."""
        return f"Hello, {name} 😀" if name else 'none'

x = 42
