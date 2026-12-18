use waja_util::Cancel;

#[tokio::test]
async fn cancel_wakes_a_waiter_and_stays_set() {
    let c = Cancel::new();
    let waiter = {
        let c = c.clone();
        tokio::spawn(async move { c.cancelled().await })
    };
    tokio::task::yield_now().await;
    assert!(!c.is_cancelled());
    c.cancel();
    waiter.await.unwrap();
    assert!(c.is_cancelled());
    c.cancelled().await;
    c.reset();
    assert!(!c.is_cancelled());
}
