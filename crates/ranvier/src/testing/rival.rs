//! A shelf whose transactions run at the same time, as those of a database do: whoever
//! commits second finds out that somebody else was first. With a [`Flaw`] it does not do what it
//! has to.

use crate::store::{Shelf, ShelfError, ShelfStore, ShelfTransaction};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Included};
use std::sync::{Arc, Mutex};
use tokio::task::yield_now;
use tokio::time::Instant;

/// What can be wrong with a shelf.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Flaw {
    #[default]
    None,
    /// Whoever commits last wins.
    LastWins,
    /// It looks only at names that both have written, as many databases do if nobody asks for more.
    SameNames,
    /// It looks at what was read, but not at what was not there.
    NewNames,
    /// It is serializable and no more: one can be committed as if it had come before another one
    /// that has changed what it has read. PostgreSQL and others do that.
    Before,
    /// It says that somebody was in the way as if it were any other error.
    Nameless,
    /// Whoever reads sees what is there at the moment.
    NoMoment,
    /// Large and small letters are next to each other.
    Letters,
    /// The first name of a range is in it.
    Ends,
    /// What was dropped is written.
    Keeps,
    /// Somebody is always in the way.
    Busy,
    /// Somebody is in the way ten times, and then nobody any more.
    Crowded,
    /// Nobody answers any more.
    Gone,
    /// Nobody answers, and nobody says so.
    Silent,
    /// Every third commit fails, and is written all the same.
    Unsure,
}

#[derive(Clone, Default)]
pub(crate) struct Rival {
    all: Arc<Mutex<All>>,
    flaw: Flaw,
}

type Texts = BTreeMap<String, String>;

#[derive(Default)]
struct All {
    texts: Texts,
    /// When each name was written last, the names that are gone too.
    written: BTreeMap<String, u64>,
    commits: u64,
    tries: u64,
    /// What each of them had read, if that is a question.
    past: Vec<Past>,
}

struct Past {
    at: u64,
    read: BTreeSet<String>,
    ranges: Vec<(String, String)>,
}

pub(crate) struct Sees {
    rival: Rival,
    own: Texts,
    /// How many commits it knows of.
    begun: u64,
    read: BTreeSet<String>,
    ranges: Vec<(String, String)>,
    wrote: BTreeMap<String, Option<String>>,
    for_writing: bool,
}

pub(crate) fn rival() -> ShelfStore<Rival> {
    ShelfStore::with_clock(Rival::default(), Some(Instant::now()))
}

impl Rival {
    pub(crate) fn with(flaw: Flaw) -> Self {
        Self {
            flaw,
            ..Self::default()
        }
    }
}

impl Shelf for Rival {
    type Transaction = Sees;

    async fn begin(&self, for_writing: bool) -> Result<Sees, ShelfError> {
        let all = self.all.lock().unwrap();
        Ok(Sees {
            rival: self.clone(),
            own: all.texts.clone(),
            begun: all.commits,
            read: BTreeSet::new(),
            ranges: Vec::new(),
            wrote: BTreeMap::new(),
            for_writing,
        })
    }
}

impl Sees {
    fn look(&mut self) {
        if self.rival.flaw == Flaw::NoMoment {
            self.own.clone_from(&self.rival.all.lock().unwrap().texts);
            for (name, text) in &self.wrote {
                match text {
                    Some(text) => self.own.insert(name.clone(), text.clone()),
                    None => self.own.remove(name),
                };
            }
        }
    }

    /// Whether somebody has written meanwhile what this one relies on.
    fn is_late(&self, all: &All) -> bool {
        let new = all.written.iter().filter(|(_, at)| **at > self.begun);
        let mut new = new.map(|(name, _)| name);
        let within = |ranges: &[(String, String)], name: &String| {
            let mut ranges = ranges.iter();
            ranges.any(|(after, before)| name > after && name < before)
        };
        let has_seen = |name: &String| within(&self.ranges, name);
        let is_changed = |name: &String| self.read.contains(name) || has_seen(name);
        match self.rival.flaw {
            Flaw::LastWins => false,
            Flaw::SameNames => new.any(|name| self.wrote.contains_key(name)),
            Flaw::NewNames => new.any(|name| self.read.contains(name)),
            // Only if it would have to come before and after.
            Flaw::Before => {
                let past = all.past.iter().filter(|past| past.at > self.begun);
                let is_read = past.into_iter().any(|past| {
                    let mut own = self.wrote.keys();
                    own.any(|name| past.read.contains(name) || within(&past.ranges, name))
                });
                new.any(|name| self.wrote.contains_key(name) || is_read && is_changed(name))
            }
            _ => new.any(is_changed),
        }
    }

