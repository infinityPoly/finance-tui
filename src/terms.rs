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
        ReportKind::Prices => "The price of a share at the end of each day.",
        ReportKind::ExchangeRate => "What one US dollar costs in another currency.",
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
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ratios::COLUMNS;

    /// Every ratio, and every field that the Python script gives, has an
    /// explanation.
    #[test]
    fn every_term_is_explained() {
        // The first column of the ratios is the date.
        for column in &COLUMNS[1..] {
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
    }
}
