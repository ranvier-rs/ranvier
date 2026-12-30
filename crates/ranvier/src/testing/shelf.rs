//! Whether a database can keep journals.

use crate::store::{Shelf, ShelfError, ShelfTransaction};
use std::time::Duration;
use tokio::task::{JoinSet, yield_now};
use tokio::time::sleep;

/// How often two transactions meet, for each thing that can go wrong between them.
const ROUNDS: usize = 20;
const TRIES: usize = 1_000;

/// Finds out whether a [`Shelf`] does all that a [`ShelfStore`](crate::ShelfStore) needs: that
/// texts come back as they were, in the right order, and that transactions which happen at the
/// same time do not see or undo half of each other. `shelf` has to be a new one, with nothing in
/// it, and is empty afterwards.
///
/// It takes a few seconds with a database on the same machine. Run it with the one that you use:
/// how strict transactions are is often a matter of its settings.
///
/// ```
/// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
/// use ranvier::MemoryShelf;
/// use ranvier::testing::check_shelf;
///
/// check_shelf(&MemoryShelf::default()).await;
/// # });
/// ```
///
/// # Panics
///
/// If it does not, with what is wrong.
pub async fn check_shelf<S: Shelf>(shelf: &S) {
    one_after_the_other(shelf).await;
    the_order(shelf).await;
    everybody_counts(shelf).await;
    nobody_decides_on_what_is_old(shelf).await;
    nobody_misses_what_is_new(shelf).await;
    nobody_comes_too_late(shelf).await;
    whoever_reads_sees_one_moment(shelf).await;
    let mut texts = begin(shelf, true).await;
    for name in names(&mut texts, "a", "z").await {
        done(texts.put(&name, None).await);
    }
    done(texts.commit().await);
}

fn done<T>(result: Result<T, ShelfError>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("the shelf failed, and nobody was in its way: {error:?}"),
    }
}

async fn begin<S: Shelf>(shelf: &S, for_writing: bool) -> S::Transaction {
    done(shelf.begin(for_writing).await)
}

async fn names(texts: &mut impl ShelfTransaction, after: &str, before: &str) -> Vec<String> {
    let found = done(texts.range(after, before, 1_000).await);
    found.into_iter().map(|(name, _)| name).collect()
}

async fn one_after_the_other<S: Shelf>(shelf: &S) {
    let (short, long) = ("check/one", format!("check/{}", "\u{e4}".repeat(297)));
    let large = "\\u0000 \u{1f600} \"\n".repeat(100_000);
    let mut texts = begin(shelf, true).await;
    let found = names(&mut texts, "a", "z").await;
    assert!(found.is_empty(), "the shelf has to be empty: {found:?}");
    assert_eq!(done(texts.get(short).await), None);
    for (name, text) in [(short, "1"), (short, "2"), (&long, large.as_str())] {
        done(texts.put(name, Some(text)).await);
        let found = done(texts.get(name).await);
        assert!(
            found.as_deref() == Some(text),
            "a transaction does not see what it has written"
        );
    }
    done(texts.commit().await);

    let mut texts = begin(shelf, true).await;
    assert_eq!(done(texts.get(short).await).as_deref(), Some("2"));
    let found = done(texts.get(&long).await);
    assert!(found == Some(large), "a large text has changed");
    done(texts.put(short, Some("3")).await);
    done(texts.put(&long, None).await);
    assert_eq!(done(texts.get(&long).await), None, "it is still there");
    drop(texts);

    let mut texts = begin(shelf, true).await;
    let kept = done(texts.get(short).await);
    assert_eq!(kept.as_deref(), Some("2"), "it was dropped, and written");
    done(texts.put(short, None).await);
    done(texts.put(&long, None).await);
    done(texts.put(&long, None).await);
    done(texts.commit().await);
    assert_eq!(done(begin(shelf, false).await.get(short).await), None);
}

