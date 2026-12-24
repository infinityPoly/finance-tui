"""Prints a company's financial reports from the SEC as JSON.

Usage: EDGAR_IDENTITY=<contact> python sec_reports.py <symbol>

EdgarTools downloads the company's facts (within the SEC's request limits),
knows which field names mean the same, and works out quarters that were only
reported as part of a longer period. This script picks the fields the app
wants, under the names it uses.

Per-share figures and share counts are given as filed, with the filing date:
splits up to that date are included in them, later ones are not.
"""

import json
import re
import sys
from dataclasses import replace

ANNUAL_FORMS = ("10-K", "20-F", "40-F")
FORMS = ANNUAL_FORMS + ("10-Q", "6-K")

# Our name: an EdgarTools synonym group and/or SEC names, best first. The names
# after those are of the international rules (IFRS) that most foreign companies
# report by, such as Novo Nordisk.
INCOME = {
    "totalRevenue": ["revenue", "RevenueFromSaleOfGoods"],
    "costOfRevenue": ["cost_of_revenue"],
    "grossProfit": ["gross_profit"],
    "researchAndDevelopment": ["research_and_development"],
    "sellingGeneralAndAdministrative": ["sga_expense"],
    "operatingExpenses": ["operating_expenses"],
    "operatingIncome": ["operating_income"],
    "interestExpense": ["interest_expense", "InterestExpenseDebt"],
    "incomeBeforeTax": ["income_before_tax"],
    "incomeTaxExpense": ["income_tax_expense"],
    "netIncome": ["NetIncomeLoss", "ProfitLossAttributableToOwnersOfParent", "ProfitLoss"],
}
BALANCE = {
    "totalAssets": ["total_assets"],
    "totalCurrentAssets": ["total_current_assets", "CurrentAssets"],
    "cashAndCashEquivalents": [
        "CashAndCashEquivalentsAtCarryingValue",
        "cash_and_equivalents",
        "CashAndCashEquivalents",
        # Some companies, such as Lululemon, only report this total.
        "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents",
    ],
    "shortTermInvestments": ["MarketableSecuritiesCurrent", "short_term_investments"],
    "currentNetReceivables": ["accounts_receivable", "CurrentTradeReceivables", "TradeAndOtherCurrentReceivables"],
    "inventory": ["inventory", "Inventories"],
    "propertyPlantEquipment": [
        "property_plant_equipment",
        "PropertyPlantAndEquipment",
        "PropertyPlantAndEquipmentIncludingRightofuseAssets",
    ],
    "goodwill": ["goodwill"],
    "intangibleAssets": ["intangible_assets", "IntangibleAssetsOtherThanGoodwill"],
    "totalLiabilities": ["Liabilities"],
    "totalCurrentLiabilities": ["total_current_liabilities", "CurrentLiabilities"],
    "currentAccountsPayable": [
        "accounts_payable",
        "TradeAndOtherCurrentPayablesToTradeSuppliers",
        "TradeAndOtherCurrentPayables",
    ],
    "retainedEarnings": ["retained_earnings"],
    "totalShareholderEquity": ["StockholdersEquity", "EquityAttributableToOwnersOfParent", "stockholders_equity"],
}
CASH_FLOW = {
    "operatingCashflow": ["operating_cash_flow", "CashFlowsFromUsedInOperatingActivities"],
    "capitalExpenditures": [
        "capex",
        "PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
        # Together with software and the like, as Sony reports it.
        "PurchaseOfPropertyPlantAndEquipmentIntangibleAssetsOtherThanGoodwill"
        "InvestmentPropertyAndOtherNoncurrentAssets",
    ],
    "depreciationAndAmortization": [
        "DepreciationDepletionAndAmortization",
        "DepreciationAmortizationAndOther",
        "DepreciationAndAmortization",
        "AdjustmentsForDepreciationAndAmortisationExpense",
        "DepreciationAndAmortisationExpense",
    ],
    "stockBasedCompensation": ["ShareBasedCompensation", "AdjustmentsForSharebasedPayments"],
    "cashflowFromInvestment": ["investing_cash_flow", "CashFlowsFromUsedInInvestingActivities"],
    "cashflowFromFinancing": ["financing_cash_flow", "CashFlowsFromUsedInFinancingActivities"],
    "dividendPayout": [
        "dividends_paid",
        "PaymentsOfOrdinaryDividends",
        "DividendsPaidToEquityHoldersOfParentClassifiedAsFinancingActivities",
        "DividendsPaidClassifiedAsFinancingActivities",
    ],
    "shareRepurchases": ["share_repurchases", "PurchaseOfTreasuryShares", "PaymentsToAcquireOrRedeemEntitysShares"],
}
SHARES = {
    "sharesDiluted": [
        "WeightedAverageNumberOfDilutedSharesOutstanding",
        "AdjustedWeightedAverageShares",
    ],
    "sharesBasic": ["WeightedAverageNumberOfSharesOutstandingBasic", "WeightedAverageShares"],
}
EPS = {
    "epsDiluted": [
        "EarningsPerShareDiluted",
        "EarningsPerShareBasicAndDiluted",
        "DilutedEarningsLossPerShare",
        "DilutedEarningsLossPerShareFromContinuingOperations",
    ],
    "epsBasic": [
        "EarningsPerShareBasic",
        "EarningsPerShareBasicAndDiluted",
        "BasicEarningsLossPerShare",
        "BasicEarningsLossPerShareFromContinuingOperations",
    ],
}
# How many of a foreign company's ordinary shares, which its reports count, one
# share listed in the US stands for. The date is when that last changed: figures
# filed earlier count other shares. There is no list of these to download, but
# the first page of a company's yearly report (form 20-F) usually says it. Check
# there before adding one.
ORDINARY_SHARES = {
    "ARM": (1, None),
    "ASML": (1, None),
    "AZN": (1, "2026-02-02"),
    "BABA": (8, "2019-07-30"),
    "BHP": (2, None),
    "BP": (6, None),
    "DEO": (4, None),
    "GSK": (2, None),
    "HDB": (3, None),
    "HMC": (3, "2023-10-01"),
    "HSBC": (5, None),
    "INFY": (1, None),
    "NVO": (1, None),
    "NVS": (1, None),
    "RDY": (1, None),
    "RIO": (1, None),
    "SAP": (1, None),
    "SHEL": (2, None),
    "SNY": (0.5, None),
    "SONY": (1, None),
    "TM": (10, "2021-10-01"),
    "TSM": (5, None),
    "TTE": (1, None),
    "UL": (1, None),
    "WIT": (1, None),
}
SHARES_FOR_EPS = {"epsDiluted": "sharesDiluted", "epsBasic": "sharesBasic"}


