//! The world outside: a stock, a bank, a carrier and a mail server. Here they
//! are lists in memory, and the bank is like the sandbox of a real one: the
//! number of the card says what it will answer.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Default)]
pub(crate) struct Books {
    pub(crate) stock: Vec<String>,
    /// The idempotency keys that were paid for.
    pub(crate) payments: Vec<String>,
    pub(crate) parcels: Vec<String>,
    pub(crate) mails: Vec<String>,
    /// How often the bank was asked.
    pub(crate) asked: usize,
}

#[derive(Clone)]
pub(crate) struct Shop(Arc<Mutex<Books>>);

pub(crate) enum Bank {
    Paid(String),
    Declined,
    Busy,
    NoAnswer,
}

impl Shop {
    pub(crate) fn open() -> Self {
        let stock = ["book", "pen", "piano"].map(String::from).to_vec();
        Self(Arc::new(Mutex::new(Books {
            stock,
            ..Books::default()
        })))
    }

    pub(crate) fn books(&self) -> MutexGuard<'_, Books> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn take_from_stock(&self, item: &str) -> bool {
        let stock = &mut self.books().stock;
        let place = stock.iter().position(|other| other == item);
        place.map(|place| stock.remove(place)).is_some()
    }

    pub(crate) fn put_into_stock(&self, item: &str) {
        self.books().stock.push(item.to_owned());
    }

    pub(crate) async fn pay(&self, key: &str, card: &str) -> Bank {
        let mut books = self.books();
        books.asked += 1;
        match card {
            "declined" => return Bank::Declined,
            "busy" if books.asked == 1 => return Bank::Busy,
            _ => {}
        }
        if !books.payments.iter().any(|other| other == key) {
            books.payments.push(key.to_owned());
        }
        match card {
            "silent" => Bank::NoAnswer,
            _ => Bank::Paid(key.to_owned()),
        }
    }

    pub(crate) async fn pay_back(&self, payment: &str) {
        self.books().payments.retain(|other| other != payment);
    }

    /// Nobody carries a piano.
    pub(crate) fn hand_to_carrier(&self, item: &str) -> Option<String> {
        if item == "piano" {
            return None;
        }
        let parcel = format!("parcel with a {item}");
        self.books().parcels.push(parcel.clone());
        Some(parcel)
    }

    pub(crate) fn mail(&self, address: &str) -> Result<(), &'static str> {
        if !address.contains('@') {
            return Err("this is not an address");
        }
        self.books().mails.push(address.to_owned());
        Ok(())
    }
}
