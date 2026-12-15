// The miner against the stand-in game (ray-client mock.rs): it signs in by the key and enters the pilot; stopped from
// another task, it ends at once whatever it waits for, its reason «остановлен» and the code 0; a stop before the start
// ends it without a connection.
use ray_client::mock::{self, Mock};
use ray_miner::{Miner, MinerOptions, STOPPED};
use std::time::{Duration, Instant};

fn opts(url: &str) -> MinerOptions {
    MinerOptions { url: url.into(), key: mock::KEY.into(), pilot: Some("Стриж".into()), ..Default::default() }
}

#[tokio::test]
async fn a_stop_from_outside_ends_it_at_once() {
    let m = Mock::start().await;
    let mut miner = Miner::new(opts(&m.url));
    miner.log = Box::new(|_| {});
    let stop = miner.stopper();
    let run = tokio::spawn(async move { miner.run().await });
    // let it in: the pilot entered
    let t = Instant::now();
    while !m.calls().iter().any(|(c, _)| c.ends_with("enter")) && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(20)).await; }
    assert!(m.calls().iter().any(|(c, _)| c.ends_with("enter")), "the miner entered the pilot: {:?}", m.calls());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t = Instant::now();
    stop.stop();
    let (code, summary) = tokio::time::timeout(Duration::from_secs(3), run).await.expect("ends at once").unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "took {:?}", t.elapsed());
    assert_eq!((code, summary.reason.as_str()), (0, STOPPED));
    assert_eq!(summary.pilot, "Стриж");
}

#[tokio::test]
async fn stopped_before_the_start_it_does_not_connect() {
    let m = Mock::start().await;
    let mut miner = Miner::new(opts(&m.url));
    miner.log = Box::new(|_| {});
    miner.stopper().stop();
    let (code, summary) = miner.run().await;
    assert_eq!((code, summary.reason.as_str()), (0, STOPPED));
    assert!(m.calls().is_empty(), "no calls: {:?}", m.calls());
}
