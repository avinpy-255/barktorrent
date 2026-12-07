//! End-to-end CLI tests verifying flags, exit codes, JSON schemas, `--embedded`, and daemon lifecycle.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn bark_cmd(bark_home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bark"));
    cmd.env("BARK_HOME", bark_home);
    cmd.env("NO_COLOR", "1");
    cmd
}

fn read_daemon_log(bark_home: &Path) -> String {
    let log_path = bark_home.join("logs").join("daemon.log");
    std::fs::read_to_string(log_path).unwrap_or_else(|_| "<no daemon.log>".to_owned())
}

fn run_bark_bounded(bark_home: &Path, args: &[&str], extra_arg: Option<&Path>) -> Output {
    let mut cmd = bark_cmd(bark_home);
    cmd.args(args);
    if let Some(p) = extra_arg {
        cmd.arg(p);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().expect("failed to spawn bark binary");
    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();

    let (out_tx, out_rx) = std::sync::mpsc::channel();
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        let _ = out_tx.send(buf);
    });
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_pipe.read_to_end(&mut buf);
        let _ = err_tx.send(buf);
    });

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait().expect("try_wait failed") {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let stdout = out_rx
                    .recv_timeout(Duration::from_millis(200))
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default();
                let stderr = err_rx
                    .recv_timeout(Duration::from_millis(200))
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default();
                panic!(
                    "bark {:?} timed out after 30s\nstdout: {stdout}\nstderr: {stderr}\ndaemon.log:\n{}",
                    args,
                    read_daemon_log(bark_home)
                );
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    };

    let stdout = out_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
        panic!(
            "bark {:?} exited ({status}) but stdout pipe stayed open (inherited handle?)\ndaemon.log:\n{}",
            args,
            read_daemon_log(bark_home)
        )
    });
    let stderr = err_rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
        panic!(
            "bark {:?} exited ({status}) but stderr pipe stayed open (inherited handle?)\ndaemon.log:\n{}",
            args,
            read_daemon_log(bark_home)
        )
    });

    Output {
        status,
        stdout,
        stderr,
    }
}

struct DaemonStopGuard<'a>(&'a Path);

impl Drop for DaemonStopGuard<'_> {
    fn drop(&mut self) {
        let _ = bark_cmd(self.0)
            .args(["daemon", "stop"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .and_then(|mut c| {
                std::thread::sleep(Duration::from_millis(200));
                let _ = c.kill();
                c.wait()
            });
    }
}

fn write_offline_config(bark_home: &Path) {
    let dl = bark_home.join("downloads");
    std::fs::create_dir_all(&dl).unwrap();
    let cfg = format!(
        "schema_version = 1\n\
         [general]\n\
         download_dir = \"{}\"\n\
         [network]\n\
         port = 0\n\
         upnp = false\n\
         dht = false\n\
         lsd = false\n\
         utp = false\n",
        dl.to_string_lossy().replace('\\', "/")
    );
    std::fs::write(bark_home.join("config.toml"), cfg).unwrap();
}

/// Builds a minimal valid single-file bencoded `.torrent` file.
fn build_minimal_torrent(name: &str, data: &[u8]) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(b"d6:lengthi");
    info.extend_from_slice(data.len().to_string().as_bytes());
    info.extend_from_slice(b"e4:name");
    info.extend_from_slice(format!("{}:{}", name.len(), name).as_bytes());
    info.extend_from_slice(b"12:piece lengthi16384e6:pieces20:");
    // 20 zero bytes as dummy piece hash (paused torrent won't download).
    info.extend_from_slice(&[0u8; 20]);
    info.push(b'e');

    let mut root = Vec::new();
    root.extend_from_slice(b"d8:announce25:http://127.0.0.1:6969/ann4:info");
    root.extend_from_slice(&info);
    root.push(b'e');
    root
}

