//! A banner reaches the desktop's notification service and closes again. Skipped without one.
use platform::notify::{Banner, Notifier};

#[tokio::test]
async fn banner_shows_and_closes() {
    let Some(n) = Notifier::new().await else {
        eprintln!("no notification service: skipped");
        return;
    };
    let actions = vec![("default".to_string(), "Open on phone".to_string()), ("a1".to_string(), "Mark as read".to_string())];
    let b = Banner { replaces: 0, app: "Messages", icon: "airbridge", title: "Asha", body: "See you at 6", actions: &actions, reply: Some("Reply"), call: false, quiet: false };
    let id = n.show(&b).await.expect("an id");
    assert!(id > 0);
    let again = n.show(&Banner { replaces: id, body: "See you at 7", ..b }).await.expect("updated");
    assert_eq!(again, id, "replacing keeps the banner");
    std::thread::sleep(std::time::Duration::from_millis(std::env::var("BANNER_HOLD_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
    n.close(id).await;
}
