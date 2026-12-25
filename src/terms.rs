//! Plain explanations of the reports and of the terms in them.

use crate::report::ReportKind;

/// What a report is about, as an introduction to its terms.
pub fn about(kind: ReportKind) -> &'static str {
    match kind {
        ReportKind::IncomeStatement => {
            "What the company earned and spent over a period, from sales at the top to profit at \
             the bottom."
        }
        ReportKind::BalanceSheet => {
            "What the company owns and owes on one day. Assets always equal liabilities plus \
             shareholder equity."
        }
        ReportKind::CashFlow => {
            "The cash that really came in and went out. Profit can include amounts not yet paid; \
             this does not."
        }
        ReportKind::Eps => {
            "Profit divided by the number of shares, by official accounting rules (GAAP). News \
             often quotes a higher, adjusted figure."
        }
        ReportKind::Shares => {
            "The average number of shares during the period. A falling count means that the \
             company buys back shares, so that each owns more of it."
        }
        ReportKind::Dividends => {
            "Cash paid to shareholders for each share. You must own the share before the date \
             shown to get it."
        }
        ReportKind::Splits => {
            "Days on which each share became several, or several became one. That alone does not \
             change what your shares are worth."
        }
        ReportKind::Ratios => {
            "Figures that make companies of different sizes comparable. What is normal differs a \
             lot between industries, so compare similar companies. For foreign companies, prices \
             are converted to the currency of the reports. Price ratios are left out if it is \
             unknown how many shares one US-listed share stands for."
        }
        ReportKind::Dcf => {
            "What a share may be worth if its cash flow grows as assumed, and which growth its \
             price assumes. The first column is today. A small change to the inputs changes the \
             result a lot, so see it as a range and not as a price target. Press t, g or i to \
             change them."
        }
        ReportKind::Prices => "The price of a share at the end of each day.",
        ReportKind::ExchangeRate => "What one US dollar costs in another currency.",
        ReportKind::EtfFacts => {
            "What a fund costs, how it reacts to interest rates, and how it works."
        }
        ReportKind::EtfBreakdown => "How a fund's money is spread, in percent of its net assets.",
        ReportKind::EtfHoldings => "Everything a fund owned at the end of a quarter.",
        ReportKind::FirmFacts => "The totals of an investment firm's quarterly 13F report.",
        ReportKind::FirmHoldings => {
            "The US stocks, funds and options that an investment firm held at the end of a quarter."
        }
    }
}