async fn the_order<S: Shelf>(shelf: &S) {
    let sorted = [
        "check/",
        "check/-",
        "check/10",
        "check/2",
        "check/A",
        "check/Z",
        "check/a",
        "check/a-b",
        "check/a/b",
        "check/a0",
        "check/ab",
        "check/b",
        "check/\u{e4}",
        "check/\u{ffee}",
        "check/\u{1f600}",
        "check0",
    ];
    let mut texts = begin(shelf, true).await;
    for name in sorted.iter().rev() {
        done(texts.put(name, Some(name)).await);
    }
    let seen = names(&mut texts, "a", "z").await;
    assert_eq!(seen, sorted, "names are in the order of their bytes");
    done(texts.commit().await);

    let mut texts = begin(shelf, false).await;
    let within = names(&mut texts, "check/", "check0").await;
    assert_eq!(within, sorted[1..15], "without the first and the last one");
    let within = names(&mut texts, "check/a", "check/b").await;
    assert_eq!(within, sorted[7..11]);
    let two = done(texts.range("check/a/", "check0", 2).await);
    let two: Vec<_> = two.iter().map(|(name, text)| (&**name, &**text)).collect();
    let (one, other) = (sorted[8], sorted[9]);
    assert_eq!(two, [(one, one), (other, other)], "the first two");
    drop(texts);

    let mut texts = begin(shelf, true).await;
    done(texts.put("check/2", None).await);
    done(texts.put("check/3", Some("new")).await);
    let within = names(&mut texts, "check/10", "check/A").await;
    assert_eq!(within, ["check/3"], "with what it has written itself");
    for name in sorted.iter().chain(&["check/3"]) {
        done(texts.put(name, None).await);
    }
    done(texts.commit().await);
}

/// Does something until nobody is in its way.
macro_rules! again {
    ($shelf:expr, $for_writing:expr, |$texts:ident| $work:block) => {{
        let mut tries = 0;
        loop {
            let tried = async {
                let mut $texts = $shelf.begin($for_writing).await?;
                let answer = $work;
                if $for_writing {
                    $texts.commit().await?;
                }
                Ok::<_, ShelfError>(answer)
            };
            let error = match tried.await {
                Ok(answer) => break answer,
                Err(error) => error,
            };
            tries += 1;
            assert!(error.is_conflict(), "two at the same time: {error:?}");
            assert!(tries < TRIES, "it never comes to an end");
            sleep(Duration::from_millis(tries as u64 % 7)).await;
        }
    }};
}

async fn together<F: Future<Output = ()> + Send + 'static>(all: impl IntoIterator<Item = F>) {
    let all: JoinSet<()> = all.into_iter().collect();
    all.join_all().await;
}

async fn number<T: ShelfTransaction>(texts: &mut T, name: &str) -> Result<usize, ShelfError> {
    let text = texts.get(name).await?;
    Ok(text.map_or(0, |text| text.parse().expect("it was a number")))
}

async fn everybody_counts<S: Shelf>(shelf: &S) {
    together((0..8).map(|_| {
        let shelf = shelf.clone();
        async move {
            for _ in 0..ROUNDS / 2 {
                again!(shelf, true, |texts| {
                    let count = number(&mut texts, "check/count").await?;
                    let count = (count + 1).to_string();
                    texts.put("check/count", Some(&count)).await?;
                });
            }
        }
    }))
    .await;
    let count = again!(shelf, false, |texts| {
        number(&mut texts, "check/count").await?
    });
    assert_eq!(
        count,
        8 * ROUNDS / 2,
        "a write is lost if two write at once"
    );
}

/// One of the two has to stay, and each takes away another one.
async fn nobody_decides_on_what_is_old<S: Shelf>(shelf: &S) {
    let both = ["check/one", "check/other"];
    for _ in 0..ROUNDS {
        again!(shelf, true, |texts| {
            for name in both {
                texts.put(name, Some("1")).await?;
            }
        });
        together(both.map(|own| {
            let shelf = shelf.clone();
            async move {
                again!(shelf, true, |texts| {
                    let mut left = 0;
                    for name in both {
                        left += number(&mut texts, name).await?;
                    }
                    sleep(Duration::from_millis(1)).await;
                    if left == 2 {
                        texts.put(own, Some("0")).await?;
                    }
                });
            }
        }))
        .await;
        let left = again!(shelf, false, |texts| {
            number(&mut texts, both[0]).await? + number(&mut texts, both[1]).await?
        });
        assert_eq!(
            left, 1,
            "a transaction was committed though another one had changed what it has read: \
             they have to be serializable"
        );
    }
}

/// Whoever comes first is the only one.
async fn nobody_misses_what_is_new<S: Shelf>(shelf: &S) {
    for round in 0..ROUNDS {
        let (after, before) = (format!("check/{round}/"), format!("check/{round}0"));
        together((0..2).map(|own| {
            let (shelf, after, before) = (shelf.clone(), after.clone(), before.clone());
            async move {
                again!(shelf, true, |texts| {
                    let is_first = texts.range(&after, &before, 10).await?.is_empty();
                    sleep(Duration::from_millis(1)).await;
                    if is_first {
                        texts.put(&format!("{after}{own}"), Some("1")).await?;
                    }
                });
            }
        }))
        .await;
        let found = again!(shelf, false, |texts| {
            texts.range(&after, &before, 10).await?.len()
        });
        assert_eq!(
            found, 1,
            "a transaction was committed though another one had written a new text where it \
             had found none: they have to be serializable"
        );
    }
}

