use super::*;

fn profile() -> Config {
    Config {
        models: vec!["test:small".into()],
        ..Config::default()
    }
}

async fn wait(lab: &Lab, id: &str, status: &str) {
    tokio::time::timeout(Duration::from_secs(6), async {
        while lab.store.header(id).unwrap()["status"] != status || lab.owned(id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn queued_pause_resume_and_cancel_are_persistent() {
    let dir = tempfile::tempdir().unwrap();
    let app = Lab::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    // No hardware access: hold the local executor for the entire test.
    let _permit = app.queue.acquire().await.unwrap();
    let first = app.submit(&profile()).unwrap();
    let id = first["id"].as_str().unwrap();
    assert_eq!(first["status"], "queued");
    let other = Lab::new(dir.path().to_owned(), String::new());
    assert_eq!(other.store.header(id).unwrap()["status"], "queued");
    assert!(other.action(id, &json!({"action":"cancel"})).is_err());
    assert!(app.action(id, &json!({"action":"resume"})).is_err());
    app.action(id, &json!({"action":"pause"})).unwrap();
    wait(&app, id, "paused").await;
    app.action(id, &json!({"action":"edit","notes":"abc"}))
        .unwrap();
    app.action(id, &json!({"action":"resume"})).unwrap();
    assert_eq!(app.store.header(id).unwrap()["status"], "queued");
    app.action(id, &json!({"action":"cancel"})).unwrap();
    wait(&app, id, "cancelled").await;
    let last = other.store.detail(id).unwrap();
    assert_eq!(last["notes"], "abc");
    assert!(last["records"].as_array().unwrap().is_empty());
    assert!(app.action(id, &json!({"action":"resume"})).is_err());
}
#[tokio::test]
async fn rejected_queue_entry_cannot_create_an_orphan() {
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    let _permit = lab.queue.acquire().await.unwrap();
    let mut ids = Vec::new();
    for _ in 0..16 {
        ids.push(
            lab.submit(&profile()).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    assert!(lab.submit(&profile()).is_err());
    assert_eq!(lab.store.list().unwrap().len(), 16);
    lab.cancel_all();
    for id in ids {
        wait(&lab, &id, "paused").await;
    }
}

#[test]
fn interrupted_tail_repair_retains_only_committed_batches() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let db = Store::new(dir.path().to_owned());
    let id = db.create(&profile(), None).unwrap();
    let path = db.dir(&id).unwrap().join("batches.jsonl");
    assert_eq!(db.header(&id).unwrap()["status"], "interrupted");
    assert!(db.dir("..").is_err());
    db.append(&id, &[json!({"id":"1"})]).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"[{\"id\":\"to")
        .unwrap();
    assert_eq!(db.rows(&id).unwrap(), vec![json!({"id":"1"})]);
    db.append(&id, &[json!({"id":"2"})]).unwrap();
    assert_eq!(
        db.rows(&id).unwrap(),
        vec![json!({"id":"1"}), json!({"id":"2"})]
    );
    assert!(!std::fs::read_to_string(path).unwrap().contains("to"));
}

#[test]
fn file_lease_excludes_a_second_worker_until_release() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("engine.lock");
    let lease = store::lease(&path).unwrap();
    assert!(store::lease(&path).is_err());
    drop(lease);
    assert!(store::lease(&path).is_ok());
}