fn parse_json(output: &Output) -> serde_json::Value {
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON on stdout: {e}\nstdout: {stdout}\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn version_and_completions_work() {
    let tmp = tempfile::tempdir().unwrap();
    let out = bark_cmd(tmp.path())
        .args(["--version", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let json = parse_json(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["name"], "bark");
    assert_eq!(json["engine"], "librqbit");

    let comp = bark_cmd(tmp.path())
        .args(["completions", "zsh"])
        .output()
        .unwrap();
    assert!(comp.status.success());
    assert!(String::from_utf8_lossy(&comp.stdout).contains("#compdef bark"));
}

#[test]
fn no_autostart_returns_exit_code_5() {
    let tmp = tempfile::tempdir().unwrap();
    write_offline_config(tmp.path());

    let out = bark_cmd(tmp.path())
        .args(["--no-autostart", "--json", "list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let json = parse_json(&out);
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["code"], "daemon-unavailable");
}

#[test]
fn config_set_get_and_validate() {
    let tmp = tempfile::tempdir().unwrap();
    write_offline_config(tmp.path());

    let set_out = bark_cmd(tmp.path())
        .args(["config", "set", "limits.download", "5M", "--json"])
        .output()
        .unwrap();
    assert!(set_out.status.success());

    let get_out = bark_cmd(tmp.path())
        .args(["config", "get", "limits.download", "--json"])
        .output()
        .unwrap();
    assert!(get_out.status.success());
    let json = parse_json(&get_out);
    assert_eq!(json["value"], "5M");

    let val_out = bark_cmd(tmp.path())
        .args(["config", "validate", "--json"])
        .output()
        .unwrap();
    assert!(val_out.status.success());
    assert_eq!(parse_json(&val_out)["ok"], true);
}

#[test]
fn embedded_add_list_info_and_confirm_remove() {
    let tmp = tempfile::tempdir().unwrap();
    write_offline_config(tmp.path());

    let torrent_path = tmp.path().join("sample.torrent");
    std::fs::write(
        &torrent_path,
        build_minimal_torrent("hello.txt", b"hello bark"),
    )
    .unwrap();

    // Add paused in embedded mode.
    let add_out = bark_cmd(tmp.path())
        .args(["--embedded", "--json", "add", "--paused"])
        .arg(&torrent_path)
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json = parse_json(&add_out);
    assert_eq!(add_json["ok"], true);
    assert_eq!(add_json["results"][0]["name"], "hello.txt");
    assert_eq!(add_json["results"][0]["duplicate"], false);

    // Non-TTY `remove --delete-files` without `--yes` fails with exit code 10 (§12.7).
    let rm_no_yes = bark_cmd(tmp.path())
        .args(["--embedded", "--json", "remove", "1", "--delete-files"])
        .output()
        .unwrap();
    assert_eq!(rm_no_yes.status.code(), Some(10));

    // With `--yes` it succeeds.
    let rm_yes = bark_cmd(tmp.path())
        .args(["--embedded", "--json", "remove", "1", "-y"])
        .output()
        .unwrap();
    assert!(rm_yes.status.success());
    let rm_json = parse_json(&rm_yes);
    assert_eq!(rm_json["ok"], true);
    assert_eq!(rm_json["succeeded"], serde_json::json!([1]));
}

#[test]
fn daemon_start_add_list_status_and_stop() {
    let tmp = tempfile::tempdir().unwrap();
    write_offline_config(tmp.path());
    let _guard = DaemonStopGuard(tmp.path());

    let torrent_path = tmp.path().join("daemon_test.torrent");
    std::fs::write(
        &torrent_path,
        build_minimal_torrent("iso.bin", b"daemon payload"),
    )
    .unwrap();

    let start_out = run_bark_bounded(tmp.path(), &["daemon", "start", "--json"], None);
    assert!(
        start_out.status.success(),
        "daemon start stderr: {}\ndaemon.log:\n{}",
        String::from_utf8_lossy(&start_out.stderr),
        read_daemon_log(tmp.path())
    );

    let add_out = run_bark_bounded(
        tmp.path(),
        &["--json", "add", "--paused", "--label", "test"],
        Some(&torrent_path),
    );
    assert!(
        add_out.status.success(),
        "add stderr: {}\ndaemon.log:\n{}",
        String::from_utf8_lossy(&add_out.stderr),
        read_daemon_log(tmp.path())
    );
    let id = add_out_id(&add_out);

    // Duplicate add returns duplicate: true with same ID.
    let dup_out = run_bark_bounded(
        tmp.path(),
        &["--json", "add", "--paused"],
        Some(&torrent_path),
    );
    assert!(dup_out.status.success());
    let dup_json = parse_json(&dup_out);
    assert_eq!(dup_json["results"][0]["duplicate"], true);
    assert_eq!(dup_json["results"][0]["id"], id);

    let list_out = run_bark_bounded(tmp.path(), &["--json", "list", "--label", "test"], None);
    assert!(list_out.status.success());
    let list_json = parse_json(&list_out);
    assert_eq!(list_json["torrents"].as_array().unwrap().len(), 1);

    let status_out = run_bark_bounded(tmp.path(), &["daemon", "status", "--json"], None);
    assert!(status_out.status.success());
    let st_json = parse_json(&status_out);
    assert_eq!(st_json["daemon"]["torrent_count"], 1);

    let stop_out = run_bark_bounded(tmp.path(), &["daemon", "stop", "--json"], None);
    assert!(stop_out.status.success());
}

fn add_out_id(output: &Output) -> u64 {
    let json = parse_json(output);
    json["results"][0]["id"].as_u64().unwrap()
}
