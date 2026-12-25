"""Prints the names and tickers of all US funds and companies as JSON.

Usage: EDGAR_IDENTITY=<contact> python sec_names.py

They come from two lists that the SEC publishes: one of funds, with each of
their share classes, and one of companies. EdgarTools keeps copies of both for a
while, so most runs download nothing.
"""

import csv
import io
import re

from sec_common import answer, text

SITE = "https://www.sec.gov"
FUNDS_PAGE = SITE + "/about/opendatasetsshtmlinvestment_company"
FUNDS_LINK = re.compile(r'href="([^"]*investment-company-series-class-(\d{4})\.csv)"')
COMPANIES = SITE + "/files/company_tickers_exchange.json"
# Trusts such as SPY and GLD are in the list of companies.
FUND_NAME = re.compile(r"\bETF\b|\bETN\b|^(SPDR|ISHARES|PROSHARES|GRAYSCALE) ", re.I)


def fund_name(series, share_class):
    """The name of a fund with that of its share class, but nothing twice."""
    if share_class.lower() in series.lower():
        return series
    if series.lower() in share_class.lower():
        return share_class
    return f"{series} {share_class}"


def names():
    """One row for each ticker."""
    from edgar.httprequests import get_with_retry

    links = FUNDS_LINK.findall(get_with_retry(FUNDS_PAGE).text)
    if not links:
        raise LookupError("the SEC's list of funds has moved")
    path, _ = max(links, key=lambda link: link[1])
    rows = {}
    for row in csv.DictReader(io.StringIO(get_with_retry(SITE + path).text)):
        ticker = text(row["Class Ticker"]).upper()
        if ticker:
            # Mutual funds have five letters, of which the last is an X.
            kind = "Mutual Fund" if len(ticker) == 5 and ticker.endswith("X") else "ETF"
            name = fund_name(text(row["Series Name"]), text(row["Class Name"]))
            rows.setdefault(ticker, [ticker, name, kind])

    companies = get_with_retry(COMPANIES).json()
    name_at, ticker_at = (companies["fields"].index(field) for field in ("name", "ticker"))
    for row in companies["data"]:
        ticker, name = text(row[ticker_at]).upper(), text(row[name_at])
        if ticker:
            rows.setdefault(ticker, [ticker, name, "ETF" if FUND_NAME.search(name) else "Equity"])
    return {"columns": ["ticker", "name", "kind"], "rows": list(rows.values())}


if __name__ == "__main__":
    answer("names", names)
