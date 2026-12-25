"""Prints what the SEC has on an ETF or mutual fund as JSON.

Usage: EDGAR_IDENTITY=<contact> python sec_etf.py <symbol>

It takes three kinds of filings:
- N-PORT, each quarter: all holdings, and how they react to interest rates.
- 497K, each year: the summary prospectus with fees, goal and strategy.
- N-CEN, each year: how the fund works, such as who can create its shares.

Trusts that hold gold, currencies or bitcoin are not funds under the same law,
and file none of these.
"""

import re
import sys
from datetime import date

from sec_common import answer, decimal, text

ASSETS = {
    "EC": "Common stocks",
    "EP": "Preferred stocks",
    "DBT": "Bonds",
    "ABS-MBS": "Mortgage-backed securities",
    "ABS-APCP": "Asset-backed commercial paper",
    "ABS-CBDO": "Collateralized debt",
    "ABS-O": "Other asset-backed securities",
    "STIV": "Cash and money market funds",
    "RA": "Repurchase agreements",
    "LON": "Loans",
    "SN": "Structured notes",
    "RE": "Real estate",
    "COMM": "Commodities",
    "DE": "Equity derivatives",
    "DIR": "Interest rate derivatives",
    "DFE": "Currency derivatives",
    "DCR": "Credit derivatives",
    "DCO": "Commodity derivatives",
    "DO": "Other derivatives",
}
EXCHANGES = {
    "ARCX": "NYSE Arca",
    "XNAS": "Nasdaq",
    "XNYS": "NYSE",
    "XCBO": "Cboe",
    "BATS": "Cboe BZX",
    "XASE": "NYSE American",
}
ISSUERS = {
    "CORP": "Companies",
    "UST": "US Treasury",
    "USGA": "US government agencies",
    "USGSE": "US government-sponsored companies",
    "MUN": "US states and cities",
    "NUSS": "Other governments",
    "PF": "Private funds",
    "RF": "Other funds",
}
# Bonds by the years until they are paid back: up to this many, and the name.
MATURITIES = [
    (1, "Under 1 year"),
    (3, "1 to 3 years"),
    (5, "3 to 5 years"),
    (10, "5 to 10 years"),
    (20, "10 to 20 years"),
    (1000, "Over 20 years"),
]


# Titles of these parts in a prospectus. JPMorgan, for one, asks questions.
OBJECTIVE = "Investment Objectives?|goal of the Fund"
STRATEGY = "(?:Principal|main) Investment Strateg(?:y|ies)|Investments and Portfolio Turnover"


def name_of(code, names):
    """The readable name of a code. Funds may also write a description."""
    code = text(code)
    return names.get(code) or ("Other" if code.upper() in ("", "OTHER") else code)


def years_until(day, start):
    """Years from the date of the report to another date, or None."""
    return max((day.date() - start).days / 365.25, 0) if text(day) else None


def average(values):
    """The average of (value, weight) pairs, or None without any."""
    weight = sum(w for _, w in values)
    return sum(v * w for v, w in values) / weight if weight > 0 else None


def add_up(pairs):
    """Adds up the numbers with the same name, and puts the largest first."""
    totals = {}
    for name, number in pairs:
        totals[name] = totals.get(name, 0) + number
    return sorted(totals.items(), key=lambda item: -item[1])


