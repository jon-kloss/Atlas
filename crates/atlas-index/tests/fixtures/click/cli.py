import click as cli
from click import command as action

@cli.group("tool")
def root():
    pass

@root.group()
def user_group():
    pass

@user_group.command(
    name="create"
)
@cli.option("--email")
def create_user(email):
    pass

user_group.add_command(create_user, name="add")

@action
def show_version_cmd():
    pass

def create():
    pass

@other.command("fake")
def unrelated():
    pass

@cli.command(name=lookup())
def dynamic():
    pass

user_group.add_command(create, "fake")
another = user_group = other

@user_group.command()
def ghost():
    pass

root.add_command(show_version_cmd)
root.add_command(show_version_cmd)
