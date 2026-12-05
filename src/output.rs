use std::io::Write;

use crate::account::{Account, ClientId};
use crate::error::AppError;

/// Writes the final account state as CSV, sorted by client for stable output.
pub fn write_accounts<'a, W: Write>(
    writer: W,
    accounts: impl Iterator<Item = (ClientId, &'a Account)>,
) -> Result<(), AppError> {
    let mut accounts: Vec<_> = accounts.collect();
    accounts.sort_by_key(|&(client, _)| client);

    let mut csv = csv::Writer::from_writer(writer);
    csv.write_record(["client", "available", "held", "total", "locked"])?;
    for (client, account) in accounts {
        let total = account.total()?;
        csv.write_record([
            client.to_string(),
            account.available().to_string(),
            account.held().to_string(),
            total.to_string(),
            account.is_locked().to_string(),
        ])?;
    }
    csv.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::AccountError;
    use crate::amount::Amount;
    use crate::engine::Engine;
    use crate::transaction::{Transaction, TransactionKind};

    fn deposit(client: ClientId, tx: u32, amount: &str) -> Transaction {
        Transaction {
            kind: TransactionKind::Deposit,
            client,
            tx,
            amount: Some(amount.parse().unwrap()),
        }
    }

    fn render(engine: &Engine) -> String {
        let mut out = Vec::new();
        write_accounts(&mut out, engine.accounts()).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn writes_header_only_for_no_accounts() {
        assert_eq!(
            render(&Engine::new()),
            "client,available,held,total,locked\n"
        );
    }

    #[test]
    fn writes_sorted_rows_with_four_decimals() {
        let mut engine = Engine::new();
        engine.process(deposit(2, 1, "2")).unwrap();
        engine.process(deposit(1, 2, "1.5")).unwrap();

        assert_eq!(
            render(&engine),
            "client,available,held,total,locked\n\
             1,1.5000,0.0000,1.5000,false\n\
             2,2.0000,0.0000,2.0000,false\n"
        );
    }

    #[test]
    fn reports_total_overflow_as_account_error() {
        let max: Amount = "922337203685477".parse().unwrap();
        let account = Account::with_balances(max, max);

        let result = write_accounts(Vec::new(), std::iter::once((1, &account)));

        assert!(matches!(
            result,
            Err(AppError::Account(AccountError::Overflow))
        ));
    }
}