def portfolio(report, day):
    """The holdings, what they consist of, and figures worked out from them."""
    holdings = []
    for row in report.investment_data().itertuples():
        percent = float(row.pct_value or 0)
        # Bonds of one issuer differ in the title only.
        is_stock = text(row.asset_category) == "EC"
        names = [text(row.name), text(row.title)]
        name = next((n for n in (names if is_stock else names[::-1]) if n), "Unnamed")
        if row.is_derivative and text(row.counterparty):
            name += f" ({text(row.counterparty)})"
        kind, issuer = name_of(row.asset_category, ASSETS), name_of(row.issuer_category, ISSUERS)
        if kind == "Other" and issuer == ISSUERS["RF"]:
            kind = issuer  # such as another ETF
        is_debt = text(row.asset_category) in ("DBT", "ABS-MBS", "ABS-CBDO", "ABS-O", "SN", "LON")
        holdings.append(
            {
                "name": name,
                "ticker": text(row.ticker),
                "type": kind,
                "issuer": issuer,
                "country": text(row.investment_country) or "Unknown",
                "percent": percent,
                "value": float(row.value_usd or 0),
                "years": years_until(row.maturity_date, day) if is_debt else None,
                "coupon": float(text(row.annualized_rate) or "nan") if is_debt else None,
                "maturity": text(row.maturity_date)[:10],
                "notional": abs(float(text(row.notional_amount) or 0)) if row.is_derivative else 0,
                "derivative": bool(row.is_derivative),
            }
        )
    holdings.sort(key=lambda h: -h["percent"])

    def share(group, key, rows):
        """Rows for the breakdown: how much of the fund each part makes up."""
        return [[group, name, decimal(p)] for name, p in add_up((h[key], h["percent"]) for h in rows)]

    bonds = [h for h in holdings if h["years"] is not None and h["percent"] > 0]
    breakdown = share("Asset type", "type", holdings) + share("Issuer", "issuer", holdings)
    breakdown += share("Country", "country", holdings)
    for h in bonds:
        h["bucket"] = next(name for limit, name in MATURITIES if h["years"] < limit)
    by_years = dict(add_up((h["bucket"], h["percent"]) for h in bonds))
    breakdown += [["Maturity", n, decimal(by_years[n])] for _, n in MATURITIES if n in by_years]

    net = float(report.fund_info.net_assets or 0)
    # How much the fund's value changes if rates rise by 0.01 points, for rates
    # of all maturities together. Only funds with many bonds report it. Some give
    # the loss as a negative number and some as a positive one.
    change = sum(
        float(getattr(metric.intrstRtRiskdv01, name))
        for metric in report.fund_info.current_metrics.values()
        for name in ("period3Mon", "period1Yr", "period5Yr", "period10Yr", "period30Yr")
    )
    in_bonds = sum(h["percent"] for h in bonds)
    figures = {
        "duration_years": abs(change) * 10000 / net if change and net else None,
        # A few bonds in a stock fund would say nothing about it.
        "average_maturity_years": average([(h["years"], h["percent"]) for h in bonds]) if in_bonds > 25 else None,
        "average_coupon_pct": (
            average([(h["coupon"], h["percent"]) for h in bonds if h["coupon"] == h["coupon"]])
            if in_bonds > 25
            else None
        ),
        "holdings_count": len(holdings),
        "top_ten_pct": sum(h["percent"] for h in holdings[:10]),
        "derivatives_notional_pct": sum(h["notional"] for h in holdings) / net * 100 if net else None,
    }
    if not any(h["derivative"] for h in holdings):
        figures["derivatives_notional_pct"] = 0
    rows = [
        [
            h["name"],
            h["ticker"],
            decimal(h["percent"]),
            decimal(h["value"], 0),
            h["type"],
            decimal(h["coupon"]),
            h["maturity"],
            h["country"],
        ]
        for h in holdings
    ]
    return rows, breakdown, figures


def net_flow(info):
    """Money that came in minus money that went out, over the three months."""
    total = 0
    for flow in (info.monthly_flow1, info.monthly_flow2, info.monthly_flow3):
        parts = [text(getattr(flow, part, None)) for part in ("sales", "reinvestment", "redemption")]
        if not all(parts):
            return None
        total += float(parts[0]) + float(parts[1]) - float(parts[2])
    return total


def section(document, titles, whole=True):
    """The text below a title in a prospectus: its first paragraph, or all up to
    the title about risks or performance. Titles with a number after them are in
    the table of contents."""
    end = r"(?=\n[^\n]*(?:Risks?|Performance)\b[^\n.]{0,60}\n|\Z)" if whole else r"(?=\n\s*\n|\Z)"
    match = re.search(rf"^[^\n]{{0,40}}\b(?:{titles})[^\n.\d]{{0,40}}\n\s*(.+?){end}", document, re.S | re.M | re.I)
    found = " ".join(match.group(1).split()) if match else ""
    return found if len(found) <= 1500 else found[:1500].rsplit(". ", 1)[0] + "."


def total_fee(document):
    """The yearly cost from the table of fees in a prospectus. If a part of it
    is waived, the table ends with the net cost."""
    start = re.search(r"Annual (?:Fund|Trust|Ordinary| )+Operating Expenses", document)
    table = document[start.start() : start.start() + 3000].split("Example\n")[0] if start else ""
    totals = re.findall(r"^\s*(?:Net|Total)\b[^\n]*?(\d*\.\d+)\s*%", table, re.M)
    return decimal(totals[-1]) if totals else ""