/// What one has read is changed, for good, before it is committed itself.
async fn nobody_comes_too_late<S: Shelf>(shelf: &S) {
    for round in 0..3 {
        let name = format!("check/late/{round}");
        let mut late = begin(shelf, true).await;
        assert_eq!(done(late.get("check/open").await), None);
        let other = tokio::spawn({
            let shelf = shelf.clone();
            async move {
                again!(shelf, true, |texts| {
                    texts.put("check/open", Some("no")).await?;
                });
            }
        });
        // If it has to wait for the first one, it comes after it, and all is well.
        sleep(Duration::from_millis(100)).await;
        let was_first = other.is_finished();
        let written = late.put(&name, Some("1")).await;
        let written = match written {
            Ok(()) => late.commit().await,
            Err(error) => {
                drop(late);
                Err(error)
            }
        };
        if let Err(error) = &written {
            assert!(error.is_conflict(), "two at the same time: {error:?}");
        }
        assert!(
            !was_first || written.is_err(),
            "a transaction was committed after another one had changed what it has read, as if \
             it had come before: that is serializable, and not enough"
        );
        if let Err(error) = other.await {
            std::panic::resume_unwind(error.into_panic());
        }
        again!(shelf, true, |texts| {
            texts.put("check/open", None).await?;
        });
    }
}

async fn whoever_reads_sees_one_moment<S: Shelf>(shelf: &S) {
    let both = ["check/one", "check/other"];
    let write = async |round: usize| {
        again!(shelf, true, |texts| {
            for name in both {
                texts.put(name, Some(&round.to_string())).await?;
            }
        });
    };
    write(0).await;
    let look = async {
        for _ in 0..ROUNDS {
            let (one, other) = again!(shelf, false, |texts| {
                let one = number(&mut texts, both[0]).await?;
                sleep(Duration::from_millis(1)).await;
                (one, number(&mut texts, both[1]).await?)
            });
            assert_eq!(one, other, "whoever reads sees half of what was written");
            yield_now().await;
        }
    };
    let writes = async {
        for round in 1..=usize::MAX {
            write(round).await;
            yield_now().await;
        }
    };
    tokio::select! {
        () = look => {}
        () = writes => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::rival::{Flaw, Rival};
    use super::*;
    use crate::store::MemoryShelf;
    use std::error::Error;

    #[tokio::test]
    async fn tst_004_a_shelf_that_can_keep_journals() {
        check_shelf(&MemoryShelf::default()).await;
        check_shelf(&Rival::default()).await;
    }

    /// What a database says, and why.
    #[derive(Debug)]
    struct Full(std::fmt::Error);

    impl std::fmt::Display for Full {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the disk is full")
        }
    }

    impl Error for Full {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn sto_013_what_went_wrong_can_be_read() {
        let error = ShelfError::other(Full(std::fmt::Error));
        assert_eq!(error.to_string(), "the disk is full");
        assert!(error.source().is_some() && !error.is_conflict());
        let conflict = ShelfError::conflict();
        assert!(conflict.source().is_none() && conflict.is_conflict());
    }

    /// Each is what a database does that is not set up for it, or a mistake that is made easily.
    #[tokio::test]
    async fn tst_004_shelves_that_cannot() {
        for (flaw, wanted) in [
            (Flaw::LastWins, "a write is lost if two write at once"),
            (Flaw::SameNames, "though another one had changed what it"),
            (Flaw::NewNames, "though another one had written a new text"),
            (Flaw::Before, "serializable, and not enough"),
            (Flaw::Nameless, "two at the same time"),
            (Flaw::NoMoment, "whoever reads sees half"),
            (Flaw::Letters, "in the order of their bytes"),
            (Flaw::Ends, "without the first and the last one"),
            (Flaw::Keeps, "it was dropped, and written"),
        ] {
            let shelf = Rival::with(flaw);
            let checked = tokio::spawn(async move { check_shelf(&shelf).await });
            let panic = checked.await.expect_err(wanted).into_panic();
            let said = panic.downcast_ref::<String>().cloned();
            let said = said.unwrap_or_else(|| (*panic.downcast_ref::<&str>().unwrap()).into());
            assert!(said.contains(wanted), "{said}");
        }
    }
}
