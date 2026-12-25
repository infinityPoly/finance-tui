"""Searches 13F filings and prints them as JSON.

Usage: EDGAR_IDENTITY=<contact> python sec_13f.py <command> <argument>

- search <text>: firms with a name like this, and firms that lately reported
  holding a security with this ticker or name.
- holdings <CIK>: what a firm holds, and what changed since the last quarter.

Firms that manage over 100 million dollars must report their US stocks on form
13F within 45 days of the end of each quarter. It leaves out bonds, cash, most
foreign shares, and bets against a stock other than through options.
"""

import re
import sys
import time
from datetime import date, timedelta

from sec_common import answer, decimal, text

SEARCH = "https://efts.sec.gov/LATEST/search-index"
# Funds that are missing in EdgarTools' list are known by their descriptions.
FUND = re.compile(r"\bETF\b|\bTR UNIT\b|\bUNIT SER\b|\bSHS BEN INT\b|\bISHARES\b|\bSPDR\b", re.I)


def search(**parameters):
    """Asks the SEC's full-text search, for 13F reports only. It fails now and
    then for no reason, so this tries three times."""
    from edgar.httprequests import get_with_retry

    for attempt in range(3):
        time.sleep(attempt)
        found = get_with_retry(SEARCH, params={"q": "", "forms": "13F-HR", **parameters}).json()
        if "hits" in found:
            return found
    raise LookupError("the SEC's search does not work right now; try again later")