class Facts:
    """A company's facts by SEC name, for reported totals only."""

    def __init__(self, facts):
        """Keeps the usable facts, grouped by name."""
        from edgar.standardization import SynonymGroups

        self.groups = SynonymGroups()
        self.by_name = {}
        for fact in facts:
            usable = fact.numeric_value is not None and fact.period_end and fact.filing_date
            if usable and not fact.dimensions and (fact.form_type or "").startswith(FORMS):
                self.by_name.setdefault(fact.concept.split(":")[-1], []).append(fact)

    def find(self, names, unit):
        """Lists of facts, best name first, with units matching a pattern."""
        for name in names:
            group = self.groups.get_group(name)
            for synonym in group.synonyms if group else [name]:
                facts = self.by_name.get(synonym.split(":")[-1], [])
                facts = [f for f in facts if re.fullmatch(unit, f.unit or "")]
                if facts:
                    yield facts


def days(fact):
    """How many days a fact covers. 0 for balances, which are of a single day."""
    return (fact.period_end - fact.period_start).days if fact.period_start else 0


def latest(facts):
    """The last filed fact for each period end."""
    by_end = {}
    for fact in sorted(facts, key=lambda f: f.filing_date):
        by_end[fact.period_end] = fact
    return by_end


def annual(facts):
    """Facts that cover a year, by period end."""
    return latest(f for f in facts if 330 <= days(f) <= 380)