/// What a field of a report means.
pub fn explain(field: &str) -> Option<&'static str> {
    Some(match field {
        // Income statement
        "totalRevenue" => "All sales, before any costs. Also called the top line.",
        "costOfRevenue" => "What it cost to make or deliver what was sold, such as materials.",
        "grossProfit" => "Revenue minus the cost of revenue.",
        "researchAndDevelopment" => "Spending on new products and improvements.",
        "sellingGeneralAndAdministrative" => {
            "Running the business: sales staff, advertising, offices and management."
        }
        "operatingExpenses" => {
            "The costs of running the business. Some companies include the cost of revenue here \
             and others do not."
        }
        "operatingIncome" => "Profit from the business itself, before interest and taxes.",
        "ebit" => {
            "Earnings before interest and taxes. Worked out here as income before tax plus \
             interest expense, so it includes income from investments."
        }
        "interestExpense" => "The cost of borrowed money.",
        "incomeBeforeTax" => "Profit after all costs except income tax.",
        "incomeTaxExpense" => "Income tax for the period, whether paid already or not.",
        "netIncome" => "Profit after all costs and taxes. Also called the bottom line.",

        // Balance sheet
        "totalAssets" => "Everything the company owns.",
        "totalCurrentAssets" => {
            "Cash and what should turn into cash within a year, such as inventory."
        }
        "cashAndCashEquivalents" => "Money available at once.",
        "shortTermInvestments" => "Investments that can be sold soon, such as government bonds.",
        "currentNetReceivables" => "What customers still have to pay.",
        "inventory" => "Goods waiting to be sold, and the materials for them.",
        "propertyPlantEquipment" => "Land, buildings and machines, minus their wear so far.",
        "goodwill" => {
            "What was paid for other companies above the value of what they owned. It is written \
             down if they disappoint."
        }
        "intangibleAssets" => "Assets you cannot touch, such as patents, brands and software.",
        "totalLiabilities" => "Everything the company owes.",
        "totalCurrentLiabilities" => "What must be paid within a year.",
        "currentAccountsPayable" => "Bills from suppliers that are not paid yet.",
        "shortTermDebt" => "Borrowed money to pay back within a year.",
        "longTermDebt" => "Borrowed money to pay back later than that.",
        "totalDebt" => "Short-term plus long-term borrowing. It may leave out leases.",
        "retainedEarnings" => {
            "All profits so far that were not paid out. Large share buybacks can make it negative."
        }
        "totalShareholderEquity" => {
            "Assets minus liabilities: what would be left for shareholders. Also called book value."
        }

        // Cash flow
        "operatingCashflow" => "Cash from the business itself.",
        "capitalExpenditures" => "Cash spent on buildings, machines and other lasting things.",
        "depreciationAndAmortization" => {
            "The year's share of the cost of things bought earlier. It lowers profit but takes no \
             cash, so it is added back here."
        }
        "stockBasedCompensation" => {
            "Pay to employees in shares. It takes no cash, but gives away part of the company."
        }
        "cashflowFromInvestment" => {
            "Cash from selling, minus cash for buying, equipment, companies and investments. \
             Usually negative for a growing company."
        }
        "cashflowFromFinancing" => {
            "Cash from new loans and shares, minus repayments, dividends and buybacks. Negative \
             means money went back to lenders and owners."
        }
        "dividendPayout" => "Cash paid to shareholders as dividends.",
        "shareRepurchases" => "Cash spent on buying back the company's own shares.",

        // Per share
        "epsDiluted" => {
            "Profit per share, counting shares that employees and others may still receive. This \
             is the usual one to look at."
        }
        "epsBasic" => "Profit per share, counting only the shares that exist.",
        "sharesDiluted" => "Average shares, including those that may still be handed out.",
        "sharesBasic" => "Average shares that really existed.",
        "amount" => "Dividend for one share, in today's shares if there were splits since.",
        "split_factor" => {
            "New shares for each old one: 4 means that one share became four. An odd number such \
             as 1.046 is a price adjustment for a part of the company that became independent."
        }

        // Ratios
        "gross_margin_pct" => {
            "Gross profit out of 100 of revenue. High means that the company can charge far \
             more than its products cost to make."
        }
        "operating_margin_pct" => {
            "Operating income out of 100 of revenue. Shows how well the business itself does."
        }
        "net_margin_pct" => "Net income out of 100 of revenue: what is left of each sale.",
        "free_cash_flow_margin_pct" => {
            "Free cash flow out of 100 of revenue. Free cash flow is operating cash flow minus \
             capital expenditures: cash the company can use freely."
        }
        "return_on_equity_pct" => {
            "Net income as a percentage of shareholder equity. Debt and buybacks shrink equity, \
             so they can make this look very high."
        }
        "return_on_assets_pct" => {
            "Net income as a percentage of all assets: profit from what it owns, however paid for."
        }
        "return_on_invested_capital_pct" => {
            "ROIC: operating profit after tax as a percentage of equity plus debt minus cash, the \
             money at work in the business. Unlike return on equity, borrowing does not flatter \
             it. Above about 10 for years is a good sign. It says little about banks."
        }
        "revenue_growth_pct" => "Change in revenue from a year earlier.",
        "eps_growth_pct" => "Change in earnings per share from a year earlier.",
        "current_ratio" => {
            "Current assets divided by current liabilities. Below 1 means that the bills of the \
             coming year are more than the cash and near-cash at hand."
        }
        "quick_ratio" => "The current ratio without inventory, which may be hard to sell quickly.",
        "debt_to_equity" => {
            "Total debt divided by shareholder equity. Higher means more borrowed money, so more \
             risk when business is bad."
        }
        "interest_coverage" => {
            "How many times EBIT could pay the interest on debt. Below about 2 is a warning sign."
        }
        "eps" => {
            "Diluted earnings per share: profit for each share, in the currency that the company \
             reports in."
        }
        "dividends_per_share" => {
            "Dividends paid divided by the number of shares, so it can differ a little from the \
             official dividend. In the currency that the company reports in."
        }
        "payout_ratio_pct" => {
            "Dividends as a percentage of net income. Above 100 means that it pays \
             out more than it earns."
        }
        "dividend_yield_pct" => "A year's dividends as a percentage of the company's market value.",
        "pe_ratio" => {
            "Share price divided by earnings per share: what you pay for 1 of yearly profit. High \
             often means that investors expect growth."
        }
        "ps_ratio" => {
            "Market value divided by revenue. Useful for companies that make no profit yet."
        }
        "pb_ratio" => "Market value divided by shareholder equity, the value in the books.",
        "price_to_free_cash_flow" => {
            "Market value divided by free cash flow. Like P/E, but with cash in place of profit."
        }

        // Valuation
        "fair_value_per_share" => {
            "What a share is worth, in dollars, if the assumptions come true: all future cash \
             flows, counted for less the later they come. Cash grows for ten years as assumed, \
             and slowly after that."
        }
        "share_price" => "The closing price in dollars, in today's shares.",
        "price_to_fair_value_pct" => {
            "The price as a percentage of the fair value. Below 100, the share costs less than \
             it is worth under these assumptions."
        }
        "implied_growth_pct" => {
            "Inverse DCF: how fast the cash flow must grow in each of the first five years to \
             justify the price. Compare it with past growth to see whether that is realistic. \
             Empty if no growth from -50 to 100 would do."
        }
        "assumed_growth_pct" => {
            "The growth used for years 1 to 5. In years 6 to 10 it moves to the one after year \
             10. By default the lower of the two past growth rates, from 0 to 15, or 5 if \
             unknown."
        }
        "revenue_growth_3_years_pct" => "How much revenue grew a year, over the last three years.",
        "revenue_growth_5_years_pct" => "How much revenue grew a year, over the last five years.",
        "implied_return_pct" => {
            "The yearly return for those who buy at this price and keep the share, if the cash \
             flow grows as assumed. Empty if it would be less than the growth after year 10 plus \
             one point."
        }
        "required_return_pct" => {
            "The yearly return that you ask for. Future cash is discounted at this rate, so a \
             higher one gives a lower value."
        }
        "starting_cash_flow" => {
            "The cash of one year that the forecast starts from, in the currency of the reports: \
             operating cash flow minus capital expenditures and pay in shares. If the last \
             twelve months brought none, a five-year average."
        }
        "value_after_year_10_pct" => {
            "How much of the fair value comes from the years after the tenth. The higher, the \
             more it depends on a distant future that nobody knows."
        }

        // Facts about funds, from python/sec_etf.py and src/funds.rs.
        "expense_ratio_pct" => {
            "What the fund costs a year, in percent of what you have in it. It is taken out of \
             the fund bit by bit, so you never see a bill."
        }
        "expense_before_waiver_pct" => {
            "What the fund would cost if its company did not give up a part of its fees for now."
        }
        "management_fee_pct" => "The part of the yearly cost that goes to the fund's managers.",
        "distribution_yield_pct" => {
            "What the fund paid out in a year, in percent of its last price. For bond funds, the \
             30-day SEC yield on the fund's website looks ahead instead; it is not in the filings."
        }
        "duration_years" => {
            "How strongly the price reacts to interest rates: with a duration of 6, it falls by \
             about 6% if all rates rise by one point, and rises by 6% if they fall. Worked out \
             from the fund's own report on its sensitivity."
        }
        "average_maturity_years" => {
            "How long until the fund's bonds are paid back, on average by weight. Mortgages are \
             often paid back much earlier than this."
        }
        "average_coupon_pct" => {
            "The interest that the fund's bonds pay on their face value, on average by weight. \
             Not a yield, as bonds can cost more or less than their face value."
        }
        "net_assets" => {
            "What everything in the fund is worth, minus its debts. For all share classes."
        }
        "net_flow_3_months" => {
            "The money that investors put into the fund minus what they took out, in the three \
             months of the report."
        }
        "holdings_count" => "How many securities the fund holds, including cash and derivatives.",
        "top_ten_pct" => {
            "How much of the total is in the ten largest positions. High means that a few of them \
             decide how it does."
        }
        "portfolio_turnover_pct" => {
            "How much of the portfolio was replaced in a year. Trading costs money, which is not \
             part of the expense ratio."
        }
        "fund_type" => {
            "What the fund says it is. An index fund copies a list of securities. If that is \
             missing, its managers choose what to buy."
        }
        "objective" => "What the fund tries to do, in its own words.",
        "strategy" => "How it tries to do that, in its own words.",
        "tracking_difference_pct" => {
            "The fund's return minus that of its index in a year, after costs, in percentage \
             points. An index fund should lag by about its costs."
        }
        "derivatives_notional_pct" => {
            "The size of the bets made with derivatives, such as futures and swaps, in percent of \
             net assets. Funds that aim for two or three times an index have a lot of them."
        }
        "creation_unit_shares" => {
            "Large traders can swap this many shares of the ETF for the securities in it, or the \
             other way round. That keeps its price close to what it holds."
        }
        "created_in_kind_pct" => {
            "How much of the payment for new ETF shares was in securities instead of cash. The \
             traders then bear the cost of buying them, and not the fund."
        }
        "redeemed_in_kind_pct" => {
            "How much was paid in securities instead of cash when ETF shares were handed back. \
             This lets a fund part with shares without a taxable gain."
        }
        "authorized_participants" => {
            "The traders that may create and redeem shares of the ETF, and how many of them did \
             so in the year. With only a few, its price can stray in a crisis."
        }
        "largest_participants" => "Those that created and redeemed the most.",
        "securities_lending" => {
            "Whether the fund may lend its securities to others for a fee. That earns some money, \
             with a small risk that the borrower fails."
        }
        "lending_income" => "What the fund earned in a year by lending its securities.",
        "diversified" => {
            "Whether the fund follows the legal limits for how much it may put into one company."
        }
        "exchange" => "Where the ETF is mainly traded.",
        "adviser" => "The company that manages the fund.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ratios::COLUMNS, valuation};

    /// Every ratio, and every field that the Python script gives, has an
    /// explanation.
    #[test]
    fn every_term_is_explained() {
        // The first column of the ratios is the date.
        for column in COLUMNS[1..].iter().chain(&valuation::COLUMNS[1..]) {
            assert!(explain(column).is_some(), "{column}");
        }
        // Lines of the script such as `"netIncome": ["NetIncomeLoss"],`, and
        // `income["ebit"] = ...`.
        let script = include_str!("../python/sec_reports.py");
        let fields: Vec<&str> = script
            .lines()
            .filter_map(|line| line.strip_prefix("    \"")?.split_once("\": ["))
            .map(|(field, _)| field)
            .chain(["ebit", "longTermDebt", "shortTermDebt", "totalDebt"])
            .collect();
        assert!(fields.len() > 40, "{fields:?}");
        for field in fields {
            assert!(explain(field).is_some(), "{field}");
        }

        // The list of facts in the other script, one on each line.
        let script = include_str!("../python/sec_etf.py");
        let (_, facts) = script.split_once("FACTS = [").unwrap();
        let facts: Vec<&str> = facts.split(']').next().unwrap().split('"').collect();
        let facts = facts.iter().skip(1).step_by(2).filter(|f| **f != "name");
        assert_eq!(facts.clone().count(), 26);
        for field in facts.chain(&["distribution_yield_pct"]) {
            assert!(explain(field).is_some(), "{field}");
        }
    }
}
