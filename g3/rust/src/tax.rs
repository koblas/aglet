//! The tax of an invoice.

use crate::account::Account;
use crate::catalog::{Catalog, Tax};
use crate::money::Money;

#[derive(Clone, Copy, Debug)]
pub struct TaxDue<'a> {
    pub tax: &'a Tax,
    pub amount: Money,
}

/// The tax on `taxable`, or `None` for an account that is exempt or whose region has no tax.
pub fn tax_due<'a>(account: &Account, catalog: &'a Catalog, taxable: Money) -> Option<TaxDue<'a>> {
    if account.exempt {
        return None;
    }
    let tax = catalog.taxes.get(&account.region)?;
    Some(TaxDue {
        tax,
        amount: tax.rate.of(taxable),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, money};

    #[test]
    fn exempt_accounts_and_regions_without_tax_pay_none() {
        let input = testing::input(
            "tax region=ON name=HST rate=13\ntax region=ZR name=Zero rate=0\n",
            "account id=taxed name=A region=ON\n\
             account id=exempt name=A region=ON exempt=yes\n\
             account id=zero name=A region=ZR\n\
             account id=none name=A region=XX\n",
            "",
        );
        let tax = |id: &str| {
            let due = tax_due(&input.accounts.by_id[id], &input.catalog, money("1.50"));
            due.map(|due| due.amount)
        };
        assert_eq!(tax("taxed"), Some(money("0.20")));
        assert_eq!(tax("exempt"), None);
        assert_eq!(tax("zero"), Some(money("0.00")));
        assert_eq!(tax("none"), None);
    }
}
