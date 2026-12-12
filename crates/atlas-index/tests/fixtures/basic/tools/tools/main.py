"""Command line entry."""


class Runner:
    def run(self, args):
        return len(args)


def main():
    return Runner().run([])
