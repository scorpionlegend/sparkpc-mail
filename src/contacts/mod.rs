//! Contacts address book.
//!
//! Storage lives in the SQLite `contacts` table (see [`crate::database`]);
//! this module owns the UI-facing model and helpers.

use crate::database::{Contact, Database};
use anyhow::Result;

pub fn list(db: &Database) -> Result<Vec<Contact>> {
    db.contacts()
}

pub fn add(db: &Database, name: &str, address: &str) -> Result<i64> {
    let address = address.trim();
    if !address.contains('@') {
        anyhow::bail!("That does not look like an email address");
    }
    db.add_contact(name.trim(), address)
}

pub fn remove(db: &Database, id: i64) -> Result<()> {
    db.delete_contact(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_validates_and_dedupes() {
        let db = Database::open_in_memory().unwrap();
        assert!(add(&db, "Alice", "alice@example.com").is_ok());
        assert!(add(&db, "Alice Again", "alice@example.com").is_ok());
        assert_eq!(list(&db).unwrap().len(), 1);
        assert!(add(&db, "Nobody", "not-an-address").is_err());
    }

    #[test]
    fn remove_deletes() {
        let db = Database::open_in_memory().unwrap();
        let id = add(&db, "Bob", "bob@example.com").unwrap();
        remove(&db, id).unwrap();
        assert!(list(&db).unwrap().is_empty());
    }
}
