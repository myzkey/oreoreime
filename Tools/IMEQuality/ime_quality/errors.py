"""What can go wrong, and the exit code that says so."""


class QualityError(Exception):
    exit_code = 3


class RefusedData(QualityError):
    """Data that is damaged, contradicts what is stored, or is out of bounds."""


class UnsafePath(QualityError):
    """A place that may hold personal data, or where nothing should be written."""
    exit_code = 4


class WrongVersion(QualityError):
    """Not one of our databases, or one that this version does not know."""
    exit_code = 5
