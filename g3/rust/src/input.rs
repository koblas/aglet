//! Everything a run reads, once it is known to be right.

use crate::account::Accounts;
use crate::catalog::Catalog;
use crate::usage::Usage;

/// The whole input. Every id that a record refers to is defined, and every account's events follow
/// from each other, so looking either up cannot fail.
#[derive(Debug)]
pub struct Input {
    pub catalog: Catalog,
    pub accounts: Accounts,
    pub usage: Usage,
}

impl Input {
    /// The number of events of all accounts.
    pub fn event_count(&self) -> usize {
        self.accounts
            .by_id
            .values()
            .map(|account| account.events.len())
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use crate::testing;

    #[test]
    fn events_are_counted_over_all_accounts() {
        let accounts = "account id=a name=A region=ON\n\
                        account id=b name=B region=ON\n\
                        payment account=a on=2026-01-01 amount=1.00\n\
                        payment account=b on=2026-01-01 amount=1.00\n\
                        payment account=b on=2026-01-02 amount=1.00\n";
        assert_eq!(testing::input("", accounts, "").event_count(), 3);
    }
}