def quarterly(facts):
    """Quarters as reported, or else worked out from longer periods. That uses
    only figures as first filed: taking three quarters from a year that was
    restated later, say for a spin-off, would give nonsense."""
    from edgar.ttm import TTMCalculator

    first = {}
    for fact in sorted(facts, key=lambda f: f.filing_date):
        first.setdefault((fact.period_start, fact.period_end), fact)
    quarters = latest(TTMCalculator(list(first.values())).quarterize())
    reported = latest(f for f in facts if 70 <= days(f) <= 120)
    quarters.update(reported)

    # If the year itself was first filed on a new basis, its other quarters are
    # only comparable as filed later. Of the two results, trust the one closer
    # to an average quarter.
    for year in first.values():
        end = year.period_end
        others = [f for f in reported.values() if 0 < (end - f.period_end).days < 300]
        if 330 <= days(year) <= 380 and end in quarters and end not in reported and len(others) == 3:
            value = year.numeric_value - sum(f.numeric_value for f in others)
            current, average = quarters[end].numeric_value, year.numeric_value / 4
            if additive(year) and abs(value - average) < abs(current - average) - abs(average) / 2:
                quarters[end] = replace(quarters[end], numeric_value=value)
    return quarters


def additive(fact):
    """Whether quarters add up to the year: amounts of money do, but per-share
    figures and share counts do not."""
    return fact.unit.isalpha() and fact.unit != "shares"


def balances(facts):
    """Facts about a single day, by date."""
    return latest(f for f in facts if days(f) == 0)


def collect(facts, fields, pick, unit):
    """{field: {period end: fact}}. A better name wins for each period."""
    result = {}
    for field, names in fields.items():
        values = {}
        for candidates in facts.find(names, unit):
            for end, fact in pick(candidates).items():
                values.setdefault(end, fact)
        result[field] = values
    return result


def numbers(collected):
    """Turns the facts from `collect` into plain numbers."""
    return {field: {end: f.numeric_value for end, f in v.items()} for field, v in collected.items()}


def combine(function, *fields):
    """Applies a function where all fields have values."""
    ends = set.intersection(*(set(field) for field in fields))
    return {end: function(*(field[end] for field in fields)) for end in ends}


def fill(field, other):
    """Adds values from another field for the periods that have none."""
    for end, value in other.items():
        field.setdefault(end, value)


def complete_income(facts, income, pick, unit):
    """Works out gross profit where it is missing, and EBIT for all periods."""
    revenue, cost = income["totalRevenue"], income["costOfRevenue"]
    fill(income["grossProfit"], combine(lambda a, b: a - b, revenue, cost))
    income["ebit"] = combine(lambda a, b: a + b, income["incomeBeforeTax"], income["interestExpense"])
    # Some companies, such as Nike, only report interest earned minus interest paid.
    net = numbers(collect(facts, {"x": ["InterestIncomeExpenseNonoperatingNet"]}, pick, unit))["x"]
    fill(income["ebit"], combine(lambda a, b: a - b, income["incomeBeforeTax"], net))


def complete_cash_flow(facts, cash_flow, pick, unit):
    """Adds up depreciation and amortization if they were reported apart."""
    parts = {"d": ["Depreciation"], "a": ["AmortizationOfIntangibleAssets"]}
    parts = numbers(collect(facts, parts, pick, unit))
    fill(cash_flow["depreciationAndAmortization"], combine(lambda d, a: d + a, parts["d"], parts["a"]))


