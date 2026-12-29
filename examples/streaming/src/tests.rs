use super::*;
use ranvier::End;

async fn play(credit: u32, lines: usize) -> (usize, Outcome<u32>, u32) {
    let left = Arc::new(Mutex::new(credit));
    let app = App {
        credit: left.clone(),
    };
    let client = Client::new(MemoryStore::new());
    let mut out = Vec::new();
    let outcome = read(&client, app, lines, &mut out).await.unwrap();
    let lines = String::from_utf8(out).unwrap().lines().count();
    let left = *locked(&left);
    (lines, outcome, left)
}

#[tokio::test(start_paused = true)]
async fn whoever_reads_all_pays_what_there_was() {
    let played = play(100, usize::MAX).await;
    assert_eq!(played, (12, Outcome::Ended(End::Completed(12)), 88));
}

#[tokio::test(start_paused = true)]
async fn whoever_leaves_pays_what_was_marked() {
    for (lines, left) in [(3, 100), (7, 95), (11, 90)] {
        let (read, outcome, credit) = play(100, lines).await;
        assert_eq!((read, credit), (lines, left));
        assert!(matches!(outcome, Outcome::Ended(End::Cancelled { .. })));
    }
}

#[tokio::test(start_paused = true)]
async fn nobody_reads_on_credit() {
    let (read, outcome, credit) = play(19, usize::MAX).await;
    assert_eq!((read, credit), (0, 19));
    assert!(matches!(outcome, Outcome::Ended(End::Failed { .. })));
}