def prospectus(get_filings, symbol):
    """Fees and strategy from the newest summary prospectus of this share class.
    A fund has one for each class, often filed on the same day."""
    for filing in list(get_filings(form="497K"))[:8]:
        summary = filing.obj()
        for share_class in summary.share_classes if summary else []:
            if (share_class.ticker or "").upper() != symbol:
                continue
            document = filing.text()
            fees = [share_class.net_expenses, share_class.total_annual_expenses]
            fee = next((f for f in fees if f is not None), None)
            return filing.filing_date, {
                "expense_ratio_pct": decimal(fee) or total_fee(document),
                "expense_before_waiver_pct": decimal(fees[1]) if fees[0] is not None and fees[0] != fees[1] else "",
                "management_fee_pct": decimal(share_class.management_fee),
                "portfolio_turnover_pct": decimal(summary.portfolio_turnover),
                "objective": section(document, OBJECTIVE, whole=False) or text(summary.investment_objective),
                "strategy": section(document, STRATEGY),
            }
    return None, {}


def full_prospectus(get_filings):
    """Fees and strategy from the full prospectus of a trust that is a single
    fund. Such old ETFs, like SPY, have no summary prospectus."""
    filings = get_filings(form="485BPOS")
    if not len(filings):
        return None, {}
    document = filings[0].text()
    return filings[0].filing_date, {
        "expense_ratio_pct": total_fee(document),
        "objective": section(document, OBJECTIVE, whole=False),
        "strategy": section(document, STRATEGY),
    }


def annual_report(get_filings, symbol):
    """The expense ratio from the report to shareholders, for funds without a
    summary prospectus."""
    for filing in list(get_filings(form=["N-CSR", "N-CSRS"]))[:2]:
        report = filing.obj()
        data = report.expense_data() if hasattr(report, "expense_data") else []
        for row in data.to_dict("records") if len(data) else []:
            if text(row.get("ticker")).upper() == symbol and text(row.get("expense_ratio_pct")):
                return filing.filing_date, {"expense_ratio_pct": decimal(row["expense_ratio_pct"])}
    return None, {}


def mechanics(get_filings, series):
    """How the fund works, from its yearly census form. `series` is the fund's
    number within its trust, or None if the trust is a single fund."""
    from lxml import etree

    filings = get_filings(form="N-CEN")
    if not len(filings):
        return None, {}
    root = etree.fromstring(filings[0].xml().encode())
    for element in root.iter():  # names without their long prefix
        if isinstance(element.tag, str):
            element.tag = element.tag.split("}")[-1]

    def one(parent, name):
        """The text of the first element with this name."""
        found = parent.find(f".//{name}") if parent is not None else None
        return text(found.text) if found is not None else ""

    def part_about(name, number):
        """The part of the form about this fund."""
        parts = (part for part in root.iter(name) if series is None or one(part, number) == series)
        return next(parts, None)

    facts = {}
    part = part_about("managementInvestmentQuestion", "mgmtInvSeriesId")
    if part is not None:
        index = part.find(".//indexFundInfo")
        kinds = [text(kind.text) for kind in part.iter("fundType")]
        kinds = (["Index Fund"] if index is not None else []) + [kind for kind in kinds if kind]
        facts["fund_type"] = ", ".join(kinds)
        # Says nothing about a fund that aims for, say, three times its index.
        if not any("benchmark" in kind for kind in kinds):
            facts["tracking_difference_pct"] = decimal(one(index, "indexFundReturnDiffAfterExpense"))
        facts["adviser"] = one(part, "investmentAdviserName")
        lends = one(part, "isFundSecuritiesLending")
        facts["securities_lending"] = {"Y": "Yes", "N": "No"}.get(lends, "")
        facts["lending_income"] = decimal(one(part, "netIncomeSecuritiesLending"), 0) if lends == "Y" else ""
        facts["diversified"] = {"Y": "No", "N": "Yes"}.get(one(part, "isNonDiversifiedCompany"), "")
    etf = part_about("exchangeTradedFund", "etfSeriesId")
    if etf is not None:
        exchange = etf.find(".//securityExchange")
        code = text(exchange.get("fundExchange")) if exchange is not None else ""
        facts["exchange"] = EXCHANGES.get(code, code)
        facts["creation_unit_shares"] = decimal(one(etf, "creationUnitNumOfShares"), 0)
        facts["created_in_kind_pct"] = decimal(one(etf, "creationUnitPurchasedInKind"), 2)
        facts["redeemed_in_kind_pct"] = decimal(one(etf, "creationUnitPercentageRedeemedInKind"), 2)
        amounts = []
        for trader in etf.iter("authorizedParticipant"):
            get = lambda what: float(text(trader.get(f"authorizedParticipant{what}Value")) or 0)
            amounts.append((text(trader.get("authorizedParticipantName")), get("Purchase") + get("Redeem")))
        active = [name for name, amount in add_up(amounts) if amount > 0]
        facts["authorized_participants"] = f"{len(active)} active of {len(amounts)}" if amounts else ""
        facts["largest_participants"] = ", ".join(active[:3])
    return filings[0].filing_date, facts


