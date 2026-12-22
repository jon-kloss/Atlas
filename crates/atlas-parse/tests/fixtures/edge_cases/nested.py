@decorator
def read(value):
    if value is None:
        raise ValueError("missing")
    def inner(value):
        if value == "":
            return False
        if not 0 <= len(value) < 9:
            raise ValueError("length")
        return True
    if "ø" == value:
        raise ValueError("reserved")
    if feature_enabled("small"):
        return inner(value)
    if value == DISABLED:
        raise ValueError("disabled")
    return value  # final
