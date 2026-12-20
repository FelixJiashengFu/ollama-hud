//! This fixture never loads a model. Simulate a slow, local discovery child
//! and stop only the process started by this test.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn inventory_handles_terminal_close_and_termination_before_it_is_ready() {
    for signal in [libc::SIGHUP, libc::SIGTERM, libc::SIGINT] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(dir.join("manifests")).unwrap();
        let helper = dir.join("ollama");
        std::fs::write(&helper,
            b"#!/bin/sh\nprintf '%s\\n%s\\n' \"$HOME\" \"$$\" > \"$HUD_TEST_READY\"\nexec /bin/sleep 15\n"
        ).unwrap();
        std::fs::set_permissions(helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let ready = dir.join("child-ready");
        let mut hud = Command::new(env!("CARGO_BIN_EXE_ollama-hud"))
            .args(["lab", "--catalog", "--models"])
            .arg(&dir)
            .arg("--data-dir")
            .arg(&dir)
            .env("PATH", &dir)
            .env("HUD_TEST_READY", &ready)
            .env("TMPDIR", &dir)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(8);
        let marker = loop {
            if let Ok(m) = std::fs::read_to_string(&ready)
                && m.ends_with('\n')
                && m.lines().count() == 2
            {
                break m;
            }
            if Instant::now() > limit {
                let _ = hud.kill();
                let _ = hud.wait();
                panic!("catalog child not started");
            }
            assert!(hud.try_wait().unwrap().is_none());
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut lines = marker.lines();
        let private = Path::new(lines.next().unwrap());
        let child = lines.next().unwrap().parse::<i32>().unwrap();
        assert!(private.is_dir() && private.starts_with(&dir));
        // SAFETY: our still-unreaped child owns this PID. No unrelated process
        // or enclosing process group receives the test signal.
        assert_eq!(unsafe { libc::kill(hud.id() as i32, signal) }, 0);
        let limit = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(s) = hud.try_wait().unwrap() {
                break s;
            }
            if Instant::now() > limit {
                let _ = hud.kill();
                let _ = hud.wait();
                panic!("catalog did not handle a shutdown signal");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success());
        assert!(!private.exists(), "private catalog files survived shutdown");
        // A container init might reap a zombie asynchronously. Only a still
        // running helper indicates failure to stop the private process group.
        loop {
            let state = Command::new("/bin/ps")
                .args(["-o", "stat=", "-p", &child.to_string()])
                .output()
                .unwrap();
            let status = String::from_utf8_lossy(&state.stdout);
            let status = status.trim();
            if status.is_empty() || status.starts_with('Z') {
                break;
            }
            assert!(Instant::now() < limit, "catalog helper survived: {status}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}
