"""What can go wrong."""


class RefusedData(Exception):
    """Data that is damaged, contradicts what is stored, or is out of bounds."""
