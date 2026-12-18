from mutable_list import ListMixin
from helpers import fill, forward


def typed(x: ListMixin):
    x.extend([4])


def imported(x):
    x.insert(0, 5)


fill([])
forward(ListMixin())
typed(ListMixin())
imported(ListMixin())