def last_reports():
    """The first day on which firms could file their last reports: after the
    newest quarter for which the 45 days they have are over."""
    day = date.today() - timedelta(days=46)
    return date(day.year, (day.month - 1) // 3 * 3 + 1, 1)


def firm(label, place=""):
    """A firm from a text such as "CITADEL ADVISORS LLC  (CIK 0001423053)"."""
    match = re.fullmatch(r"(.*?)\s*(?:\([^()]*\)\s*)?\(CIK (\d+)\)", label)
    return {"cik": match[2].lstrip("0"), "name": match[1], "place": place} if match else None


def by_name(name):
    """Firms by name, those with the most reports first."""
    found = search(entityName=name)
    places = {}
    for hit in found["hits"]["hits"]:
        source = hit["_source"]
        for cik, place in zip(source.get("ciks", []), source.get("biz_locations", [])):
            places[cik.lstrip("0")] = place or ""
    labels = found.get("aggregations", {}).get("entity_filter", {}).get("buckets", [])
    result = [item for item in (firm(label["key"]) for label in labels) if item]
    return [{**item, "place": places.get(item["cik"], ""), "holds": False} for item in result]


def by_holding(holding):
    """Firms that reported a holding, by ticker or by the company's name. The
    SEC does not sort them by the size of the holding."""
    from edgar.reference.tickers import cusip_ticker_mapping

    # Reports give each security's CUSIP number, but no tickers.
    known = cusip_ticker_mapping()
    numbers = list(known.index[known["Ticker"] == holding.upper()])[:3]
    words = " ".join(re.sub(r'["\\]', " ", holding).split())
    query = " OR ".join(f'"{number}"' for number in numbers) or f'"{words}"'
    dates = {"startdt": last_reports().isoformat(), "enddt": date.today().isoformat()}
    found = search(q=query, dateRange="custom", **dates)
    result = []
    for hit in found["hits"]["hits"]:
        source = hit["_source"]
        places = source.get("biz_locations") or [""]
        item = firm((source.get("display_names") or [""])[0], places[0] or "")
        if item:
            result.append({**item, "holds": True})
    return result


def firms(words):
    """Both searches. Each firm is there once, even if it had other names."""
    words = words.replace("*", " ").strip()  # the SEC's search does not know it
    by_cik = {}
    for item in by_name(words) + by_holding(words):
        by_cik.setdefault(item["cik"], item)
    return list(by_cik.values())


def positions(filings):
    """A firm's positions at the end of a quarter, by security. Later filings
    may replace the first one or add to it."""
    result = {}
    for filing in sorted(filings, key=lambda f: (f.filing_date, f.accession_no)):
        report = filing.obj()
        if report is None or not report.has_infotable():
            continue
        if not (report.is_amendment and "NEW" in (report.amendment_type or "").upper()):
            result = {}
        for row in report.holdings.itertuples():
            kind = text(row.PutCall) or ("Bonds" if text(row.Type) == "Principal" else "Shares")
            key = (text(row.Cusip), kind)
            old = result.get(key)
            result[key] = {
                "name": text(row.Issuer),
                "class": text(row.Class),
                "ticker": text(row.Ticker),
                "kind": kind,
                "value": float(row.Value) + (old["value"] if old else 0),
                "shares": float(row.SharesPrnAmount) + (old["shares"] if old else 0),
            }
    return result


def holdings(cik):
    """A firm's last report, compared with the one of the quarter before."""
    from edgar import Company
    from edgar.funds.data import is_fund_ticker

    company = Company(int(cik))
    quarters = {}
    for filing in company.get_filings(form=["13F-HR", "13F-HR/A"]):
        quarters.setdefault(str(filing.report_date), []).append(filing)
    if not quarters:
        raise LookupError(f"{company.name} has not reported any holdings on form 13F")
    ends = sorted(quarters, reverse=True)[:2]
    now = positions(quarters[ends[0]])
    if not now:
        raise LookupError(f"the holdings of {company.name} for {ends[0]} could not be read")
    before = positions(quarters[ends[1]]) if len(ends) > 1 else {}

    def change(key):
        """By how many percent the number of shares changed, or "new"."""
        if not before:
            return ""
        if key not in before or not before[key]["shares"]:
            return "new"
        return decimal((now[key]["shares"] / before[key]["shares"] - 1) * 100, 2)

    total = sum(p["value"] for p in now.values())
    rows = []
    for key, p in sorted(now.items(), key=lambda item: -item[1]["value"]):
        percent = decimal(p["value"] / total * 100 if total else 0)
        rows.append([p["name"], p["ticker"], percent, decimal(p["value"], 0), decimal(p["shares"], 0), change(key)])
        rows[-1] += [p["kind"], p["class"]]
    sold = [(key, p) for key, p in before.items() if key not in now]
    for _, p in sorted(sold, key=lambda item: -item[1]["value"]):
        rows.append([p["name"], p["ticker"], "0", "0", "0", "sold", p["kind"], p["class"]])
    for row in rows:
        is_fund = FUND.search(f"{row[0]} {row[-1]}") or (row[1] and is_fund_ticker(row[1]))
        row.append("ETF" if is_fund else "Equity")

    old_total = sum(p["value"] for p in before.values())
    filed = max(str(f.filing_date) for f in quarters[ends[0]])
    top_ten = sum(sorted((p["value"] for p in now.values()), reverse=True)[:10])
    facts = [
        ["name", company.name],
        ["report_date", ends[0]],
        ["filed", filed],
        ["total_value", decimal(total, 0)],
        ["previous_total_value", decimal(old_total, 0) if before else ""],
        ["positions", str(len(now))],
        ["new_positions", str(sum(key not in before for key in now)) if before else ""],
        ["sold_positions", str(len(sold)) if before else ""],
        ["top_ten_pct", decimal(top_ten / total * 100, 2) if total else ""],
    ]
    return {
        "facts": {"columns": ["field", "value"], "rows": [fact for fact in facts if fact[1]]},
        "holdings": {
            "columns": ["name", "ticker", "percent", "value", "shares", "change", "type", "class", "security"],
            "rows": rows,
        },
    }


if __name__ == "__main__":
    commands = {"search": ("found", firms), "holdings": ("firm", holdings)}
    answer(*commands[sys.argv[1]], sys.argv[2])