def complete_balance(facts, balance, unit):
    """Works out liabilities where they are missing, and adds the fields for debt."""
    def get(*names):
        """Balances by date. The first name that has a value for a date wins."""
        return numbers(collect(facts, {"x": list(names)}, balances, unit))["x"]

    # Includes other owners' share, unlike totalShareholderEquity.
    equity = get("StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest", "StockholdersEquity")
    fill(balance["totalLiabilities"], combine(lambda a, b: a - b, balance["totalAssets"], equity))

    # Companies split debt up differently, so add up what there is.
    long_noncurrent = get(
        "LongTermDebtNoncurrent",
        "LongTermDebtAndCapitalLeaseObligations",
        "LongTermNotesPayable",
        "LongTermNotesAndLoans",
        "LongtermBorrowings",  # international rules
    )
    long_all = get("LongTermDebt")
    current_all = get("DebtCurrent")
    borrowings = get("ShortTermBorrowings", "ShorttermBorrowings")
    paper = get("CommercialPaper")
    long_current = get("LongTermDebtCurrent", "CurrentPortionOfLongtermBorrowings")
    # Companies using this name, such as IBM, include it in their borrowings.
    for end, value in get("LongTermDebtAndCapitalLeaseObligationsCurrent").items():
        if end not in borrowings:
            long_current.setdefault(end, value)
    everything = get("Borrowings")  # international rules
    fill(borrowings, paper)
    balance["longTermDebt"], balance["shortTermDebt"], balance["totalDebt"] = {}, {}, {}
    for end in balance["totalAssets"]:
        short = current_all.get(end)
        if short is None and (end in borrowings or end in long_current):
            short = borrowings.get(end, 0) + long_current.get(end, 0)
        long = long_noncurrent.get(end)
        if long is None and end in long_all:
            long = long_all[end] - long_current.get(end, 0)
        if short is not None:
            balance["shortTermDebt"][end] = short
        if long is not None:
            balance["longTermDebt"][end] = long
            balance["totalDebt"][end] = long + (short or 0)
        elif not short and short is not None:
            balance["totalDebt"][end] = 0
        # The company's own total covers parts that go by other names.
        if everything.get(end, 0) > balance["totalDebt"].get(end, 0):
            balance["totalDebt"][end] = everything[end]
        # Otherwise some long-term debt may be missing, so there is no total.


def last_quarters(quarters, years, net_income, shares):
    """Adds the per-share figures of fiscal years' last quarters, which are
    never filed. `net_income` is quarterly, `shares` are yearly averages."""
    for end, year in years.items():
        if end in quarters:
            continue
        others = [q for q in quarters if 0 < (end - q).days < 300]
        by_income = by_year = None
        if end in net_income and shares.get(end) and shares[end].numeric_value:
            by_income = net_income[end] / shares[end].numeric_value
        if len(others) == 3:
            by_year = year.numeric_value - sum(quarters[q][0] for q in others)
        # Quarters should add up to the year, but cannot if filed before a split.
        tolerance = max(0.03, abs(year.numeric_value) * 0.05)
        if by_income is not None and (by_year is None or abs(by_year - by_income) > tolerance):
            by_year = by_income
        if by_year is not None:
            quarters[end] = (round(by_year, 4), year.filing_date)


def ordinary_shares(symbol, facts):
    """Returns a function from a filing date to how many of the shares counted
    in that filing one listed share stands for, or "" if that is unknown."""
    if symbol in ORDINARY_SHARES:
        count, since = ORDINARY_SHARES[symbol]
        return lambda filed: str(count) if since is None or filed.isoformat() >= since else ""
    yearly = [f for f in facts if (f.form_type or "").startswith(ANNUAL_FORMS) and f.filing_date]
    newest = max(yearly, key=lambda f: f.filing_date, default=None)
    # Foreign companies use form 20-F. Canadian ones, on 40-F, list the shares
    # themselves, like American ones.
    foreign = newest is not None and newest.form_type.startswith("20-F")
    return lambda filed: "" if foreign else "1"


def table(fields, ends, extra):
    """Newest first, with the date column first. Leaves out empty fields."""
    fields = {name: values for name, values in fields.items() if any(end in values for end in ends)}
    rows = []
    for end in sorted(ends, reverse=True):
        row = [end.isoformat(), *extra(end)]
        for values in fields.values():
            value = values.get(end)
            row.append("" if value is None else f"{value:.4f}".rstrip("0").rstrip("."))
        rows.append(row)
    return fields.keys(), rows


