from common import shared_src


class Engine:
    def run(self):
        self.step()
        return shared_src()

    def step(self):
        return 1


def make_engine():
    return Engine()
