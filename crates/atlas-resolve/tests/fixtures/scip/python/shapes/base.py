import math


class Shape:
    def area(self) -> float:
        raise NotImplementedError


class Circle(Shape):
    def __init__(self, radius: float) -> None:
        self.radius = radius

    def area(self) -> float:
        return math.pi * self.radius * self.radius


def describe(shape: Shape) -> str:
    return f"{type(shape).__name__}: {shape.area():.2f}"
