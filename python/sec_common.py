"""What the scripts that read SEC data share: how they answer the app."""

import json
import sys


def text(value):
    """A value as text for a table. Empty if there is none, which pandas and the
    filings write in many ways."""
    found = " ".join(str(value).split())
    return "" if found in ("None", "nan", "NaN", "<NA>", "NaT", "N/A") else found


def decimal(value, places=4):
    """A number as text, without zeros at the end. Empty if there is none."""
    value = text(value)
    if not value:
        return ""
    short = f"{float(value):.{places}f}"
    return short.rstrip("0").rstrip(".") if "." in short else short


def answer(name, function, *arguments):
    """Prints {name: result}, or {"error": message}, as JSON for the app."""
    try:
        result = {name: function(*arguments)}
    except Exception as error:  # the app shows it, whatever it is
        message = str(error).strip() or type(error).__name__
        result = {"error": message.splitlines()[0][:200]}
    json.dump(result, sys.stdout)