def reports(symbol):
    """Downloads a company's facts and returns all its tables: for each report, an
    annual and a quarterly one."""
    from edgar import Company

    company = Company(symbol)
    entity_facts = company.get_facts()
    if not entity_facts:
        raise LookupError(f"the SEC has no financial data for {symbol}")
    facts = Facts(entity_facts)

    totals = [f for name in ("Assets", "NetIncomeLoss", "ProfitLoss") for f in facts.by_name.get(name, [])]
    totals = [f for f in totals if re.fullmatch(r"[A-Z]{3}", f.unit or "")]
    if not totals:
        raise LookupError(f"the SEC has no financial statements for {symbol}")
    # Some companies add US dollars to a few figures, and some, such as Diageo,
    # change currency: take the most common of those still in use.
    units = [f.unit for f in totals]
    newest = max(f.period_end for f in totals)
    currency = max({f.unit for f in totals if f.period_end == newest}, key=units.count)
    listed = ordinary_shares(symbol.upper(), entity_facts)

    result = {name: [] for name in ("income_statement", "balance_sheet", "cash_flow", "eps", "shares")}
    balance = numbers(collect(facts, BALANCE, balances, currency))
    complete_balance(facts, balance, currency)
    yearly_eps = collect(facts, EPS, annual, f"{currency}[/ ].*")
    yearly_shares = collect(facts, SHARES, annual, "shares")
    for pick in (annual, quarterly):
        income = numbers(collect(facts, INCOME, pick, currency))
        cash_flow = numbers(collect(facts, CASH_FLOW, pick, currency))
        ends = set(income["netIncome"]) | set(income["totalRevenue"])
        complete_income(facts, income, pick, currency)
        complete_cash_flow(facts, cash_flow, pick, currency)

        eps, shares, filed = {}, {}, {}
        for fields, names, unit in ((eps, EPS, f"{currency}[/ ].*"), (shares, SHARES, "shares")):
            for field, values in collect(facts, names, pick, unit).items():
                fields[field] = {end: (f.numeric_value, f.filing_date) for end, f in values.items()}
        if pick is quarterly:
            for field, years in yearly_eps.items():
                last_quarters(eps[field], years, income["netIncome"], yearly_shares[SHARES_FOR_EPS[field]])
            # The yearly average is the closest there is for a last quarter.
            for field, years in yearly_shares.items():
                fill(shares[field], {e: (f.numeric_value, f.filing_date) for e, f in years.items()})

        def add(name, fields, extra_names, extra):
            """Adds a table to a report. `extra` gives the values of the columns
            that come between the date and the fields."""
            columns, rows = table(fields, ends, extra)
            columns = ["fiscalDateEnding", *extra_names, *columns]
            result[name].append({"columns": columns, "rows": rows})

        for name, fields in (("income_statement", income), ("balance_sheet", balance), ("cash_flow", cash_flow)):
            add(name, fields, ["reportedCurrency"], lambda end: [currency])
        for name, fields in (("eps", eps), ("shares", shares)):
            # The figures of a period nearly always come from the same filing.
            # If not, leave out those that would be adjusted wrongly.
            filed = {}
            for values in fields.values():
                for end, (_, when) in values.items():
                    filed.setdefault(end, when)
            same = {
                field: {end: value for end, (value, when) in values.items() if when == filed[end]}
                for field, values in fields.items()
            }
            add(
                name,
                same,
                ["filed", "ordinarySharesPerListedShare"],
                lambda end: [filed[end].isoformat(), listed(filed[end])] if end in filed else ["", ""],
            )
    return result


def main():
    """Prints the reports, or the error, as JSON for the app to read."""
    try:
        answer = {"reports": reports(sys.argv[1])}
    except Exception as error:  # the app shows it, whatever it is
        text = str(error).strip() or type(error).__name__
        answer = {"error": text.splitlines()[0][:200]}
    json.dump(answer, sys.stdout)


if __name__ == "__main__":
    main()