# The order on the screen.
FACTS = [
    "name",
    "expense_ratio_pct",
    "expense_before_waiver_pct",
    "management_fee_pct",
    "duration_years",
    "average_maturity_years",
    "average_coupon_pct",
    "net_assets",
    "net_flow_3_months",
    "holdings_count",
    "top_ten_pct",
    "portfolio_turnover_pct",
    "fund_type",
    "objective",
    "strategy",
    "tracking_difference_pct",
    "derivatives_notional_pct",
    "creation_unit_shares",
    "created_in_kind_pct",
    "redeemed_in_kind_pct",
    "authorized_participants",
    "largest_participants",
    "securities_lending",
    "lending_income",
    "diversified",
    "exchange",
    "adviser",
]


def etf(symbol):
    """Everything about one fund: its facts, breakdown and holdings."""
    from edgar import Company
    from edgar.funds import FundSeries
    from edgar.funds.series_resolution import TickerSeriesResolver

    symbol = symbol.upper()
    missing = LookupError(
        f"the SEC has no portfolio report for {symbol}; trusts that hold gold, currencies or crypto do not file one"
    )
    found = TickerSeriesResolver.resolve_ticker_to_series(symbol)
    if not found:
        raise missing
    # The oldest ETFs, such as SPY, are trusts of their own and not one of the
    # series of a trust. EdgarTools marks their numbers.
    series = None if found[0].series_id.startswith("ETF_") else found[0].series_id
    get_filings = FundSeries(series, symbol).get_filings if series else Company(symbol).get_filings
    filings = get_filings(form="NPORT-P")
    report = filings[0].obj() if len(filings) else None
    if report is None:
        raise missing
    day = date.fromisoformat(str(report.reporting_period)[:10])
    rows, breakdown, figures = portfolio(report, day)

    found = {name: (decimal(value, 2), f"Holdings of {day}") for name, value in figures.items()}
    info = report.fund_info
    found["name"] = (text(report.general_info.series_name) or text(report.name), "")
    found["net_assets"] = (decimal(info.net_assets, 0), f"Holdings of {day}")
    found["net_flow_3_months"] = (decimal(net_flow(info), 0), f"Three months to {day}")
    filed, facts = prospectus(get_filings, symbol) if series else full_prospectus(get_filings)
    if not facts.get("expense_ratio_pct"):
        other = annual_report(get_filings, symbol)
        if other[1]:
            found |= {name: (value, f"Shareholder report of {other[0]}") for name, value in other[1].items()}
            facts.pop("expense_ratio_pct", None)
    found |= {name: (value, f"Prospectus of {filed}") for name, value in facts.items()}
    filed, facts = mechanics(get_filings, series)
    found |= {name: (value, f"Yearly census of {filed}") for name, value in facts.items()}

    return {
        "facts": {
            "columns": ["field", "value", "source"],
            "rows": [[name, *found[name]] for name in FACTS if name in found and found[name][0]],
        },
        "breakdown": {"columns": ["group", "name", "percent"], "rows": breakdown},
        "holdings": {
            "columns": ["name", "ticker", "percent", "value", "type", "coupon_pct", "maturity", "country"],
            "rows": rows,
        },
    }


if __name__ == "__main__":
    answer("etf", etf, sys.argv[1])