    fn write(&mut self, all: &mut All) {
        all.commits += 1;
        if self.rival.flaw == Flaw::Before {
            all.past.push(Past {
                at: all.commits,
                read: self.read.clone(),
                ranges: self.ranges.clone(),
            });
        }
        for (name, text) in std::mem::take(&mut self.wrote) {
            all.written.insert(name.clone(), all.commits);
            match text {
                Some(text) => all.texts.insert(name, text),
                None => all.texts.remove(&name),
            };
        }
    }
}

impl ShelfTransaction for Sees {
    async fn get(&mut self, name: &str) -> Result<Option<String>, ShelfError> {
        assert!(name.len() <= 600, "{name}");
        yield_now().await;
        self.look();
        self.read.insert(name.to_owned());
        Ok(self.own.get(name).cloned())
    }

    async fn range(
        &mut self,
        after: &str,
        before: &str,
        most: usize,
    ) -> Result<Vec<(String, String)>, ShelfError> {
        assert!(after.len().max(before.len()) <= 600, "{after}");
        yield_now().await;
        self.look();
        self.ranges.push((after.to_owned(), before.to_owned()));
        let first = match self.rival.flaw {
            Flaw::Ends => Included(after),
            _ => Excluded(after),
        };
        let found = self.own.range::<str, _>((first, Excluded(before)));
        let found = found.map(|(name, text)| (name.clone(), text.clone()));
        let mut found: Vec<_> = found.collect();
        if self.rival.flaw == Flaw::Letters {
            found.sort_by_key(|(name, _)| name.to_lowercase());
        }
        found.truncate(most);
        Ok(found)
    }

    async fn put(&mut self, name: &str, text: Option<&str>) -> Result<(), ShelfError> {
        assert!(self.for_writing, "nobody has said that {name} is written");
        assert!(name.len() <= 600, "{name}");
        assert!(!name.contains(|c: char| c.is_whitespace() || c.is_control()));
        let text = text.map(ToOwned::to_owned);
        self.wrote.insert(name.to_owned(), text.clone());
        match text {
            Some(text) => self.own.insert(name.to_owned(), text),
            None => self.own.remove(name),
        };
        Ok(())
    }

    async fn commit(mut self) -> Result<(), ShelfError> {
        yield_now().await;
        if self.wrote.is_empty() {
            return Ok(());
        }
        let all = self.rival.all.clone();
        let mut all = all.lock().unwrap();
        if self.rival.flaw == Flaw::Gone {
            self.wrote.clear();
            return Err(ShelfError::other("nobody is there"));
        }
        if self.rival.flaw == Flaw::Silent {
            drop(all);
            return std::future::pending().await;
        }
        all.tries += 1;
        let is_busy = match self.rival.flaw {
            Flaw::Busy => true,
            Flaw::Crowded => all.tries <= 10,
            _ => false,
        };
        if is_busy || self.is_late(&all) {
            self.wrote.clear();
            return Err(match self.rival.flaw {
                Flaw::Nameless => ShelfError::other("could not serialize access"),
                _ => ShelfError::conflict(),
            });
        }
        self.write(&mut all);
        match self.rival.flaw == Flaw::Unsure && all.commits.is_multiple_of(3) {
            true => Err(ShelfError::other("it went away in the middle")),
            false => Ok(()),
        }
    }
}

impl Drop for Sees {
    fn drop(&mut self) {
        if self.rival.flaw == Flaw::Keeps {
            let all = self.rival.all.clone();
            self.write(&mut all.lock().unwrap());
        }
    }
}
